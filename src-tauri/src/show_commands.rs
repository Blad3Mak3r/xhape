//! Tauri commands of the show: the setlists and their operation. The logic is `xhape_app::show`;
//! UI, MIDI and OSC share it.
use crate::watch::sink;
use std::sync::Arc;
use tauri::ipc::Channel;
use xhape_app::show::{Action, ShowState};
use xhape_engine::output::OutputError;
use xhape_project::{Project, ProjectState, ShowEdit};

#[tauri::command]
pub fn show_state(core: crate::Core<'_>) -> Option<ShowState> {
    core.show_state()
}

/// Sends the state of the show (`None` while none is prepared) down `on_state` whenever it changes,
/// until [`crate::watch::watch_stop`].
#[tauri::command]
pub fn show_watch(core: crate::Core<'_>, on_state: Channel<Option<ShowState>>) {
    let (id, send) = sink(on_state);
    core.show_watch(id, send);
}

#[tauri::command]
pub fn show_overview(
    project: Project,
) -> Result<Vec<xhape_project::show::SetlistOverview>, String> {
    xhape_app::show::overview(&project)
}

#[tauri::command]
pub fn show_action(core: crate::Core<'_>, action: Action) -> Result<(), OutputError> {
    core.show_action(action)
}

#[tauri::command]
pub async fn show_edit(
    core: crate::Core<'_>,
    project: Project,
    op: ShowEdit,
) -> Result<ProjectState, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.show_edit(project, op))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn show_control_add(
    core: crate::Core<'_>,
    project: Project,
    timeline_id: String,
    frame: u64,
    kind: xhape_project::show::ShowControlKind,
    name: String,
) -> Result<xhape_project::CueEdited, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || {
        core.show_control_add(project, &timeline_id, frame, kind, name)
    })
    .await
    .map_err(|e| e.to_string())?
}
