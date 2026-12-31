//! Decoding with D3D12VA into textures other devices can open (Windows, on by default, see `XHAPE_D3D12_DECODE`): a
//! decoded frame stays in the GPU as a [`SharedPicture`] instead of being copied to memory.
//!
//! FFmpeg's header (`hwcontext_d3d12va.h`) is not bound by `ffmpeg-sys-next`, so the three structs
//! read here are declared by hand, as the header has them.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::planes::Planes;
use ffmpeg_next::ffi::{
    AVBufferRef, AVFrame, AVHWDeviceContext, AVHWDeviceType, AVPixelFormat, av_buffer_unref,
    av_frame_clone, av_frame_free, av_hwdevice_ctx_alloc, av_hwdevice_ctx_init,
    av_hwframe_transfer_data,
};
use ffmpeg_next::frame;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_SHARED, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12CreateDevice, ID3D12Device,
    ID3D12Fence, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{Interface, PCWSTR};
use xhape_core::{SharedFormat, SharedPicture, VulkanImage, Yuv420};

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
pub(crate) const WAIT_MS: u32 = 1000;

/// A D3D12VA device on the adapter wgpu prefers (the high performance one) whose frames can be shared
/// with other devices: the heaps of FFmpeg's frames take the device's heap flags.
pub(crate) fn device() -> Option<*mut AVBufferRef> {
    // SAFETY: plain DXGI and D3D12 calls with valid arguments.
    let device = unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let adapter: IDXGIAdapter1 = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            .ok()?;
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).ok()?;
        device?
    };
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
        (*hwctx).heap_flags = D3D12_HEAP_FLAG_SHARED.0;
        if av_hwdevice_ctx_init(buffer) < 0 {
            av_buffer_unref(&mut buffer);
            return None;
        }
        Some(buffer)
    }
}

/// Ids of the textures shared so far.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A texture's NT handle, closed when the last picture of the texture is gone.
pub(crate) struct Handle {
    raw: isize,
    key: u64,
    luid: u64,
}

