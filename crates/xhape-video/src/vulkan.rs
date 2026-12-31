//! The trial of [`xhape_core::vulkan_trial`] with no copy at all: FFmpeg decodes through Vulkan Video, and the screens
//! open the memory of its pictures, which two devices of one Vulkan driver can share whole (both planes).
//!
//! FFmpeg's header (`hwcontext_vulkan.h`) is not bound by `ffmpeg-sys-next`, so its structs are declared by hand, as
//! FFmpeg 9.1 has them.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Arc, OnceLock};

use ash::vk;
use ffmpeg_next::ffi::{
    AVBufferRef, AVCodecContext, AVFrame, AVHWDeviceType, AVHWFramesContext, AVPixelFormat,
    av_buffer_ref, av_buffer_unref, av_hwdevice_ctx_create, avcodec_default_get_buffer2,
};
use ffmpeg_next::frame;
use windows::Win32::Foundation::{HANDLE, LUID};
use xhape_core::{SharedPicture, VulkanImage, Yuv420};

use crate::d3d12::{Handle, Source, WAIT_MS, shared_picture};

/// `AV_NUM_DATA_POINTERS`.
const PLANES: usize = 8;

/// `AVVulkanDeviceQueueFamily`.
#[repr(C)]
struct Family {
    index: i32,
    queues: i32,
    flags: vk::QueueFlags,
    video: u32,
}

/// `AVVulkanDeviceContext`.
#[repr(C)]
struct DeviceContext {
    alloc: *const c_void,
    get_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
    instance: vk::Instance,
    physical: vk::PhysicalDevice,
    device: vk::Device,
    features: vk::PhysicalDeviceFeatures2<'static>,
    instance_extensions: *const *const c_char,
    instance_extensions_len: i32,
    device_extensions: *const *const c_char,
    device_extensions_len: i32,
    lock_queue: *const c_void,
    unlock_queue: *const c_void,
    families: [Family; 64],
    families_len: i32,
    queue_flags: vk::DeviceQueueCreateFlags,
}

type FrameLock = unsafe extern "C" fn(*mut AVHWFramesContext, *mut Frame);

/// `AVVulkanFramesContext`.
#[repr(C)]
struct FramesContext {
    tiling: vk::ImageTiling,
    usage: vk::ImageUsageFlags,
    create_next: *const c_void,
    alloc_next: [*const c_void; PLANES],
    flags: i32,
    image_flags: vk::ImageCreateFlags,
    formats: [vk::Format; PLANES],
    layers: i32,
    lock_frame: Option<FrameLock>,
    unlock_frame: Option<FrameLock>,
}

/// `AVVkFrame`: what `data[0]` of a Vulkan frame points to.
#[repr(C)]
struct Frame {
    images: [vk::Image; PLANES],
    tiling: vk::ImageTiling,
    memory: [vk::DeviceMemory; PLANES],
    sizes: [usize; PLANES],
    flags: u32,
    access: [vk::AccessFlags2; PLANES],
    layouts: [vk::ImageLayout; PLANES],
    semaphores: [vk::Semaphore; PLANES],
    values: [u64; PLANES],
    offsets: [isize; PLANES],
    families: [u32; PLANES],
    internal: *mut c_void,
}

// As a C compiler lays them out with FFmpeg's header.
const _: () = {
    assert!(size_of::<DeviceContext>() == 1360);
    assert!(std::mem::offset_of!(DeviceContext, families) == 328);
    assert!(size_of::<FramesContext>() == 144);
    assert!(size_of::<Frame>() == 536);
    assert!(std::mem::offset_of!(Frame, offsets) == 432);
};

