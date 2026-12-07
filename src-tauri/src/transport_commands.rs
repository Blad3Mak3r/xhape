//! Tauri commands for the real-time output and the transport. The logic is `xhape_app::transport`;
//! these hand its lanes a `Channel` each, as sinks, and choose the thread: no command runs on the
//! main thread, which belongs to the window. The heavy ones (opening devices, decoding, joining
//! threads) use the blocking pool, the small ones (`transport_*`, a fader) the command thread pool.

use std::sync::Arc;

use tauri::State;
use tauri::ipc::Channel;
use xhape_app::App;
use xhape_app::transport::{AttachedOutput, AudioRoutingState, OutputSetup, OutputSinks};
use xhape_engine::cues::LiveState;
use xhape_engine::mixer::TrackPeak;
use xhape_engine::output::{OutputError, OutputInfo, Position, Reconfigured};
use xhape_engine::transport::Command;
use xhape_project::{FrameRate, Project, Tempo, TempoChange};

use crate::Core;
use crate::voice_commands::VoiceState;

pub(crate) use xhape_app::transport::{
    SharedOutput, is_playing, light_snapshot, running_info, send, show_reader, show_send, snapshot,
};

/// The channels of a window as the sinks the lanes of an output send to.
fn sinks(
    on_position: Channel<Position>,
    on_levels: Channel<Vec<TrackPeak>>,
    on_live: Channel<LiveState>,
    on_audio_routing: Channel<AudioRoutingState>,
) -> OutputSinks {
    OutputSinks {
        position: Arc::new(move |value| on_position.send(value).is_ok()),
        levels: Arc::new(move |value| on_levels.send(value).is_ok()),
        live: Arc::new(move |value| on_live.send(value).is_ok()),
        routing: Arc::new(move |value| on_audio_routing.send(value).is_ok()),
    }
}

/// Runs a method of the application on the blocking pool.
async fn blocking<T, F>(core: &Core<'_>, op: F) -> Result<T, OutputError>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T, OutputError> + Send + 'static,
{
    let core = Arc::clone(core);
    tauri::async_runtime::spawn_blocking(move || op(&core))
        .await
        .map_err(|err| OutputError::Stream(err.to_string()))?
}

/// Starts the output with no window listening, for the remote control and the OSC API.
pub(crate) async fn start_silent(
    core: Arc<App>,
    project: Project,
    setlist_id: Option<String>,
) -> Result<OutputInfo, OutputError> {
    tauri::async_runtime::spawn_blocking(move || {
        core.output_start(project, false, false, setlist_id, OutputSinks::silent())
    })
    .await
    .map_err(|err| OutputError::Stream(err.to_string()))?
}

/// Closes the running output, if any, off the main thread: stopping waits for threads, and the lock
/// must be free for the `transport_*` commands, which run there, in the meantime.
pub(crate) async fn release(output: &SharedOutput) {
    let output = Arc::clone(output);
    let _ =
        tauri::async_runtime::spawn_blocking(move || xhape_app::transport::release(&output)).await;
}

/// Opening devices and joining threads can block, so both run off the main thread.
// A Tauri command takes the managed state it uses and each channel the window gives it as an
// argument of its own, so it cannot be narrower.
#[expect(
    clippy::too_many_arguments,
    reason = "injected state and channels of a command"
)]
#[tauri::command]
pub async fn output_start(
    core: Core<'_>,
    project: Project,
    advance: bool,
    audition: bool,
    setlist_id: Option<String>,
    on_position: Channel<Position>,
    on_levels: Channel<Vec<TrackPeak>>,
    on_live: Channel<LiveState>,
    on_audio_routing: Channel<AudioRoutingState>,
) -> Result<OutputInfo, OutputError> {
    let sinks = sinks(on_position, on_levels, on_live, on_audio_routing);
    blocking(&core, move |app| {
        app.output_start(project, advance, audition, setlist_id, sinks)
    })
    .await
}

#[tauri::command]
pub async fn output_reconfigure(
    core: Core<'_>,
    project: Project,
    audition: bool,
) -> Result<Reconfigured, OutputError> {
    blocking(&core, move |app| app.output_reconfigure(project, audition)).await
}

/// Replaces a window's subscriptions without opening devices or sending transport commands.
#[tauri::command(async)]
pub fn output_attach(
    core: Core<'_>,
    setup: OutputSetup,
    on_position: Channel<Position>,
    on_levels: Channel<Vec<TrackPeak>>,
    on_live: Channel<LiveState>,
    on_audio_routing: Channel<AudioRoutingState>,
) -> Option<AttachedOutput> {
    core.output_attach(
        setup,
        sinks(on_position, on_levels, on_live, on_audio_routing),
    )
}

/// Sends the project's current clips to the running output, after tracks were muted or clips
/// moved. Returns the warnings about files that could not be used.
#[tauri::command]
pub async fn output_set_clips(
    core: Core<'_>,
    project: Project,
) -> Result<Vec<String>, OutputError> {
    blocking(&core, move |app| app.output_set_clips(project)).await
}

/// Moves one track's fader on the running output, so it can follow a drag.
#[tauri::command(async)]
pub fn output_set_track_gain(
    core: Core<'_>,
    track_id: String,
    gain_db: f32,
) -> Result<(), OutputError> {
    core.output_set_track_gain(&track_id, gain_db)
}

/// Moves the metronome to the active timeline's tempo or click switch on the running output.
#[tauri::command(async)]
pub fn output_set_tempo(
    core: Core<'_>,
    tempo: Tempo,
    changes: Vec<TempoChange>,
    frame_rate: FrameRate,
) {
    core.output_set_tempo(tempo, &changes, frame_rate);
}

#[tauri::command]
pub async fn output_stop(core: Core<'_>) -> Result<(), OutputError> {
    release(core.output()).await;
    Ok(())
}

#[tauri::command(async)]
pub fn transport_play(
    core: Core<'_>,
    voice: State<'_, Arc<VoiceState>>,
) -> Result<(), OutputError> {
    crate::voice_commands::send_transport(&voice, core.output(), Command::Play)
}

#[tauri::command(async)]
pub fn transport_pause(
    core: Core<'_>,
    voice: State<'_, Arc<VoiceState>>,
) -> Result<(), OutputError> {
    crate::voice_commands::send_transport(&voice, core.output(), Command::Pause)
}

/// Stops and goes back to the start of the timeline.
#[tauri::command(async)]
pub fn transport_stop(
    core: Core<'_>,
    voice: State<'_, Arc<VoiceState>>,
) -> Result<(), OutputError> {
    crate::voice_commands::send_transport(&voice, core.output(), Command::Stop)
}

/// Moves to a timecode given as a frame count.
#[tauri::command(async)]
pub fn transport_seek(
    core: Core<'_>,
    voice: State<'_, Arc<VoiceState>>,
    frame: u64,
) -> Result<(), OutputError> {
    crate::voice_commands::send_transport(&voice, core.output(), Command::Seek(frame))
}

/// The current position, or `null` when no output is running.
#[tauri::command(async)]
pub fn transport_position(core: Core<'_>) -> Option<Position> {
    core.transport_position()
}
