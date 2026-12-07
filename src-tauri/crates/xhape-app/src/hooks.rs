//! What the app still asks of code that has not moved into this crate. The Tauri app implements it
//! and gives it to [`crate::App::set_hooks`]; each method names the S1 item that removes it. With
//! none set, a method answers as if there were nothing to ask.

use std::sync::Arc;

use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_engine::output::OutputError;
use xhape_engine::show::ShowPlan;
use xhape_project::{FrameRate, Project, VideoAsset};

use crate::{App, SharedSession};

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

    /// S1.5: the plan of the setlist `id`, which the output plays.
    fn prepare_show(
        &self,
        _app: &App,
        _project: &Project,
        _id: &str,
    ) -> Result<Arc<ShowPlan>, OutputError> {
        Err(OutputError::NotRunning)
    }

    /// S1.7: the output (re)started, so the sound of the VJ grid is given to it again.
    fn grid_sound_changed(&self) {}

    /// S1.7: how many reads of the grid's streamed sound found their block missing, and the bytes
    /// its blocks take.
    fn stream_stats(&self) -> (u64, usize) {
        (0, 0)
    }

    /// S1.9: how many times the graphics device and the output surface were lost.
    fn render_faults(&self) -> (u64, u64) {
        (0, 0)
    }
}

/// The hooks of an app that set none.
pub(crate) struct NoHooks;

impl Hooks for NoHooks {}