impl Handle {
    /// Takes over `raw`, a handle of a texture on the adapter `luid`.
    pub(crate) fn new(raw: HANDLE, luid: LUID) -> Self {
        Self {
            raw: raw.0 as isize,
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            luid: (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
        }
    }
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

/// Where a decoded frame is.
#[derive(Debug)]
pub(crate) struct Source {
    pub(crate) handle: Arc<Handle>,
    /// The texture of the chroma, when it is not in the same one.
    pub(crate) chroma: Option<Arc<Handle>>,
    /// The Vulkan image, when it is one.
    pub(crate) image: Option<VulkanImage>,
    pub(crate) layer: u32,
    /// The whole texture's width, height and array layers.
    pub(crate) texture: (u32, u32, u32),
}

/// A decoded frame in its D3D12 texture, or in one of [`crate::planes`] or [`crate::vulkan`].
#[derive(Debug)]
struct Picture {
    /// Before `frame`, which keeps what it points to.
    source: Source,
    frame: Held,
    /// The picture's own width and height.
    size: (u32, u32),
    format: Yuv420,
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
        self.source.handle.raw
    }

    fn key(&self) -> u64 {
        self.source.handle.key
    }

    fn adapter_luid(&self) -> u64 {
        self.source.handle.luid
    }

    fn texture_size(&self) -> (u32, u32, u32) {
        self.source.texture
    }

    fn array_layer(&self) -> u32 {
        self.source.layer
    }

    fn format(&self) -> SharedFormat {
        SharedFormat::Yuv(self.format)
    }

    fn chroma(&self) -> Option<(isize, u64)> {
        self.source
            .chroma
            .as_ref()
            .map(|chroma| (chroma.raw, chroma.key))
    }

    fn vulkan(&self) -> Option<&VulkanImage> {
        self.source.image.as_ref()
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

/// Turns the decoder's frames into [`SharedPicture`]s, making each texture's handle once.
#[derive(Default)]
pub(crate) struct Sharer {
    /// The handle of each texture, by its address; the texture is held so the address stays its own.
    handles: HashMap<usize, (ID3D12Resource, Arc<Handle>)>,
    /// Copies the pictures into textures that Vulkan opens, in that trial.
    planes: Option<Planes>,
    /// A handle could not be made: the frames are not shareable, so none is tried again.
    broken: bool,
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
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        if self.broken {
            return None;
        }
        // SAFETY: `picture` is a valid frame; a D3D12 one points to an `AVD3D12VAFrame` in `data[0]`,
        // which its buffer keeps alive.
        let source = unsafe {
            let raw = picture.as_ptr();
            if (*raw).format != AVPixelFormat::AV_PIX_FMT_D3D12 as i32 {
                return None;
            }
            (*raw).data[0].cast::<Frame>().as_ref()?
        };
        // SAFETY: the interface pointers of the frame are valid while the frame is.
        let (texture, fence) = unsafe {
            (
                ID3D12Resource::from_raw_borrowed(&source.texture)?,
                ID3D12Fence::from_raw_borrowed(&source.sync.fence)?,
            )
        };
        if xhape_core::vulkan_trial().is_some() {
            let shared = self.copy(picture, texture, (fence, source), format);
            self.broken = shared.is_none();
            return shared;
        }
        // SAFETY: the fence and its event belong to the frame; the wait ends by the timeout.
        unsafe {
            if fence.GetCompletedValue() < source.sync.fence_value {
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
        shared_picture(
            picture,
            Source {
                handle,
                chroma: None,
                image: None,
                layer: u32::try_from(source.subresource_index).ok()?,
                texture: (
                    u32::try_from(desc.Width).ok()?,
                    desc.Height,
                    u32::from(desc.DepthOrArraySize),
                ),
            },
            format(wide),
        )
    }

    /// `picture` in textures of its own, a plane in each, once the GPU has copied it.
    fn copy(
        &mut self,
        picture: &frame::Video,
        texture: &ID3D12Resource,
        (fence, source): (&ID3D12Fence, &Frame),
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        // SAFETY: the texture is valid.
        let desc = unsafe { texture.GetDesc() };
        if self.planes.is_none() {
            self.planes = Some(Planes::new(texture)?);
        }
        let layer = u32::try_from(source.subresource_index).ok()?;
        let decoded = (fence, source.sync.fence_value);
        let (luma, chroma) = self
            .planes
            .as_mut()?
            .copy((texture, &desc), layer, decoded)?;
        let source = Source {
            handle: luma,
            chroma: Some(chroma),
            image: None,
            layer: 0,
            texture: (u32::try_from(desc.Width).ok()?, desc.Height, 1),
        };
        shared_picture(picture, source, format(desc.Format == DXGI_FORMAT_P010))
    }
}

/// `picture`, a frame on the GPU that is in `source`.
pub(crate) fn shared_picture(
    picture: &frame::Video,
    source: Source,
    format: Yuv420,
) -> Option<Arc<dyn SharedPicture>> {
    // SAFETY: `picture` is a valid frame; the clone is a new reference to it.
    let frame = Held(unsafe { av_frame_clone(picture.as_ptr()) });
    if frame.0.is_null() {
        return None;
    }
    Some(Arc::new(Picture {
        source,
        frame,
        size: (picture.width(), picture.height()),
        format,
        planes: OnceLock::new(),
    }))
}

/// An NT handle of `texture` that another device opens, which only a texture in a shared heap has.
pub(crate) fn make_handle(texture: &ID3D12Resource) -> Option<Arc<Handle>> {
    // SAFETY: the texture is valid; a null name and no attributes make an unnamed handle.
    unsafe {
        let mut device: Option<ID3D12Device> = None;
        texture.GetDevice(&mut device).ok()?;
        let device = device?;
        // GENERIC_ALL
        let raw = device
            .CreateSharedHandle(texture, None, 0x1000_0000, PCWSTR::null())
            .ok()?;
        Some(Arc::new(Handle::new(raw, device.GetAdapterLuid())))
    }
}
