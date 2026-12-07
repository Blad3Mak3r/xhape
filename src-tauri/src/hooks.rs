//! What `xhape_app` still asks of the code that has not moved into it (see `xhape_app::Hooks`). Each
//! method goes when the S1 item it names lands.

use std::sync::Arc;

use std::collections::HashSet;
use std::sync::PoisonError;
use tauri::AppHandle;

use tauri::Manager;
use xhape_app::control::{SharedLearn, VjInput};
use xhape_app::transport::SharedOutput;
use xhape_app::{Hooks, SharedSession};
use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_engine::output::OutputError;
use xhape_engine::show::ShowCommand;
use xhape_engine::transport::Command;
use xhape_project::vj_feedback::{self, Lights as PadLights, Pad};
use xhape_project::{FrameRate, VideoAsset};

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

    fn send_transport(&self, output: &SharedOutput, command: Command) -> Result<(), OutputError> {
        crate::voice_commands::send_transport(
            &self.app.state::<Arc<crate::voice_commands::VoiceState>>(),
            output,
            command,
        )
    }

    fn send_show(&self, output: &SharedOutput, command: ShowCommand) -> Result<(), OutputError> {
        crate::voice_commands::send_show(
            &self.app.state::<Arc<crate::voice_commands::VoiceState>>(),
            output,
            command,
        )
    }

    fn vj_runner(&self, learn: SharedLearn, port: String) -> Box<dyn VjInput> {
        Box::new(crate::vj_control::VjRunner::new(
            self.app.clone(),
            learn,
            port,
        ))
    }

    /// The pads of the VJ mappings with what they show now, and the colours of the grid. The
    /// playing clips are read first and the session is only tried, so the window never waits for
    /// the lights.
    fn vj_pads(&self) -> (Vec<Pad>, Option<PadLights>) {
        let (playing, paused, blackout) = {
            let grid = self.app.state::<crate::vj_commands::SharedGrid>();
            let grid = grid.lock().unwrap_or_else(PoisonError::into_inner);
            let clips: HashSet<String> = grid
                .play
                .playing()
                .values()
                .filter_map(|launched| launched.clip.clone())
                .collect();
            (clips, grid.paused(), grid.play.blackout())
        };
        let session = crate::core(&self.app).session().clone();
        let Ok(session) = session.try_lock() else {
            return (Vec::new(), None);
        };
        session.vj_project().map_or((Vec::new(), None), |project| {
            (
                vj_feedback::pads(&project.vj, &|id| playing.contains(id), paused, blackout),
                project.vj.lights,
            )
        })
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
