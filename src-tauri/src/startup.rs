//! The launcher's startup checks: the work is `xhape_app`'s, which announces each step as an event.
use std::sync::Arc;

use xhape_app::startup::Step;

#[tauri::command]
pub async fn startup_run(core: tauri::State<'_, Arc<xhape_app::App>>) -> Result<Vec<Step>, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.startup_run())
        .await
        .map_err(|err| std::io::Error::other(err).to_string())
}
