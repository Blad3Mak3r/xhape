//! The trial of [`xhape_core::vulkan_trial`]: decoding with D3D11VA into textures that a Vulkan screen opens. Only
//! `XHAPE_VULKAN_DECODE=copy` turns it on; the pictures of everyone else come from [`crate::d3d12`].
//!
//! Vulkan cannot open the decoder's NV12 or P010 texture itself: nothing says where Direct3D keeps its second plane, and
//! an NVIDIA RTX 4080 reported errors as soon as one was drawn. So a pass on the GPU writes each plane into a texture
//! with one plane, which has no such doubt. The picture never goes through memory, but this is one copy, not none.
//!
//! FFmpeg's header (`hwcontext_d3d11va.h`) is not bound by `ffmpeg-sys-next`, so its device struct is declared by
//! hand, as FFmpeg 9.1 has it.

use std::ffi::c_void;
use std::sync::Arc;

use ffmpeg_next::ffi::{
    AVBufferRef, AVHWDeviceContext, AVHWDeviceType, AVHWFramesContext, AVPixelFormat,
    av_buffer_unref, av_hwdevice_ctx_alloc, av_hwdevice_ctx_init,
};
use ffmpeg_next::frame;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, LUID, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_SRV_DIMENSION_TEXTURE2DARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_FENCE_FLAG_NONE, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_SDK_VERSION, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0,
    D3D11_TEX2D_ARRAY_SRV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice,
    ID3D11ComputeShader, ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
    ID3D11Fence, ID3D11Multithread, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory6, IDXGIResource1,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR, s};
use xhape_core::{SharedPicture, Yuv420};

use crate::d3d12::{Handle, Source, WAIT_MS, shared_picture};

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

/// Most pictures kept in textures of their own: past it, screens hold more than they should.
const MAX_COPIES: usize = 32;

/// A D3D11VA device on the high performance adapter.
pub(crate) fn device() -> Option<*mut AVBufferRef> {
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

/// Reads a plane of a slice of the decoder's texture into a texture of its own. FFmpeg makes its textures readable by
/// a shader.
const SPLIT: &str = "
Texture2DArray<float2> from : register(t0);
RWTexture2D<unorm float2> to : register(u0);
[numthreads(8, 8, 1)]
void main(uint3 at : SV_DispatchThreadID) { to[at.xy] = from[uint3(at.xy, 0)]; }
";

/// The threads of a side of [`SPLIT`]'s groups.
const GROUP: u32 = 8;

/// A texture with one plane, shared.
struct Plane {
    view: ID3D11UnorderedAccessView,
    format: DXGI_FORMAT,
    size: (u32, u32),
    handle: Arc<Handle>,
}

impl Plane {
    fn new(device: &ID3D11Device, format: DXGI_FORMAT, size: (u32, u32)) -> Option<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: SHARED,
        };
        let (mut texture, mut view) = (None, None);
        // SAFETY: the description and the places for the answers outlive the calls; the default view is of the whole
        // texture, which it keeps alive.
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .ok()?;
            device
                .CreateUnorderedAccessView(texture.as_ref()?, None, Some(&mut view))
                .ok()?;
        }
        Some(Self {
            view: view?,
            format,
            size,
            handle: make_handle(device, &texture?)?,
        })
    }
}

/// Turns the decoder's frames into [`SharedPicture`]s.
#[derive(Default)]
pub(crate) struct Sharer {
    split: Option<ID3D11ComputeShader>,
    /// The luma and the chroma of each picture shared; a pair is free once only this holds its handles.
    pictures: Vec<[Plane; 2]>,
    reached: Option<Reached>,
    /// The frames are not shareable, so none is tried again.
    broken: bool,
}

// SAFETY: D3D11 views, shaders and fences are free threaded, and the context is used under FFmpeg's lock; the sharer is
// used by the decoding thread only.
unsafe impl Send for Sharer {}

