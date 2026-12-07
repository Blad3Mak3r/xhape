//! What `xhape_app` still asks of the code that has not moved into it (see `xhape_app::Hooks`). Each
//! method goes when the S1 item it names lands.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Manager};
use xhape_app::hooks::{GraphShow, HardwareOutput, VideoLength};
use xhape_app::{Hooks, SharedSession};
use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_project::{FrameRate, ProjectError, VideoAsset};

pub(crate) struct Pending {
    pub(crate) app: AppHandle,
}

impl Hooks for Pending {
    fn video_frames(
        &self,
        session: &SharedSession,
        video: &VideoAsset,
        rate: FrameRate,
    ) -> Option<u64> {
        crate::video_commands::timeline_frames_of(session, video, rate)
    }

    fn video_sound(
        &self,
        session: &SharedSession,
        audio: &SharedAudio,
        video: &VideoAsset,
    ) -> Result<Option<Arc<Decoded>>, AudioError> {
        crate::video_commands::load_audio(session, audio, video)
    }

    fn display_connected(&self, id: &str) -> bool {
        crate::video_output::connected(&self.app, id)
    }

    fn video_probed(&self, id: &str) -> Option<VideoLength> {
        crate::video_commands::video_length(id)
    }

    fn video_known(&self, session: &SharedSession, video: &VideoAsset) -> Option<VideoLength> {
        crate::video_commands::known_probe(session, video)
            .as_ref()
            .map(length_of)
    }

    fn video_read(&self, session: &SharedSession, video: &VideoAsset) -> Option<VideoLength> {
        crate::video_commands::read_probe(session, video)
            .as_ref()
            .map(length_of)
    }

    fn video_file(
        &self,
        session: &SharedSession,
        video: &VideoAsset,
    ) -> Result<PathBuf, ProjectError> {
        crate::video_commands::video_file(session, video)
    }

    fn video_outputs(&self) -> Vec<HardwareOutput> {
        self.app
            .state::<crate::video_output::SharedVideoOutput>()
            .hardware_outputs()
    }

    fn composition_size(&self, session: &SharedSession) -> (u32, u32) {
        crate::video_output::composition_size(session)
    }

    fn graph_show(&self, revision: u64) -> Option<Arc<dyn GraphShow>> {
        let frame = self
            .app
            .state::<crate::video_output::SharedVideoOutput>()
            .graph_feed
            .sample(revision)?;
        Some(frame)
    }

    fn graph_media(
        &self,
        patch: &xhape_project::graph::Patch,
        size: (u32, u32),
        stills: &mut xhape_video::Stills,
        draw: &mut dyn FnMut(&[xhape_render::GraphMedia<'_>]),
    ) {
        let media = crate::video_output::preview_media(&self.app, patch, size, stills);
        draw(&crate::video_output::media_pictures("preview", &media));
    }

    fn render_faults(&self) -> (u64, u64) {
        (
            xhape_render::device_resets(),
            xhape_render::surface_losses(),
        )
    }
}

/// What the VJ grid needs of a probe: the length and rate of the video.
pub(crate) fn length_of(probe: &crate::video_commands::VideoProbe) -> VideoLength {
    VideoLength {
        frames: probe.frames,
        rate_num: probe.rate_num,
        rate_den: probe.rate_den,
        still: probe.still,
    }
}
