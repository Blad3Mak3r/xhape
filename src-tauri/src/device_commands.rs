//! Tauri commands that list and look up devices; the work is `xhape_app`'s (`devices`).

use std::io;
use std::sync::Arc;

use xhape_app::App;
use xhape_engine::devices::{AudioDevice, AudioHost, DeviceError, MidiPort};

/// Enumeration can probe hardware and block, so the commands run it off the main thread.
async fn blocking<T, F>(core: crate::Core<'_>, op: F) -> Result<T, DeviceError>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T, DeviceError> + Send + 'static,
{
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || op(&core))
        .await
        .map_err(|err| DeviceError::Io(io::Error::other(err)))?
}

#[tauri::command]
pub async fn devices_list_hosts(core: crate::Core<'_>) -> Result<Vec<AudioHost>, DeviceError> {
    blocking(core, |app| Ok(app.devices_list_hosts())).await
}

/// The output devices of the audio driver `driver` names; `null` is the system's default driver.
#[tauri::command]
pub async fn devices_list_audio(
    core: crate::Core<'_>,
    driver: Option<String>,
) -> Result<Vec<AudioDevice>, DeviceError> {
    blocking(core, move |app| {
        Ok(app.devices_list_audio(driver.as_deref()))
    })
    .await
}

#[tauri::command]
pub async fn devices_list_midi(core: crate::Core<'_>) -> Result<Vec<MidiPort>, DeviceError> {
    blocking(core, |app| app.devices_list_midi()).await
}

/// The audio device a project's name hint refers to on `driver`, or `null` when it is not connected.
#[tauri::command]
pub async fn devices_find_audio(
    core: crate::Core<'_>,
    name: String,
    driver: Option<String>,
) -> Result<Option<AudioDevice>, DeviceError> {
    blocking(core, move |app| {
        Ok(app.devices_find_audio(&name, driver.as_deref()))
    })
    .await
}

/// The MIDI port a project's name hint refers to, or `null` when it is not connected. A system
/// without MIDI support has no ports, so that also resolves to `null` instead of an error.
#[tauri::command]
pub async fn devices_find_midi(
    core: crate::Core<'_>,
    name: String,
    index: usize,
) -> Result<Option<MidiPort>, DeviceError> {
    blocking(core, move |app| Ok(app.devices_find_midi(&name, index))).await
}
