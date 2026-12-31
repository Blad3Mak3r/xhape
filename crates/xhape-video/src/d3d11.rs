//! The trial of [`xhape_core::vulkan_trial`]: decoding with D3D11VA into textures that a Vulkan screen opens. Only
//! `XHAPE_VULKAN_DECODE` turns it on; the pictures of everyone else come from [`crate::d3d12`].
//!
//! FFmpeg's header (`hwcontext_d3d11va.h`) is not bound by `ffmpeg-sys-next`, so its device struct is declared by
//! hand, as FFmpeg 9.1 has it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use ffmpeg_next::ffi::{
    AVBufferRef, AVHWDeviceContext, AVHWDeviceType, AVHWFramesContext, AVPixelFormat,
    av_buffer_unref, av_hwdevice_ctx_alloc, av_hwdevice_ctx_init,
};
use ffmpeg_next::frame;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, LUID, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_FENCE_FLAG_NONE,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11CreateDevice, ID3D11Device, ID3D11Device5, ID3D11DeviceContext,
    ID3D11DeviceContext4, ID3D11Fence, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory6, IDXGIResource1,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};
use xhape_core::{SharedPicture, VulkanTrial, Yuv420};

use crate::d3d12::{Handle, WAIT_MS, shared_picture};

/// `AVD3D11VADeviceContext`.
#[repr(C)]
struct DeviceContext {
    device: *mut c_void,
    device_context: *mut c_void,
    video_device: *mut c_void,
    video_context: *mut c_void,
    lock: Option<unsafe extern "C" fn(*mut c_void)>,
    unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    lock_ctx: *mut c_void,
    bind_flags: u32,
    misc_flags: u32,
}

const _: () = assert!(size_of::<DeviceContext>() == 64);

/// What a texture needs to be opened by another API through an NT handle.
const SHARED: u32 = (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32;

/// Most textures the pictures are copied into: past it, screens hold more than they should.
const MAX_COPIES: usize = 32;

/// A D3D11VA device on the high performance adapter; for [`VulkanTrial::Direct`] its decoders write textures that
/// can be shared, which a driver may refuse (the decoder then fails to open and the clip goes to the CPU).
pub(crate) fn device(trial: VulkanTrial) -> Option<*mut AVBufferRef> {
    // SAFETY: plain DXGI and D3D11 calls with valid arguments.
    let device = unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let adapter: IDXGIAdapter = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            .ok()?;
        let (mut device, mut context) = (None::<ID3D11Device>, None::<ID3D11DeviceContext>);
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .ok()?;
        // As FFmpeg does with the devices it makes.
        let _ = context?
            .cast::<ID3D11Multithread>()
            .ok()?
            .SetMultithreadProtected(true);
        device?
    };
    // SAFETY: the context is not initialised yet, so its fields are the caller's to set; it takes
    // over the device reference (and releases it when initialising fails).
    unsafe {
        let mut buffer = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        if buffer.is_null() {
            return None;
        }
        let context = (*buffer).data.cast::<AVHWDeviceContext>();
        let hwctx = (*context).hwctx.cast::<DeviceContext>();
        (*hwctx).device = device.into_raw();
        if trial == VulkanTrial::Direct {
            (*hwctx).misc_flags = SHARED;
        }
        if av_hwdevice_ctx_init(buffer) < 0 {
            av_buffer_unref(&mut buffer);
            return None;
        }
        Some(buffer)
    }
}

/// The lock of FFmpeg's device context, given back when dropped.
struct Locked<'a>(&'a DeviceContext);

impl<'a> Locked<'a> {
    fn new(context: &'a DeviceContext) -> Self {
        if let Some(lock) = context.lock {
            // SAFETY: the callback and its argument are FFmpeg's, valid while the device is.
            unsafe { lock(context.lock_ctx) };
        }
        Self(context)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        if let Some(unlock) = self.0.unlock {
            // SAFETY: as when it was locked, which this thread did.
            unsafe { unlock(self.0.lock_ctx) };
        }
    }
}

/// Tells when the GPU has done what the context was asked.
struct Reached {
    fence: ID3D11Fence,
    value: u64,
    event: HANDLE,
}

impl Reached {
    fn new(device: &ID3D11Device) -> Option<Self> {
        let mut fence = None;
        // SAFETY: the device is valid; the event has no name.
        unsafe {
            device
                .cast::<ID3D11Device5>()
                .ok()?
                .CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)
                .ok()?;
            Some(Self {
                fence: fence?,
                value: 0,
                event: CreateEventW(None, false, false, None).ok()?,
            })
        }
    }

    /// Asks the GPU to say when it gets here. The caller holds the context.
    fn mark(&mut self, context: &ID3D11DeviceContext) -> Option<()> {
        self.value += 1;
        // SAFETY: the context and the fence are of one device.
        unsafe {
            context
                .cast::<ID3D11DeviceContext4>()
                .ok()?
                .Signal(&self.fence, self.value)
                .ok()?;
            context.Flush();
        }
        Some(())
    }

    fn wait(&self) -> bool {
        // SAFETY: the event is ours; the wait ends by the timeout.
        unsafe {
            self.fence.GetCompletedValue() >= self.value
                || (self
                    .fence
                    .SetEventOnCompletion(self.value, self.event)
                    .is_ok()
                    && WaitForSingleObject(self.event, WAIT_MS) == WAIT_OBJECT_0)
        }
    }
}

impl Drop for Reached {
    fn drop(&mut self) {
        // SAFETY: the event was made with the fence and is closed once, here.
        let _ = unsafe { CloseHandle(self.event) };
    }
}

