//! Tauri commands of the diagnostics the user can reach from the Help menu. The log file, the
//! report and the zip are `xhape_app::diagnostics`; opening a folder is the platform's.

use std::path::PathBuf;

use xhape_app::diagnostics::DiagnosticsError;

/// Opens the folder the log files are in with the system's file manager.
#[tauri::command]
pub async fn diagnostics_open_log_dir(core: crate::Core<'_>) -> Result<(), DiagnosticsError> {
    let dir = core.diagnostics_log_dir()?;
    tauri_plugin_opener::open_path(dir, None::<&str>)
        .map_err(|err| DiagnosticsError::Other(err.to_string()))
}

/// Writes a zip with the log files and a report of the system, the devices and the running output
/// to `path`, for the user to send along with a bug report.
#[tauri::command]
pub async fn diagnostics_export(
    core: crate::Core<'_>,
    path: PathBuf,
) -> Result<(), DiagnosticsError> {
    let core = std::sync::Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.diagnostics_export(&path))
        .await
        .map_err(|err| DiagnosticsError::Other(err.to_string()))?
}
