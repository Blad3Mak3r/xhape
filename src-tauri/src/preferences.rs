//! The preference commands: the logic is `xhape_app`'s, these only reach it.
use std::sync::Arc;

use tauri::State;

pub(crate) use xhape_app::preferences::{Change, Preferences, ResolvedOutputs};

#[tauri::command]
pub fn preferences_get(core: State<'_, Arc<xhape_app::App>>) -> Result<Preferences, String> {
    core.preferences_get()
}

#[tauri::command]
pub fn preferences_change(
    core: State<'_, Arc<xhape_app::App>>,
    change: Change,
) -> Result<Preferences, String> {
    core.preferences_change(change)
}

#[tauri::command]
pub fn preferences_resolve(
    core: State<'_, Arc<xhape_app::App>>,
    project: xhape_project::Project,
) -> Result<ResolvedOutputs, String> {
    core.preferences_resolve(project)
}