/// Turns the decoder's frames into [`SharedPicture`]s.
pub(crate) struct Sharer {
    trial: VulkanTrial,
    /// The decoder's texture, an array with every picture, with its handle.
    decoded: HashMap<usize, (ID3D11Texture2D, Arc<Handle>)>,
    /// The textures the pictures are copied into; one is free once only this holds its handle.
    copies: Vec<(ID3D11Texture2D, Arc<Handle>)>,
    reached: Option<Reached>,
    /// The frames are not shareable, so none is tried again.
    broken: bool,
}

// SAFETY: D3D11 textures and fences are free threaded, and the context is used under FFmpeg's lock; the sharer is used
// by the decoding thread only.
unsafe impl Send for Sharer {}

impl Sharer {
    pub(crate) fn new(trial: VulkanTrial) -> Self {
        Self {
            trial,
            decoded: HashMap::new(),
            copies: Vec::new(),
            reached: None,
            broken: false,
        }
    }

    /// `picture` (a frame of a D3D11VA decoder) as a shared picture, once the GPU has finished it; `format` gives how
    /// it is read from whether its samples are 16 bits. `None` leaves it to the copy to memory.
    pub(crate) fn share(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        if self.broken {
            return None;
        }
        // SAFETY: `picture` is a valid frame; a D3D11 one has its texture in `data[0]`, the index in the array in
        // `data[1]`, and the contexts it came from in `hw_frames_ctx`, all alive while the frame is.
        let (texture, index, hwctx) = unsafe {
            let raw = picture.as_ptr();
            if (*raw).format != AVPixelFormat::AV_PIX_FMT_D3D11 as i32
                || (*raw).hw_frames_ctx.is_null()
            {
                return None;
            }
            let frames = (*(*raw).hw_frames_ctx).data.cast::<AVHWFramesContext>();
            let hwctx = (*(*frames).device_ctx).hwctx.cast::<DeviceContext>();
            (
                ID3D11Texture2D::from_raw_borrowed(&(*raw).data[0].cast::<c_void>())?.clone(),
                u32::try_from((*raw).data[1] as usize).ok()?,
                hwctx.as_ref()?,
            )
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture is valid and `desc` outlives the call.
        unsafe { texture.GetDesc(&mut desc) };
        let wide = match desc.Format {
            DXGI_FORMAT_NV12 => false,
            DXGI_FORMAT_P010 => true,
            _ => return None,
        };
        // SAFETY: the pointers are the device's own, valid while the frame is.
        let (device, context) = unsafe {
            (
                ID3D11Device::from_raw_borrowed(&hwctx.device)?,
                ID3D11DeviceContext::from_raw_borrowed(&hwctx.device_context)?,
            )
        };
        let opened = match self.trial {
            VulkanTrial::Direct => self
                .decoded(device, &texture)
                .map(|handle| (handle, index, desc.ArraySize)),
            VulkanTrial::Copy => self.free_copy(device, &desc).map(|(copy, handle)| {
                let _locked = Locked::new(hwctx);
                // SAFETY: both textures are of the device, with the same size and format and one mip, so the
                // subresource is the index in the array.
                unsafe {
                    context.CopySubresourceRegion(&copy, 0, 0, 0, 0, &texture, index, None);
                }
                (handle, 0, 1)
            }),
        };
        let Some((handle, layer, layers)) = opened else {
            self.broken = true;
            return None;
        };
        if self.reached.is_none() {
            self.reached = Reached::new(device);
        }
        let marked = self.reached.as_mut().and_then(|reached| {
            let _locked = Locked::new(hwctx);
            reached.mark(context)
        });
        if marked.is_none() || !self.reached.as_ref().is_some_and(Reached::wait) {
            return None;
        }
        let size = (desc.Width, desc.Height, layers);
        shared_picture(picture, handle, layer, size, format(wide))
    }

    /// The handle of the decoder's own texture, made once.
    fn decoded(&mut self, device: &ID3D11Device, texture: &ID3D11Texture2D) -> Option<Arc<Handle>> {
        let key = texture.as_raw() as usize;
        if let Some((_, handle)) = self.decoded.get(&key) {
            return Some(Arc::clone(handle));
        }
        let handle = make_handle(device, texture)?;
        self.decoded
            .insert(key, (texture.clone(), Arc::clone(&handle)));
        Some(handle)
    }

    /// A texture like one picture of `decoded` that no screen reads, to copy it into.
    fn free_copy(
        &mut self,
        device: &ID3D11Device,
        decoded: &D3D11_TEXTURE2D_DESC,
    ) -> Option<(ID3D11Texture2D, Arc<Handle>)> {
        if let Some((copy, handle)) = self
            .copies
            .iter()
            .find(|(_, handle)| Arc::strong_count(handle) == 1)
        {
            return Some((copy.clone(), Arc::clone(handle)));
        }
        if self.copies.len() == MAX_COPIES {
            return None;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            ArraySize: 1,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            MiscFlags: SHARED,
            ..*decoded
        };
        let mut copy = None;
        // SAFETY: the description and the place for the answer outlive the call.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut copy)) }.ok()?;
        let copy = copy?;
        let handle = make_handle(device, &copy)?;
        self.copies.push((copy.clone(), Arc::clone(&handle)));
        Some((copy, handle))
    }
}

/// An NT handle of `texture`, which only one made to be shared has.
fn make_handle(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Option<Arc<Handle>> {
    // SAFETY: the device and the texture are valid; a null name and no attributes make an unnamed handle.
    unsafe {
        let adapter = device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?;
        let luid: LUID = adapter.GetDesc().ok()?.AdapterLuid;
        let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
        let raw = texture
            .cast::<IDXGIResource1>()
            .ok()?
            .CreateSharedHandle(None, access, PCWSTR::null())
            .ok()?;
        Some(Arc::new(Handle::new(raw, luid)))
    }
}
