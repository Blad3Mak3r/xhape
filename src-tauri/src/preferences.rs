//! The preference commands: the logic is `xhape_app`'s, these only reach it.
use std::sync::{Arc, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, State};
use xhape_project::OutputConfig;

pub(crate) use xhape_app::preferences::{AnalysisSource, Change, Microphone, Preferences};

/// The preferences now, for the code that is not a command.
pub(crate) fn get(app: &AppHandle) -> Result<Preferences, String> {
    crate::core(app).preferences_get()
}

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

#[derive(Serialize)]
pub struct ResolvedOutputs {
    choices: Vec<xhape_project::routing::AudioChoice>,
    live: OutputConfig,
    edit: OutputConfig,
    audition: bool,
}

#[tauri::command]
pub fn preferences_resolve(
    core: State<'_, Arc<xhape_app::App>>,
    project: xhape_project::Project,
    session: State<'_, crate::commands::SharedSession>,
) -> Result<ResolvedOutputs, String> {
    project.validate().map_err(|e| e.to_string())?;
    let timeline = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active_timeline(&project)
        .map_err(|e| e.to_string())?
        .clone();
    let prefs = core.preferences_get()?;
    let audition = prefs.preview.is_some();
    Ok(ResolvedOutputs {
        choices: xhape_project::routing::choices(&project),
        live: prefs.resolve_project(&project, &timeline, false),
        edit: prefs.resolve_project(&project, &timeline, audition),
        audition,
    })
}
