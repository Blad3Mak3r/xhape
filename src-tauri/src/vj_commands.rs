//! Tauri commands of the VJ grid: launching, the beat clock, the mappings' learn, the watches of
//! what plays, the modulated values, the capture devices, the load of the computer and the sound of
//! a video. The logic is `xhape_app::vj`; the monitor streaming is `frames`.

use tauri::AppHandle;
use tauri::ipc::Channel;
use xhape_app::vj::hardware::VjHardwareStats;
use xhape_app::vj::{BeatOp, GridState, LightsPreset, lights_preset};
use xhape_project::vj_mapping::Target;
use xhape_project::vj_modulation::Values;
use xhape_project::{Result, VideoAsset};

use crate::commands::on_core;

pub(crate) mod frames;

/// Plays a clip of the grid on its layer from its first frame; a playing clip starts again.
#[tauri::command]
pub async fn vj_launch(core: crate::Core<'_>, clip: String) -> Result<GridState> {
    on_core(&core, move |app| app.vj_launch(&clip)).await
}

/// Moves the playhead of the clip playing on a layer to `position`, a fraction of the clip's
/// length (brought into its region), as the hand scrubs.
#[tauri::command]
pub async fn vj_scrub(core: crate::Core<'_>, layer: String, position: f64) -> Result<GridState> {
    on_core(&core, move |app| app.vj_scrub(&layer, position)).await
}

/// Jumps to cue number `index` (0 to 7) of a clip.
#[tauri::command]
pub async fn vj_cue(core: crate::Core<'_>, clip: String, index: usize) -> Result<GridState> {
    on_core(&core, move |app| app.vj_cue(&clip, index)).await
}

/// Lets go of a clip: one triggered as a piano key stops.
#[tauri::command]
pub async fn vj_release(core: crate::Core<'_>, clip: String) -> Result<GridState> {
    on_core(&core, move |app| app.vj_release(&clip)).await
}

/// Launches every clip of a column.
#[tauri::command]
pub async fn vj_launch_column(core: crate::Core<'_>, column: String) -> Result<GridState> {
    on_core(&core, move |app| app.vj_launch_column(&column)).await
}

/// Launches the clips of a column on the layers of a group only.
#[tauri::command]
pub async fn vj_launch_group_column(
    core: crate::Core<'_>,
    group: String,
    column: String,
) -> Result<GridState> {
    on_core(&core, move |app| {
        app.vj_launch_group_column(&group, &column)
    })
    .await
}

/// Stops a layer, or every layer without one.
#[tauri::command]
pub async fn vj_stop(core: crate::Core<'_>, layer: Option<String>) -> Result<GridState> {
    on_core(&core, move |app| app.vj_stop(layer.as_deref())).await
}

/// Moves the crossfader: 0 is all side A, 1 all side B.
#[tauri::command]
pub async fn vj_crossfader(core: crate::Core<'_>, position: f32) -> Result<GridState> {
    on_core(&core, move |app| app.vj_crossfader(position)).await
}

/// Puts the crossfader back in the middle.
#[tauri::command]
pub async fn vj_crossfader_reset(core: crate::Core<'_>) -> Result<GridState> {
    on_core(&core, |app| app.vj_crossfader_reset()).await
}

/// Moves the composition master, leaving individual layer levels untouched.
#[tauri::command]
pub async fn vj_master(core: crate::Core<'_>, value: f32) -> Result<GridState> {
    on_core(&core, move |app| app.vj_master(value)).await
}

/// Blacks out the composition's picture or restores it, without stopping its playback.
#[tauri::command]
pub async fn vj_toggle_blackout(core: crate::Core<'_>) -> Result<GridState> {
    on_core(&core, |app| app.vj_toggle_blackout()).await
}

/// Pauses, resyncs or nudges the beat clock, and answers with what the grid plays.
#[tauri::command]
pub async fn vj_beat(core: crate::Core<'_>, op: BeatOp) -> Result<GridState> {
    on_core(&core, move |app| app.vj_beat(op)).await
}

/// Sends what the grid plays down `on_play` whenever it changes, until [`crate::watch::watch_stop`].
#[tauri::command]
pub fn vj_play_watch(core: crate::Core<'_>, on_play: Channel<GridState>) {
    let (id, send) = crate::watch::sink(on_play);
    core.vj_play_watch(id, send);
}

/// The colours a pad gets on a controller before the user changes them.
#[tauri::command]
pub fn vj_lights_preset(port: Option<String>) -> LightsPreset {
    lights_preset(port)
}

/// Waits for the next control the user touches, or the next OSC message, and makes it the source
/// of `target`; `None` stops waiting. The window asks while it is in map mode.
#[tauri::command]
pub fn vj_learn(core: crate::Core<'_>, target: Option<Target>) {
    core.vj_learn_set(target);
}

/// The modulated values of the grid now, for the inspector to mark on its controls.
#[tauri::command]
pub fn vj_modulation_watch(core: crate::Core<'_>, on_state: Channel<Values>) {
    let (id, send) = crate::watch::sink(on_state);
    core.vj_modulation_watch(id, send);
}

/// Sends the open capture's state whenever it changes, including format fallback.
#[tauri::command]
pub fn vj_capture_watch(
    core: crate::Core<'_>,
    device: String,
    on_state: Channel<serde_json::Value>,
) {
    let (id, send) = crate::watch::sink(on_state);
    core.vj_capture_watch(id, device, send);
}

/// Sends one load sample a second until the frontend stops the channel.
#[tauri::command]
pub fn vj_hardware_watch(core: crate::Core<'_>, on_stats: Channel<VjHardwareStats>) {
    let (id, send) = crate::watch::sink(on_stats);
    core.vj_hardware_watch(id, send);
}

/// Opens the sound of a video when it is added to the grid and reads its start and end, so its
/// clips play with it the first time they launch. Never fails: a video that cannot be read is
/// reported by its probe.
#[tauri::command]
pub async fn vj_prepare_sound(
    app: AppHandle,
    core: crate::Core<'_>,
    asset: VideoAsset,
) -> std::result::Result<(), ()> {
    if crate::video_commands::video_cache(&app).is_err() {
        return Ok(());
    }
    let core = std::sync::Arc::clone(&core);
    if let Err(err) =
        tauri::async_runtime::spawn_blocking(move || core.vj_prepare_sound(&asset)).await
    {
        log::warn!("the sound of a video could not be prepared: {err}");
    }
    Ok(())
}
