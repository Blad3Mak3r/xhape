//! Decoding with D3D12VA into textures other devices can open (Windows, on by default, see `XHAPE_D3D12_DECODE`): a
//! decoded frame stays in the GPU as a [`SharedPicture`] instead of being copied to memory.
//!
//! FFmpeg's header (`hwcontext_d3d12va.h`) is not bound by `ffmpeg-sys-next`, so the three structs
//! read here are declared by hand, as the header has them.

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ffmpeg_next::codec::Id;
use ffmpeg_next::ffi::{
    AVBufferRef, AVFrame, AVHWDeviceContext, AVHWDeviceType, AVPixelFormat, av_buffer_unref,
    av_frame_clone, av_frame_free, av_hwdevice_ctx_alloc, av_hwdevice_ctx_init,
    av_hwframe_transfer_data,
};
use ffmpeg_next::frame;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    CLSID_D3D12SDKConfiguration, D3D12_HEAP_FLAG_SHARED, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, D3D12CreateDevice, D3D12GetInterface,
    ID3D12Device, ID3D12DeviceFactory, ID3D12Fence, ID3D12Resource, ID3D12SDKConfiguration1,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_RATIONAL};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Media::MediaFoundation::{
    D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT, D3D12_FEATURE_DATA_VIDEO_DECODER_HEAP_SIZE,
    D3D12_FEATURE_VIDEO_DECODE_SUPPORT, D3D12_FEATURE_VIDEO_DECODER_HEAP_SIZE,
    D3D12_VIDEO_DECODE_CONFIGURATION, D3D12_VIDEO_DECODE_PROFILE_AV1_PROFILE0,
    D3D12_VIDEO_DECODE_PROFILE_H264, D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN,
    D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN10, D3D12_VIDEO_DECODE_PROFILE_VP9,
    D3D12_VIDEO_DECODE_PROFILE_VP9_10BIT_PROFILE2, D3D12_VIDEO_DECODE_SUPPORT_FLAG_SUPPORTED,
    D3D12_VIDEO_DECODER_HEAP_DESC, ID3D12VideoDevice,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{Interface, PCWSTR, s};
use xhape_core::{SharedFormat, SharedPicture, YuvFormat};

/// `AVD3D12VADeviceContext`.
#[repr(C)]
struct DeviceContext {
    device: *mut c_void,
    video_device: *mut c_void,
    lock: *mut c_void,
    unlock: *mut c_void,
    lock_ctx: *mut c_void,
    resource_flags: i32,
    heap_flags: i32,
}

/// `AVD3D12VASyncContext`.
#[repr(C)]
struct SyncContext {
    fence: *mut c_void,
    event: *mut c_void,
    fence_value: u64,
}

/// `AVD3D12VAFrame`: what `data[0]` of a D3D12 frame points to.
#[repr(C)]
struct Frame {
    texture: *mut c_void,
    subresource_index: i32,
    sync: SyncContext,
    flags: i32,
}

const _: () = assert!(size_of::<DeviceContext>() == 48 && size_of::<Frame>() == 48);

/// How long a frame's decode may take to finish before it is copied the slow way instead.
const WAIT_MS: u32 = 1000;

/// The adapter that decodes: that of the screens, or before there is one the high performance one.
fn decoding_adapter() -> Option<IDXGIAdapter1> {
    // SAFETY: plain DXGI calls with valid arguments.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        // With two graphics cards the first one of DXGI may not be the one wgpu drew the screens on.
        let screens = xhape_core::screens_adapter().and_then(|luid| {
            let luid = LUID {
                LowPart: luid as u32,
                HighPart: (luid >> 32) as i32,
            };
            factory.EnumAdapterByLuid(luid).ok()
        });
        match screens {
            Some(adapter) => Some(adapter),
            None => factory
                .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                .ok(),
        }
    }
}

/// The device that decodes on `adapter`.
fn decoding_device(adapter: &IDXGIAdapter1) -> Option<ID3D12Device> {
    if xhape_core::independent_devices() {
        return own_device(adapter);
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a plain D3D12 call with valid arguments.
    unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device).ok()? };
    device
}