/// The Vulkan device all the clips decode on, made once: another for each would take its time and memory again.
pub(crate) fn device() -> Option<*mut AVBufferRef> {
    static DEVICE: OnceLock<Option<usize>> = OnceLock::new();
    let device = (*DEVICE.get_or_init(|| {
        let mut device = std::ptr::null_mut();
        // SAFETY: on success `device` is a new reference, kept for as long as the process.
        let opened = unsafe {
            av_hwdevice_ctx_create(
                &mut device,
                AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        (opened >= 0 && !device.is_null()).then_some(device as usize)
    }))?;
    // SAFETY: the static holds a reference to it.
    let device = unsafe { av_buffer_ref(device as *const AVBufferRef) };
    (!device.is_null()).then_some(device)
}

/// Notes on each picture that a decoder starts which value of its semaphore says that it is decoded. Later pictures
/// that refer to it raise the value, so waiting for the last one would be waiting for those too.
pub(crate) fn note_decodes(context: &mut ffmpeg_next::codec::Context) {
    // SAFETY: the context is not open yet; the callback is FFmpeg's own with a note added.
    unsafe { (*context.as_mut_ptr()).get_buffer2 = Some(get_buffer) };
}

unsafe extern "C" fn get_buffer(
    context: *mut AVCodecContext,
    picture: *mut AVFrame,
    flags: i32,
) -> i32 {
    // SAFETY: FFmpeg calls this with a valid context and frame; a Vulkan frame points to an `AVVkFrame`. `opaque` is
    // the application's, and is copied to the references of the frame.
    unsafe {
        let got = avcodec_default_get_buffer2(context, picture, flags);
        if got >= 0 && (*picture).format == AVPixelFormat::AV_PIX_FMT_VULKAN as i32 {
            let value = (*(*picture).data[0].cast::<Frame>()).values[0] + 1;
            (*picture).opaque = value as usize as *mut c_void;
        }
        got
    }
}

/// A reference to one of FFmpeg's buffers.
struct Buffer(*mut AVBufferRef);

impl Buffer {
    /// # Safety
    /// `buffer` is valid.
    unsafe fn new(buffer: *const AVBufferRef) -> Option<Self> {
        // SAFETY: the caller's.
        let buffer = unsafe { av_buffer_ref(buffer) };
        (!buffer.is_null()).then_some(Self(buffer))
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the reference is ours, freed once.
        unsafe { av_buffer_unref(&mut self.0) };
    }
}

/// Turns the decoder's frames into [`SharedPicture`]s, making each picture's handle once.
#[derive(Default)]
pub(crate) struct Sharer {
    gpu: Option<Gpu>,
    /// The pool the handles are of, held so that the memory they are found by stays the same.
    pool: Option<Buffer>,
    handles: HashMap<vk::DeviceMemory, Arc<Handle>>,
    /// The frames are not shareable, so none is tried again.
    broken: bool,
}

// SAFETY: FFmpeg's reference counts are atomic, and the sharer is used by the decoding thread only.
unsafe impl Send for Sharer {}

impl Sharer {
    /// `picture` (a frame of a Vulkan decoder) as a shared picture, once the GPU has finished it; `format` gives how
    /// it is read from whether its samples are 16 bits. `None` leaves it to the copy to memory.
    pub(crate) fn share(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        if self.broken {
            return None;
        }
        let shared = self.open(picture, format);
        self.broken = shared.is_none();
        shared
    }

    fn open(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        // SAFETY: `picture` is a valid frame; a Vulkan one points to an `AVVkFrame` in `data[0]`, and comes from the
        // contexts in `hw_frames_ctx`. They live while the frame does.
        let (raw, buffer, frames) = unsafe {
            let raw = picture.as_ptr();
            if (*raw).format != AVPixelFormat::AV_PIX_FMT_VULKAN as i32
                || (*raw).hw_frames_ctx.is_null()
            {
                return None;
            }
            let frames = (*(*raw).hw_frames_ctx).data.cast::<AVHWFramesContext>();
            ((*raw).data[0].cast::<Frame>(), (*raw).hw_frames_ctx, frames)
        };
        // SAFETY: as above.
        let (frame, pool, device, size) = unsafe {
            (
                raw.as_ref()?,
                (*frames).hwctx.cast::<FramesContext>().as_ref()?,
                (*(*frames).device_ctx)
                    .hwctx
                    .cast::<DeviceContext>()
                    .as_ref()?,
                (
                    u32::try_from((*frames).width).ok()?,
                    u32::try_from((*frames).height).ok()?,
                ),
            )
        };
        let wide = match pool.formats[0] {
            vk::Format::G8_B8R8_2PLANE_420_UNORM => false,
            vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16 => true,
            _ => return None,
        };
        if frame.images[1] != vk::Image::null() || frame.offsets[0] != 0 || pool.layers != 1 {
            return None;
        }
        // SAFETY: the contexts are valid.
        unsafe {
            if self.gpu.is_none() {
                self.gpu = Some(Gpu::new((*frames).device_ref, device)?);
            }
            if self
                .pool
                .as_ref()
                .is_none_or(|held| (*held.0).data != (*buffer).data)
            {
                self.handles.clear();
                self.pool = Some(Buffer::new(buffer)?);
            }
        }
        let gpu = self.gpu.as_ref()?;
        // SAFETY: the frame, its contexts and the GPU's objects are of one device.
        let (image, handle) = unsafe {
            let noted = (*picture.as_ptr()).opaque as u64;
            gpu.wait(
                raw,
                frames,
                pool,
                (!picture.is_interlaced()).then_some(noted),
            )?;
            let memory = (*raw).memory[0];
            let handle = match self.handles.get(&memory) {
                Some(handle) => Arc::clone(handle),
                None => {
                    let handle = gpu.export(memory)?;
                    self.handles.insert(memory, Arc::clone(&handle));
                    handle
                }
            };
            (gpu.describe(raw, pool, size), handle)
        };
        shared_picture(
            picture,
            Source {
                handle,
                chroma: None,
                image: Some(image),
                layer: 0,
                texture: (size.0, size.1, 1),
            },
            format(wide),
        )
    }
}

/// FFmpeg's own device, to give its pictures over to the screens.
struct Gpu {
    instance: ash::Instance,
    device: ash::Device,
    physical: vk::PhysicalDevice,
    /// The families FFmpeg shares its pictures between.
    families: Vec<u32>,
    luid: LUID,
    /// Keeps the device: the last to go.
    _device: Buffer,
}

impl Gpu {
    /// # Safety
    /// `hwctx` is the Vulkan part of the device that `reference` keeps alive.
    unsafe fn new(reference: *const AVBufferRef, hwctx: &DeviceContext) -> Option<Self> {
        // SAFETY: the handles are FFmpeg's, valid while the reference taken here is.
        unsafe {
            let held = Buffer::new(reference)?;
            let entry = ash::StaticFn {
                get_instance_proc_addr: hwctx.get_proc_addr?,
            };
            let instance = ash::Instance::load(&entry, hwctx.instance);
            let device = ash::Device::load(instance.fp_v1_0(), hwctx.device);
            let mut ids = vk::PhysicalDeviceIDProperties::default();
            let mut driver = vk::PhysicalDeviceDriverProperties::default();
            let mut properties = vk::PhysicalDeviceProperties2::default()
                .push_next(&mut ids)
                .push_next(&mut driver);
            instance.get_physical_device_properties2(hwctx.physical, &mut properties);
            // shortcut: the image stays in the layout of the decoder, for which it may go on being a reference, and
            // the screens read it as if it were in theirs. NVIDIA's driver is known to take it; another needs a
            // barrier here, or `VK_KHR_unified_image_layouts` in FFmpeg.
            if ids.device_luid_valid != vk::TRUE
                || driver.driver_id != vk::DriverId::NVIDIA_PROPRIETARY
            {
                return None;
            }
            let luid = u64::from_le_bytes(ids.device_luid);
            let known = usize::try_from(hwctx.families_len).ok()?;
            let mut families = Vec::new();
            for family in hwctx.families.get(..known)? {
                let index = u32::try_from(family.index).ok()?;
                if !families.contains(&index) {
                    families.push(index);
                }
            }
            Some(Self {
                instance,
                device,
                physical: hwctx.physical,
                families,
                luid: LUID {
                    LowPart: luid as u32,
                    HighPart: (luid >> 32) as i32,
                },
                _device: held,
            })
        }
    }

    /// Waits for the GPU to have decoded the picture: for the value `decoded` of its semaphore, or for all that uses it
    /// so far without one, as when its two fields are decoded apart.
    ///
    /// # Safety
    /// `frame` is a frame of `frames`, whose Vulkan part is `pool`, on this device.
    unsafe fn wait(
        &self,
        frame: *mut Frame,
        frames: *mut AVHWFramesContext,
        pool: &FramesContext,
        decoded: Option<u64>,
    ) -> Option<()> {
        // SAFETY: the frame is only read under its lock, as FFmpeg asks.
        unsafe {
            if let Some(lock) = pool.lock_frame {
                lock(frames, frame);
            }
            let last = (*frame).values[0];
            let value = decoded
                .filter(|&value| value != 0)
                .unwrap_or(last)
                .min(last);
            let (semaphores, values) = ([(*frame).semaphores[0]], [value]);
            if let Some(unlock) = pool.unlock_frame {
                unlock(frames, frame);
            }
            let wait = vk::SemaphoreWaitInfo::default()
                .semaphores(&semaphores)
                .values(&values);
            self.device
                .wait_semaphores(&wait, u64::from(WAIT_MS) * 1_000_000)
                .ok()
        }
    }

    /// A handle of `memory`, which FFmpeg makes exportable where the driver can.
    ///
    /// # Safety
    /// `memory` is of this device.
    unsafe fn export(&self, memory: vk::DeviceMemory) -> Option<Arc<Handle>> {
        let info = vk::MemoryGetWin32HandleInfoKHR::default()
            .memory(memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32);
        // SAFETY: the caller's; FFmpeg turns the extension on where the driver has it, and without it ash's
        // function panics, so the extension is looked for first.
        let raw = unsafe {
            let known = self
                .instance
                .enumerate_device_extension_properties(self.physical)
                .ok()?;
            let name = ash::khr::external_memory_win32::NAME;
            if !known
                .iter()
                .any(|known| known.extension_name_as_c_str() == Ok(name))
            {
                return None;
            }
            ash::khr::external_memory_win32::Device::new(&self.instance, &self.device)
                .get_memory_win32_handle(&info)
                .ok()?
        };
        Some(Arc::new(Handle::new(HANDLE(raw as *mut c_void), self.luid)))
    }

    /// How the picture's image was made, which is how another device has to make it to open its memory.
    ///
    /// # Safety
    /// `frame` is a valid frame of `pool`.
    unsafe fn describe(
        &self,
        frame: *const Frame,
        pool: &FramesContext,
        (width, height): (u32, u32),
    ) -> VulkanImage {
        VulkanImage {
            // SAFETY: the caller's.
            memory: unsafe { (*frame).sizes[0] } as u64,
            format: pool.formats[0].as_raw(),
            size: (width, height),
            flags: pool.image_flags.as_raw(),
            usage: pool.usage.as_raw(),
            tiling: pool.tiling.as_raw(),
            families: self.families.clone(),
            next: pool.create_next as usize,
        }
    }
}
