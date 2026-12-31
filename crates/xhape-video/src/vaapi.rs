//! The frames of a VA-API decoder as DMA-BUFs that the screens open (Linux, see `XHAPE_DMABUF_DECODE`): a decoded frame
//! stays in the GPU as a [`SharedPicture`] instead of being copied to memory.
//!
//! FFmpeg's header (`hwcontext_drm.h`) is not bound by `ffmpeg-sys-next`, so what is read here is declared by hand, as
//! the header has it.

use std::collections::HashMap;
use std::ffi::CString;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use ffmpeg_next::ffi::{
    AV_HWFRAME_MAP_READ, AVBufferRef, AVHWFramesContext, AVPixelFormat, av_buffer_ref,
    av_buffer_unref, av_hwframe_map,
};
use ffmpeg_next::frame;
use xhape_core::{DmaPlane, SharedFormat, SharedPicture, Yuv420};

use crate::held::Held;

/// `AV_DRM_MAX_PLANES`.
const MAX_PLANES: usize = 4;

/// `AVDRMObjectDescriptor`.
#[repr(C)]
struct Object {
    fd: i32,
    size: usize,
    format_modifier: u64,
}

/// `AVDRMPlaneDescriptor`.
#[repr(C)]
struct Plane {
    object_index: i32,
    offset: isize,
    pitch: isize,
}

/// `AVDRMLayerDescriptor`.
#[repr(C)]
struct Layer {
    format: u32,
    nb_planes: i32,
    planes: [Plane; MAX_PLANES],
}

/// `AVDRMFrameDescriptor`: what `data[0]` of a DRM frame points to.
#[repr(C)]
struct Descriptor {
    nb_objects: i32,
    objects: [Object; MAX_PLANES],
    nb_layers: i32,
    layers: [Layer; MAX_PLANES],
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Descriptor>() == 528);

/// The formats of `drm_fourcc.h` that the planes of NV12 and P010 are exported as.
const fn fourcc(code: [u8; 4]) -> u32 {
    u32::from_le_bytes(code)
}
const NV12: [u32; 2] = [fourcc(*b"R8  "), fourcc(*b"GR88")];
const P010: [u32; 2] = [fourcc(*b"R16 "), fourcc(*b"GR32")];

/// The render node of the GPU that the screens draw on, where a picture is best decoded.
pub(crate) fn screens_node() -> Option<CString> {
    let minor = xhape_core::screens_adapter()? & u64::from(u32::MAX);
    let node = format!("/dev/dri/renderD{minor}");
    Path::new(&node).exists().then(|| CString::new(node).ok())?
}

/// Ids of the surfaces shared so far.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A decoded frame in its surface.
#[derive(Debug)]
struct Picture {
    frame: Held,
    /// The same frame as DMA-BUFs, whose descriptors it closes when it goes.
    _mapped: Held,
    planes: [DmaPlane; 2],
    key: u64,
    /// The picture's own width and height.
    size: (u32, u32),
    /// The whole surface's.
    surface: (u32, u32),
    format: Yuv420,
    copied: OnceLock<Option<Arc<[u8]>>>,
}

impl SharedPicture for Picture {
    fn handle(&self) -> isize {
        self.planes[0].fd as isize
    }

    fn key(&self) -> u64 {
        self.key
    }

    /// Not told: the layout of a DMA-BUF says by itself which GPUs can read it.
    fn adapter_luid(&self) -> u64 {
        0
    }

    fn texture_size(&self) -> (u32, u32, u32) {
        (self.surface.0, self.surface.1, 1)
    }

    fn array_layer(&self) -> u32 {
        0
    }

    fn format(&self) -> SharedFormat {
        SharedFormat::Yuv(self.format)
    }

    fn dma_planes(&self) -> Option<[DmaPlane; 2]> {
        Some(self.planes)
    }

    fn planes(&self) -> Option<Arc<[u8]>> {
        let copy = || self.frame.planes(self.size, self.format.wide);
        self.copied.get_or_init(copy).clone()
    }
}

/// The pool that a decoder's surfaces come from, held so that its address stays its own.
struct Pool(*mut AVBufferRef);

impl Pool {
    fn address(&self) -> usize {
        // SAFETY: the reference is valid while it is held.
        unsafe { (*self.0).data as usize }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: the reference is ours, freed once.
        unsafe { av_buffer_unref(&mut self.0) };
    }
}

/// Turns the decoder's frames into [`SharedPicture`]s.
#[derive(Default)]
pub(crate) struct Sharer {
    pool: Option<Pool>,
    /// The key of each surface of the pool, by its id.
    keys: HashMap<usize, u64>,
    /// The driver does not export the frames in a way that is opened here, so none is tried again.
    broken: bool,
}

// SAFETY: the pool is a reference with an atomic count, only compared and freed.
unsafe impl Send for Sharer {}