/// Whether the card decodes `codec` in pictures of `width` by `height`, `wide` when they have 10 bits. Asked before a
/// file is opened: Windows removes the device of a decoder whose size the card does not take, which is the one of
/// every file open. A codec not known here is left to FFmpeg, which checks it too.
pub(crate) fn takes(codec: Id, wide: bool, width: u32, height: u32) -> bool {
    /// The answers so far, by adapter, profile, width and height: a question takes some 115 ms.
    static ANSWERS: Mutex<BTreeMap<(u64, u128, u32, u32), bool>> = Mutex::new(BTreeMap::new());

    let (profile, references) = match (codec, wide) {
        (Id::H264, false) => (D3D12_VIDEO_DECODE_PROFILE_H264, 16),
        (Id::HEVC, false) => (D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN, 16),
        (Id::HEVC, true) => (D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN10, 16),
        (Id::VP9, false) => (D3D12_VIDEO_DECODE_PROFILE_VP9, 8),
        (Id::VP9, true) => (D3D12_VIDEO_DECODE_PROFILE_VP9_10BIT_PROFILE2, 8),
        (Id::AV1, _) => (D3D12_VIDEO_DECODE_PROFILE_AV1_PROFILE0, 8),
        _ => return true,
    };
    let Some(adapter) = decoding_adapter() else {
        return false;
    };
    // SAFETY: the adapter is valid.
    let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
        return false;
    };
    let luid = luid_bits(desc.AdapterLuid);
    // AV1 has one profile for 8 and 10 bits, which take the same sizes.
    let question = (luid, profile.to_u128(), width, height);
    let mut answers = ANSWERS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&answer) = answers.get(&question) {
        return answer;
    }
    let heap = D3D12_VIDEO_DECODER_HEAP_DESC {
        Configuration: D3D12_VIDEO_DECODE_CONFIGURATION {
            DecodeProfile: profile,
            ..Default::default()
        },
        DecodeWidth: width,
        DecodeHeight: height,
        Format: if wide {
            DXGI_FORMAT_P010
        } else {
            DXGI_FORMAT_NV12
        },
        // Not known, as FFmpeg gives it.
        FrameRate: DXGI_RATIONAL {
            Numerator: 0,
            Denominator: 1,
        },
        MaxDecodePictureBufferCount: references,
        ..Default::default()
    };
    // No device, no answer: that may change.
    let Some(answer) = ask(&adapter, heap) else {
        return false;
    };
    answers.insert(question, answer);
    answer
}

/// Whether the card makes a decoder with the memory of `heap`; `None` without a device to ask.
///
/// NVIDIA (RTX 4080) says that it supports every size up to 16384. What tells the sizes it really takes is the
/// memory they need, and for one that it does not take that question too has Windows remove the device: it is
/// put to a device of its own, thrown away after. Where a process has a single device it is not put.
fn ask(adapter: &IDXGIAdapter1, heap: D3D12_VIDEO_DECODER_HEAP_DESC) -> Option<bool> {
    let apart = xhape_core::independent_devices();
    let device = if apart {
        new_device(adapter)
    } else {
        decoding_device(adapter)
    }?;
    let video: ID3D12VideoDevice = device.cast().ok()?;
    let mut support = D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT {
        Configuration: heap.Configuration,
        Width: heap.DecodeWidth,
        Height: heap.DecodeHeight,
        DecodeFormat: heap.Format,
        FrameRate: heap.FrameRate,
        ..Default::default()
    };
    let mut size = D3D12_FEATURE_DATA_VIDEO_DECODER_HEAP_SIZE {
        VideoDecoderHeapDesc: heap,
        ..Default::default()
    };
    // SAFETY: each structure is that of its feature, given with its size.
    unsafe {
        let supported = video
            .CheckFeatureSupport(
                D3D12_FEATURE_VIDEO_DECODE_SUPPORT,
                (&raw mut support).cast(),
                size_of_val(&support) as u32,
            )
            .is_ok()
            && support.SupportFlags.0 & D3D12_VIDEO_DECODE_SUPPORT_FLAG_SUPPORTED.0 != 0;
        if !supported || !apart {
            return Some(supported);
        }
        let asked = video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_DECODER_HEAP_SIZE,
            (&raw mut size).cast(),
            size_of_val(&size) as u32,
        );
        Some(asked.is_ok() && device.GetDeviceRemovedReason().is_ok())
    }
}

