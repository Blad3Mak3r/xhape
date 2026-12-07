//! What `xhape_app` still asks of the code that has not moved into it (see `xhape_app::Hooks`). Each
//! method goes when the S1 item it names lands.

use std::sync::Arc;

use tauri::AppHandle;
use xhape_app::{App, Hooks, SharedSession};
use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_engine::output::OutputError;
use xhape_engine::show::ShowPlan;
use xhape_project::{FrameRate, Project, VideoAsset};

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

    fn prepare_show(
        &self,
        app: &App,
        project: &Project,
        id: &str,
    ) -> Result<Arc<ShowPlan>, OutputError> {
        crate::show_commands::prepare_plan(app, project, id)
    }

    fn grid_sound_changed(&self) {
        crate::vj_audio::refresh(&self.app);
    }

    fn stream_stats(&self) -> (u64, usize) {
        let stats = crate::vj_stream::stats();
        (stats.misses, stats.bytes)
    }

    fn render_faults(&self) -> (u64, u64) {
        (
            xhape_render::device_resets(),
            xhape_render::surface_losses(),
        )
    }
}
