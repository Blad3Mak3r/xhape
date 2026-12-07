//! Tauri commands for reading imported audio: how long it is and what it looks like. The logic is
//! `xhape_app::audio`.

use std::io;
use std::sync::Arc;

use xhape_audio::AudioError;
use xhape_project::{AudioAsset, Preview};

/// Returns the real length and waveform of an asset. Run when audio is imported or a project is
/// opened; it decodes only an asset that has no stored preview yet.
#[tauri::command]
pub async fn audio_analyze(
    core: crate::Core<'_>,
    asset: AudioAsset,
) -> Result<Preview, AudioError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.audio_analyze(&asset))
        .await
        .map_err(|err| AudioError::Worker(io::Error::other(err).to_string()))?
}

/// The tempo of an asset in BPM, or `null` when it shows no steady pulse (see
/// `App::audio_detect_bpm`).
#[tauri::command]
pub async fn audio_detect_bpm(
    core: crate::Core<'_>,
    asset: AudioAsset,
) -> Result<Option<f64>, AudioError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.audio_detect_bpm(&asset))
        .await
        .map_err(|err| AudioError::Worker(io::Error::other(err).to_string()))?
}