/// A D3D12VA device on [`decoding_device`], whose frames can be shared with other devices: the heaps of
/// FFmpeg's frames take the device's heap flags.
pub(crate) fn device() -> Option<*mut AVBufferRef> {
    let device = decoding_device(&decoding_adapter()?)?;
    // SAFETY: the context is not initialised yet, so its fields are the caller's to set; it takes
    // over the device reference (and releases it when initialising fails).
    unsafe {
        let mut buffer = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA);
        if buffer.is_null() {
            return None;
        }
        let context = (*buffer).data.cast::<AVHWDeviceContext>();
        let hwctx = (*context).hwctx.cast::<DeviceContext>();
        (*hwctx).device = device.into_raw();
        // A screen reads a picture, through a device of its own, while the decoder predicts the next ones from it.
        // Direct3D allows that only with this flag, which also takes the texture back to the COMMON state after each
        // use: the decoder expects it there and the screen leaves it in another.
        (*hwctx).resource_flags = D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS.0;
        (*hwctx).heap_flags = D3D12_HEAP_FLAG_SHARED.0;
        if av_hwdevice_ctx_init(buffer) < 0 {
            av_buffer_unref(&mut buffer);
            return None;
        }
        Some(buffer)
    }
}

/// The device of all the files decoded on `adapter`, not that of the screens: a new one when Windows removed the last.
fn own_device(adapter: &IDXGIAdapter1) -> Option<ID3D12Device> {
    static DECODING: Mutex<Option<ID3D12Device>> = Mutex::new(None);
    let mut decoding = DECODING.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: plain D3D12 calls with valid arguments.
    unsafe {
        let luid = adapter.GetDesc1().ok()?.AdapterLuid;
        if let Some(device) = decoding.as_ref()
            && device.GetAdapterLuid() == luid
            && device.GetDeviceRemovedReason().is_ok()
        {
            return Some(device.clone());
        }
        let device = new_device(adapter);
        decoding.clone_from(&device);
        device
    }
}

/// A device on `adapter` independent of every other.
fn new_device(adapter: &IDXGIAdapter1) -> Option<ID3D12Device> {
    // SAFETY: plain D3D12 calls with valid arguments.
    unsafe {
        let mut config: Option<ID3D12SDKConfiguration1> = None;
        D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut config).ok()?;
        // Version 1 is older than any: Windows takes its own runtime, as for the screens.
        let factory: ID3D12DeviceFactory = config?.CreateDeviceFactory(1, s!(".")).ok()?;
        let mut device: Option<ID3D12Device> = None;
        factory
            .CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device)
            .ok()?;
        device
    }
}

fn luid_bits(luid: LUID) -> u64 {
    (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart)
}

/// Ids of the textures shared so far.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A texture's NT handle, closed when the last picture of the texture is gone.
struct Handle {
    raw: isize,
    key: u64,
    luid: u64,
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was made by `CreateSharedHandle` and is closed once, here.
        let _ = unsafe { CloseHandle(HANDLE(self.raw as *mut c_void)) };
    }
}

/// An FFmpeg frame reference, which keeps its texture out of the decoder's pool.
struct Held(*mut AVFrame);

// SAFETY: the frame is only read, and FFmpeg's reference counts are atomic.
unsafe impl Send for Held {}
// SAFETY: as above.
unsafe impl Sync for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the reference is ours, freed once.
        unsafe { av_frame_free(&mut self.0) };
    }
}

