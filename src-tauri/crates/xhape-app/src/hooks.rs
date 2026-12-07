//! What the app still asks of code that has not moved into this crate. The Tauri app implements it
//! and gives it to [`crate::App::set_hooks`]; each method names the S1 item that removes it. With
//! none set, a method answers as if there were nothing to ask.

use std::sync::Arc;

use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_project::vj_feedback::{Lights as PadLights, Pad};
use xhape_project::{FrameRate, VideoAsset};

use crate::SharedSession;
use crate::control::{NoVj, SharedLearn, VjInput};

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

    /// S1.7: the runner of the mappings of a VJ show, for the thread that executes the remote
    /// control. `learn` is the target the next control touched is to be mapped to, and `port` the
    /// name of the MIDI port the controller is on.
    fn vj_runner(&self, _learn: SharedLearn, _port: String) -> Box<dyn VjInput> {
        Box::new(NoVj)
    }

    /// S1.7: the pads the VJ mappings light with what they show now, and the colours of the grid.
    /// Empty with no VJ project open, which puts every pad out.
    fn vj_pads(&self) -> (Vec<Pad>, Option<PadLights>) {
        (Vec::new(), None)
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