impl Sharer {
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
        let (wide, formats) = match desc.Format {
            DXGI_FORMAT_NV12 => (false, [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]),
            DXGI_FORMAT_P010 => (true, [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM]),
            _ => return None,
        };
        // SAFETY: the pointers are the device's own, valid while the frame is.
        let (device, context) = unsafe {
            (
                ID3D11Device::from_raw_borrowed(&hwctx.device)?,
                ID3D11DeviceContext::from_raw_borrowed(&hwctx.device_context)?,
            )
        };
        let shared = self.split(device, hwctx, context, (&texture, index), (&desc, formats));
        if shared.is_none() {
            self.broken = true;
        }
        let (luma, chroma) = shared?;
        if !self.reached.as_ref().is_some_and(Reached::wait) {
            return None;
        }
        let source = Source {
            handle: luma,
            chroma: Some(chroma),
            image: None,
            layer: 0,
            texture: (desc.Width, desc.Height, 1),
        };
        shared_picture(picture, source, format(wide))
    }

    /// Writes the planes of picture `index` of the decoder's texture into a free pair, and answers their handles.
    fn split(
        &mut self,
        device: &ID3D11Device,
        hwctx: &DeviceContext,
        context: &ID3D11DeviceContext,
        (texture, index): (&ID3D11Texture2D, u32),
        (desc, formats): (&D3D11_TEXTURE2D_DESC, [DXGI_FORMAT; 2]),
    ) -> Option<(Arc<Handle>, Arc<Handle>)> {
        if self.split.is_none() {
            self.split = Some(compile(device)?);
            self.reached = Some(Reached::new(device)?);
        }
        let sizes = [
            (desc.Width, desc.Height),
            (desc.Width.div_ceil(2), desc.Height.div_ceil(2)),
        ];
        let free = |pair: &[Plane; 2]| {
            pair.iter()
                .all(|plane| Arc::strong_count(&plane.handle) == 1)
        };
        let fits = |pair: &[Plane; 2]| {
            (0..2).all(|at| (pair[at].format, pair[at].size) == (formats[at], sizes[at]))
        };
        self.pictures.retain(|pair| fits(pair) || !free(pair));
        let at = self
            .pictures
            .iter()
            .position(|pair| fits(pair) && free(pair));
        let at = match at {
            Some(at) => at,
            None if self.pictures.len() == MAX_COPIES => return None,
            None => {
                let luma = Plane::new(device, formats[0], sizes[0])?;
                let chroma = Plane::new(device, formats[1], sizes[1])?;
                self.pictures.push([luma, chroma]);
                self.pictures.len() - 1
            }
        };
        let pair = &self.pictures[at];
        let _locked = Locked::new(hwctx);
        // SAFETY: the shader, the views and the textures are of the device, which FFmpeg's lock gives to this thread.
        unsafe {
            context.CSSetShader(self.split.as_ref(), None);
            for plane in pair {
                let view = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: plane.format,
                    ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DARRAY,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2DArray: D3D11_TEX2D_ARRAY_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                            FirstArraySlice: index,
                            ArraySize: 1,
                        },
                    },
                };
                let mut from = None;
                device
                    .CreateShaderResourceView(texture, Some(&view), Some(&mut from))
                    .ok()?;
                context.CSSetShaderResources(0, Some(&[from]));
                context.CSSetUnorderedAccessViews(0, 1, Some(&Some(plane.view.clone())), None);
                context.Dispatch(
                    plane.size.0.div_ceil(GROUP),
                    plane.size.1.div_ceil(GROUP),
                    1,
                );
            }
            // The decoder writes the texture again, and the screens read the planes.
            context.CSSetShaderResources(0, Some(&[None]));
            context.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        }
        self.reached.as_mut()?.mark(context)?;
        let [luma, chroma] = pair;
        Some((Arc::clone(&luma.handle), Arc::clone(&chroma.handle)))
    }
}

fn compile(device: &ID3D11Device) -> Option<ID3D11ComputeShader> {
    let (mut code, mut shader) = (None, None);
    // SAFETY: the source and the places for the answers outlive the calls; the blob holds the bytes it says.
    unsafe {
        D3DCompile(
            SPLIT.as_ptr().cast(),
            SPLIT.len(),
            None,
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut code,
            None,
        )
        .ok()?;
        let code = code?;
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize());
        device
            .CreateComputeShader(bytes, None, Some(&mut shader))
            .ok()?;
    }
    shader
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