/// A decoded frame in its D3D12 texture.
#[derive(Debug)]
struct Picture {
    frame: Held,
    handle: Arc<Handle>,
    layer: u32,
    /// The picture's own width and height.
    size: (u32, u32),
    /// The whole texture's width, height and array layers.
    texture: (u32, u32, u32),
    format: YuvFormat,
    planes: OnceLock<Option<Arc<[u8]>>>,
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handle").field("key", &self.key).finish()
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

impl SharedPicture for Picture {
    fn handle(&self) -> isize {
        self.handle.raw
    }

    fn key(&self) -> u64 {
        self.handle.key
    }

    fn adapter_luid(&self) -> u64 {
        self.handle.luid
    }

    fn texture_size(&self) -> (u32, u32, u32) {
        self.texture
    }

    fn array_layer(&self) -> u32 {
        self.layer
    }

    fn format(&self) -> SharedFormat {
        SharedFormat::Yuv(self.format)
    }

    fn planes(&self) -> Option<Arc<[u8]>> {
        self.planes
            .get_or_init(|| {
                crate::decode::count_screen_copy();
                let mut memory = frame::Video::empty();
                // SAFETY: both frames are valid; FFmpeg allocates `memory`'s buffers.
                let copied =
                    unsafe { av_hwframe_transfer_data(memory.as_mut_ptr(), self.frame.0, 0) >= 0 };
                copied.then(|| {
                    crate::decode::pack_semi_planar(
                        [memory.data(0), memory.data(1)],
                        [memory.stride(0), memory.stride(1)],
                        self.size,
                        self.format.wide,
                    )
                })
            })
            .clone()
    }
}

/// The [`Sharer`]s alive: one for each file open on D3D12VA.
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Most files open on D3D12VA at once. FFmpeg makes a video queue for each, and an NVIDIA driver (621.24) was reported to
/// remove the device, which is the one of the whole process, at the 51st instead of answering with an error.
const MOST_OPEN: usize = 32;

/// Whether one more file may be opened on D3D12VA.
pub(crate) fn has_room() -> bool {
    OPEN.load(Ordering::Relaxed) < MOST_OPEN
}

/// Turns the decoder's frames into [`SharedPicture`]s, making each texture's handle once.
pub(crate) struct Sharer {
    /// The handle of each texture, by its address; the texture is held so the address stays its own.
    handles: HashMap<usize, (ID3D12Resource, Arc<Handle>)>,
    /// A handle could not be made: the frames are not shareable, so none is tried again.
    broken: bool,
}

impl Default for Sharer {
    fn default() -> Self {
        OPEN.fetch_add(1, Ordering::Relaxed);
        Self {
            handles: HashMap::new(),
            broken: false,
        }
    }
}

impl Drop for Sharer {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::Relaxed);
    }
}

// SAFETY: D3D12 objects are free threaded; the sharer is used by the decoding thread only.
unsafe impl Send for Sharer {}

/// Most textures whose handles are kept (a decoder's pool is a few dozen frames).
const MAX_HANDLES: usize = 64;

