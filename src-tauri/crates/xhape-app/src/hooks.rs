//! What the app still asks of code that has not moved into this crate. The Tauri app implements it
//! and gives it to [`crate::App::set_hooks`]; each method names the S1 item that removes it. With
//! none set, a method answers as if there were nothing to ask.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_project::{FrameRate, ProjectError, VideoAsset};
use xhape_video::{Rate, video_seconds};

use crate::SharedSession;

/// What FFmpeg read of a video that the VJ grid needs: its length and rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoLength {
    pub frames: u64,
    /// Frames per second as `rate_num / rate_den`, e.g. 30000/1001.
    pub rate_num: u32,
    pub rate_den: u32,
    /// A still image: one frame, shown until it is stopped.
    pub still: bool,
}

impl VideoLength {
    /// How long the video lasts, in seconds.
    pub fn seconds(&self) -> f64 {
        video_seconds(Rate::new(self.rate_num, self.rate_den), self.frames)
    }
}

/// The cheap part of an open output window that the hardware watch samples.
pub struct HardwareOutput {
    pub screen: String,
    pub frames: u64,
    pub gpu: xhape_hardware::Gpu,
}

/// S1.9: what the show is drawing, which the Graph Editor's preview shows through a graph's
/// inputs.
pub trait GraphShow {
    /// The time of the show at that frame.
    fn time(&self) -> xhape_render::Time;
    /// The graphs the show draws with.
    fn graphs(&self) -> &xhape_project::graph::Library;
    /// The size of the composition.
    fn size(&self) -> (u32, u32);
    /// Whether any layer has a picture to show.
    fn has_picture(&self) -> bool;
    /// Gives `draw` the items of the show at `time`, the bottom first.
    fn with_items(
        &self,
        time: xhape_render::Time,
        keep_underlay: bool,
        draw: &mut dyn FnMut(&[xhape_render::Item<'_>]),
    );
}

pub trait Hooks: Send + Sync {
    /// S1.9: the frames of a timeline at `rate` that a video lasts; `None` when it cannot be read.
    fn video_frames(
        &self,
        _session: &SharedSession,
        _video: &VideoAsset,
        _rate: FrameRate,
    ) -> Option<u64> {
        None
    }

    /// S1.9: the sound of a video for the mixer, decoding it the first time; `None` without sound.
    fn video_sound(
        &self,
        _session: &SharedSession,
        _audio: &SharedAudio,
        _video: &VideoAsset,
    ) -> Result<Option<Arc<Decoded>>, AudioError> {
        Ok(None)
    }

    /// S1.9: whether the display `id` is connected, which the preflight of the voice checks.
    fn display_connected(&self, _id: &str) -> bool {
        true
    }

    /// S1.9: what FFmpeg read of the video `id`, if it did; never reads.
    fn video_probed(&self, _id: &str) -> Option<VideoLength> {
        None
    }

    /// S1.9: what FFmpeg read of `video` if it was read already; otherwise `None`, and it is read
    /// once, on a thread of its own. Never blocks on FFmpeg.
    fn video_known(&self, _session: &SharedSession, _video: &VideoAsset) -> Option<VideoLength> {
        None
    }

    /// S1.9: what FFmpeg reads of `video`, reading it now if it was not read yet: only for a
    /// thread that may wait.
    fn video_read(&self, _session: &SharedSession, _video: &VideoAsset) -> Option<VideoLength> {
        None
    }

    /// S1.9: where the file of `video` is on disk (copied once into the video cache when it is
    /// embedded): only for a thread that may wait.
    fn video_file(
        &self,
        _session: &SharedSession,
        _video: &VideoAsset,
    ) -> Result<PathBuf, ProjectError> {
        Err(ProjectError::Io(io::Error::other(
            "the video cache is not ready",
        )))
    }

    /// S1.9: the output windows that are open, for the load sampling of the VJ status bar.
    fn video_outputs(&self) -> Vec<HardwareOutput> {
        Vec::new()
    }

    /// S1.9: the size of the composition the clips are sized into.
    fn composition_size(&self, _session: &SharedSession) -> (u32, u32) {
        (1920, 1080)
    }

    /// S1.9: the latest frame the show drew for the project `revision`, if the editor asked for it
    /// recently and it is fresh.
    fn graph_show(&self, _revision: u64) -> Option<Arc<dyn GraphShow>> {
        None
    }

    /// S1.9: gives `draw` the pictures of the media nodes of `patch` for the editor's preview: a
    /// text block, the picture of a file, and a device only when a clip has it open. The files are
    /// decoded here and kept in `stills`.
    fn graph_media(
        &self,
        _patch: &xhape_project::graph::Patch,
        _size: (u32, u32),
        _stills: &mut xhape_video::Stills,
        draw: &mut dyn FnMut(&[xhape_render::GraphMedia<'_>]),
    ) {
        draw(&[]);
    }

    /// S1.9: how many times the graphics device and the output surface were lost.
    fn render_faults(&self) -> (u64, u64) {
        (0, 0)
    }
}

/// The hooks of an app that set none.
pub(crate) struct NoHooks;

impl Hooks for NoHooks {}
