//! Tauri commands for the automatic update, and the [`Updater`] that runs on `tauri_plugin_updater`.
//!
//! The release is read from the `latest.json` the release workflow uploads to GitHub Releases
//! (the endpoint and the signing key are in `tauri.conf.json`). What is found, refused and
//! installed is `xhape_app::update`.

use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, async_runtime};
use tauri_plugin_updater::{Update, UpdaterExt};
use xhape_app::update::{UpdateError, UpdateInfo, Updater};

/// Finds and installs releases with Tauri's updater plugin. The release found waits here for the
/// install.
pub struct TauriUpdater {
    app: AppHandle,
    found: Mutex<Option<Update>>,
}

impl TauriUpdater {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            found: Mutex::default(),
        }
    }
}

impl Updater for TauriUpdater {
    fn check(&self) -> Result<Option<UpdateInfo>, String> {
        let updater = self.app.updater().map_err(|err| err.to_string())?;
        let found = async_runtime::block_on(updater.check()).map_err(|err| err.to_string())?;
        let info = found.as_ref().map(|update| UpdateInfo {
            version: update.version.clone(),
            notes: update.body.clone(),
            date: update.date.map(|date| date.to_string()),
        });
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = found;
        Ok(info)
    }

    fn install(&self, progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
        // Taken out so the lock is not held while downloading.
        let update = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or("check for updates first")?;
        async_runtime::block_on(update.download_and_install(progress, || {}))
            .map_err(|err| err.to_string())?;
        self.app.restart()
    }
}

/// Looks for a release newer than the running app and answers with its version. `None` means the
/// app is up to date.
#[tauri::command]
pub async fn update_check(core: crate::Core<'_>) -> Result<Option<String>, UpdateError> {
    let core = std::sync::Arc::clone(&core);
    let found = async_runtime::spawn_blocking(move || core.update_check())
        .await
        .map_err(|err| UpdateError::Updater(err.to_string()))??;
    Ok(found.map(|update| update.version))
}

/// Downloads the release [`update_check`] found, installs it and restarts the app.
#[tauri::command]
pub async fn update_install(core: crate::Core<'_>) -> Result<(), UpdateError> {
    let core = std::sync::Arc::clone(&core);
    async_runtime::spawn_blocking(move || core.update_install(|_, _| {}))
        .await
        .map_err(|err| UpdateError::Updater(err.to_string()))?
}