impl Sharer {
    /// `picture` (a frame of a D3D12VA decoder) as a shared picture, once its decode has finished;
    /// `format` gives how it is read from whether its samples are 16 bits. `None` leaves it to the
    /// copy to memory.
    pub(crate) fn share(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> YuvFormat,
    ) -> Option<Arc<dyn SharedPicture>> {
        if self.broken {
            return None;
        }
        // SAFETY: `picture` is a valid frame; a D3D12 one points to an `AVD3D12VAFrame` in `data[0]`,
        // which its buffer keeps alive.
        let (raw, source) = unsafe {
            let raw = picture.as_ptr();
            if (*raw).format != AVPixelFormat::AV_PIX_FMT_D3D12 as i32 {
                return None;
            }
            (raw, (*raw).data[0].cast::<Frame>().as_ref()?)
        };
        // SAFETY: the interface pointers of the frame are valid while the frame is.
        let (texture, fence) = unsafe {
            (
                ID3D12Resource::from_raw_borrowed(&source.texture)?,
                ID3D12Fence::from_raw_borrowed(&source.sync.fence)?,
            )
        };
        // SAFETY: the fence and its event belong to the frame; the wait ends by the timeout.
        unsafe {
            // Asked again after each wait: one that timed out leaves the event to be set later, for another picture.
            while fence.GetCompletedValue() < source.sync.fence_value {
                let event = HANDLE(source.sync.event);
                if event.is_invalid()
                    || fence
                        .SetEventOnCompletion(source.sync.fence_value, event)
                        .is_err()
                    || WaitForSingleObject(event, WAIT_MS) != WAIT_OBJECT_0
                {
                    return None;
                }
            }
        }
        // SAFETY: the texture is valid.
        let desc = unsafe { texture.GetDesc() };
        let wide = match desc.Format {
            DXGI_FORMAT_NV12 => false,
            DXGI_FORMAT_P010 => true,
            _ => return None,
        };
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.MipLevels != 1
            || desc.SampleDesc.Count != 1
        {
            return None;
        }
        let key = texture.as_raw() as usize;
        let handle = match self.handles.get(&key) {
            Some((_, handle)) => Arc::clone(handle),
            None => {
                let Some(handle) = make_handle(texture) else {
                    self.broken = true;
                    return None;
                };
                if self.handles.len() >= MAX_HANDLES {
                    self.handles.clear();
                }
                self.handles
                    .insert(key, (texture.clone(), Arc::clone(&handle)));
                handle
            }
        };
        // SAFETY: `raw` is a valid frame; the clone is a new reference to it.
        let held = Held(unsafe { av_frame_clone(raw) });
        if held.0.is_null() {
            return None;
        }
        Some(Arc::new(Picture {
            frame: held,
            handle,
            layer: u32::try_from(source.subresource_index).ok()?,
            size: (picture.width(), picture.height()),
            texture: (
                u32::try_from(desc.Width).ok()?,
                desc.Height,
                u32::from(desc.DepthOrArraySize),
            ),
            format: format(wide),
            planes: OnceLock::new(),
        }))
    }
}

/// An NT handle of `texture` that another device opens, which only a texture in a shared heap has.
fn make_handle(texture: &ID3D12Resource) -> Option<Arc<Handle>> {
    // SAFETY: the texture is valid; a null name and no attributes make an unnamed handle.
    unsafe {
        let mut device: Option<ID3D12Device> = None;
        texture.GetDevice(&mut device).ok()?;
        let device = device?;
        // GENERIC_ALL
        let raw = device
            .CreateSharedHandle(texture, None, 0x1000_0000, PCWSTR::null())
            .ok()?;
        let luid = device.GetAdapterLuid();
        Some(Arc::new(Handle {
            raw: raw.0 as isize,
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            luid: luid_bits(luid),
        }))
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    use windows::core::Interface;

    use super::{Id, MOST_OPEN, Sharer, has_room, own_device, takes};

    #[test]
    fn the_files_should_share_a_device_until_windows_removes_it() {
        // SAFETY: plain DXGI and D3D12 calls with valid arguments.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
            let Ok(adapter) = factory.EnumAdapters1(0) else {
                return;
            };
            let Some(first) = own_device(&adapter) else {
                eprintln!("not tested: this Windows has one D3D12 device for the whole process");
                return;
            };
            assert!(own_device(&adapter).as_ref() == Some(&first));
            first.cast::<ID3D12Device5>().unwrap().RemoveDevice();
            let second = own_device(&adapter).expect("a new device while the old one is held");
            assert!(second != first && second.GetDeviceRemovedReason().is_ok());
        }
    }

    #[test]
    fn a_size_no_card_decodes_should_not_be_taken() {
        // Without a card that decodes (CI) nothing is taken.
        for codec in [Id::H264, Id::HEVC, Id::VP9, Id::AV1] {
            assert!(!takes(codec, false, 32_768, 1_080), "{codec:?}");
        }
    }

    #[test]
    fn the_files_on_d3d12va_should_be_counted_while_they_are_open() {
        let mut open: Vec<_> = (0..MOST_OPEN).map(|_| Sharer::default()).collect();
        assert!(!has_room());
        open.clear();
        assert!(has_room());
    }
}
