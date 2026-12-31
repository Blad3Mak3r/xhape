//! A reference to a decoder's frame that stays in the GPU.

use std::sync::Arc;

use ffmpeg_next::ffi::{AVFrame, av_frame_clone, av_frame_free, av_hwframe_transfer_data};
use ffmpeg_next::frame;

/// An FFmpeg frame reference, which keeps its texture out of the decoder's pool.
pub(crate) struct Held(*mut AVFrame);

// SAFETY: the frame is only read, and FFmpeg's reference counts are atomic.
unsafe impl Send for Held {}
// SAFETY: as above.
unsafe impl Sync for Held {}

impl Held {
    /// A new reference to `picture`.
    pub(crate) fn new(picture: &frame::Video) -> Option<Self> {
        // SAFETY: `picture` is a valid frame.
        let held = unsafe { av_frame_clone(picture.as_ptr()) };
        (!held.is_null()).then_some(Self(held))
    }

    /// The planes copied to memory (see [`xhape_core::yuv420_len`]), those of a picture of `size`.
    pub(crate) fn planes(&self, size: (u32, u32), wide: bool) -> Option<Arc<[u8]>> {
        crate::decode::count_screen_copy();
        let mut memory = frame::Video::empty();
        // SAFETY: both frames are valid; FFmpeg allocates `memory`'s buffers.
        let copied = unsafe { av_hwframe_transfer_data(memory.as_mut_ptr(), self.0, 0) >= 0 };
        copied.then(|| {
            crate::decode::pack_semi_planar(
                [memory.data(0), memory.data(1)],
                [memory.stride(0), memory.stride(1)],
                size,
                wide,
            )
        })
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the reference is ours, freed once.
        unsafe { av_frame_free(&mut self.0) };
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}