impl Sharer {
    /// `picture` (a frame of a VA-API decoder) as a shared picture, once its decode has finished; `format` gives how
    /// it is read from whether its samples are 16 bits. `None` leaves it to the copy to memory.
    pub(crate) fn share(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        if self.broken {
            return None;
        }
        let shared = self.export(picture, format);
        self.broken = shared.is_none();
        shared
    }

    fn export(
        &mut self,
        picture: &frame::Video,
        format: impl FnOnce(bool) -> Yuv420,
    ) -> Option<Arc<dyn SharedPicture>> {
        // SAFETY: `picture` is a valid frame, and one of VA-API is of a pool.
        let (surface, id) = unsafe {
            let raw = picture.as_ptr();
            if (*raw).format != AVPixelFormat::AV_PIX_FMT_VAAPI as i32 {
                return None;
            }
            let pool = (*raw).hw_frames_ctx.as_ref()?;
            if self.pool.as_ref().map(Pool::address) != Some(pool.data as usize) {
                let held = av_buffer_ref(pool);
                self.pool = (!held.is_null()).then_some(Pool(held));
                self.keys.clear();
            }
            let context = pool.data.cast::<AVHWFramesContext>().as_ref()?;
            let size = (
                u32::try_from(context.width).ok()?,
                u32::try_from(context.height).ok()?,
            );
            (size, (*raw).data[3] as usize)
        };
        let mut mapped = frame::Video::empty();
        // SAFETY: both frames are valid. To be read, the frame is waited for until it is decoded.
        let descriptor = unsafe {
            (*mapped.as_mut_ptr()).format = AVPixelFormat::AV_PIX_FMT_DRM_PRIME as i32;
            let flags = AV_HWFRAME_MAP_READ as i32;
            if av_hwframe_map(mapped.as_mut_ptr(), picture.as_ptr(), flags) < 0 {
                return None;
            }
            (*mapped.as_ptr()).data[0].cast::<Descriptor>().as_ref()?
        };
        let (planes, wide) = planes(descriptor)?;
        let key = *self
            .keys
            .entry(id)
            .or_insert_with(|| NEXT_KEY.fetch_add(1, Ordering::Relaxed));
        Some(Arc::new(Picture {
            frame: Held::new(picture)?,
            _mapped: Held::new(&mapped)?,
            planes,
            key,
            size: (picture.width(), picture.height()),
            surface,
            format: format(wide),
            copied: OnceLock::new(),
        }))
    }
}

/// The luma and the chroma of `descriptor`, and whether their samples are 16 bits; `None` when they are not in a
/// single plane each, as when the driver keeps them compressed.
fn planes(descriptor: &Descriptor) -> Option<([DmaPlane; 2], bool)> {
    if descriptor.nb_layers != 2 {
        return None;
    }
    let [luma, chroma, ..] = &descriptor.layers;
    let wide = match [luma.format, chroma.format] {
        NV12 => false,
        P010 => true,
        _ => return None,
    };
    let plane = |layer: &Layer| {
        if layer.nb_planes != 1 {
            return None;
        }
        let plane = &layer.planes[0];
        let object = usize::try_from(plane.object_index).ok()?;
        if object >= usize::try_from(descriptor.nb_objects).ok()? {
            return None;
        }
        let object = descriptor.objects.get(object)?;
        Some(DmaPlane {
            fd: object.fd,
            modifier: object.format_modifier,
            offset: u64::try_from(plane.offset).ok()?,
            pitch: u64::try_from(plane.pitch).ok()?,
        })
    };
    Some(([plane(luma)?, plane(chroma)?], wide))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NV12 in one object, as Mesa exports it.
    fn nv12() -> Descriptor {
        // SAFETY: only numbers, for which zero is valid.
        let mut descriptor: Descriptor = unsafe { std::mem::zeroed() };
        descriptor.nb_objects = 1;
        descriptor.objects[0].fd = 7;
        descriptor.objects[0].format_modifier = 5;
        descriptor.nb_layers = 2;
        for (at, format) in NV12.into_iter().enumerate() {
            let layer = &mut descriptor.layers[at];
            layer.format = format;
            layer.nb_planes = 1;
            layer.planes[0].offset = at as isize * 4096;
            layer.planes[0].pitch = 256;
        }
        descriptor
    }

    #[test]
    fn planes_should_say_where_the_luma_and_the_chroma_are() {
        let plane = |offset| DmaPlane {
            fd: 7,
            modifier: 5,
            offset,
            pitch: 256,
        };
        assert_eq!(planes(&nv12()), Some(([plane(0), plane(4096)], false)));
    }

    #[test]
    fn planes_should_refuse_what_is_not_one_plane_each() {
        let mut compressed = nv12();
        compressed.layers[0].nb_planes = 2;
        assert_eq!(planes(&compressed), None);
        let mut whole = nv12();
        whole.nb_layers = 1;
        assert_eq!(planes(&whole), None);
        let mut elsewhere = nv12();
        elsewhere.layers[1].planes[0].object_index = 1;
        assert_eq!(planes(&elsewhere), None);
    }
}
