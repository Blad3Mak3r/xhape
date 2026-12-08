//! Tauri commands of the voice: credentials, generated and recorded speech, the operator's orders
//! and the auditions. The logic is `xhape_app::voice`; these only reach it, the slow ones on the
//! blocking pool.

use std::sync::Arc;

use tauri::ipc::Channel;
use xhape_app::App;
use xhape_app::voice::activity::Activity;
use xhape_app::voice::jobs::RecoverableJob;
use xhape_app::voice::provider::KeyStatus;
use xhape_app::voice::{Error, Result};
use xhape_project::{OperatorOp, Project, ProjectState, VoiceView};

use crate::Core;
use crate::watch::sink;

/// Runs a method of the application on the blocking pool.
async fn worker<T, F>(core: &Core<'_>, op: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T> + Send + 'static,
{
    let core = Arc::clone(core);
    tauri::async_runtime::spawn_blocking(move || op(&core))
        .await
        .map_err(|_| Error::Storage)?
}

#[tauri::command]
pub async fn voice_key_status(core: Core<'_>) -> Result<KeyStatus> {
    worker(&core, |app| Ok(app.voice_key_status())).await
}

#[tauri::command]
pub async fn voice_key_set(core: Core<'_>, api_key: String, session_only: bool) -> Result<()> {
    worker(&core, move |app| app.voice_key_set(api_key, session_only)).await
}

#[tauri::command]
pub async fn voice_key_delete(core: Core<'_>) -> Result<()> {
    worker(&core, |app| app.voice_key_delete()).await
}

#[tauri::command]
pub async fn voice_list(core: Core<'_>) -> Result<Vec<xhape_app::voice::Voice>> {
    worker(&core, |app| app.voice_list()).await
}

#[tauri::command]
pub fn operator_views(core: Core<'_>, project: Project) -> Result<Vec<VoiceView>> {
    core.operator_views(project)
}

#[tauri::command]
pub fn operator_edit(core: Core<'_>, project: Project, op: OperatorOp) -> Result<ProjectState> {
    core.operator_edit(project, op)
}

#[tauri::command]
pub async fn operator_preflight(
    core: Core<'_>,
    project: Project,
) -> Result<xhape_engine::preflight::Report> {
    worker(&core, move |app| app.operator_preflight(project)).await
}

#[tauri::command]
pub async fn voice_generate(core: Core<'_>, project: Project, id: String) -> Result<String> {
    worker(&core, move |app| app.voice_generate(project, id)).await
}

#[tauri::command]
pub async fn voice_commit(
    core: Core<'_>,
    project: Project,
    job_id: String,
    recover: bool,
) -> Result<ProjectState> {
    worker(&core, move |app| app.voice_commit(project, job_id, recover)).await
}

#[tauri::command]
pub async fn voice_jobs(core: Core<'_>, project: Project) -> Result<Vec<RecoverableJob>> {
    worker(&core, move |app| app.voice_jobs(project)).await
}

#[tauri::command]
pub async fn voice_import(
    core: Core<'_>,
    project: Project,
    id: String,
    path: std::path::PathBuf,
) -> Result<String> {
    worker(&core, move |app| app.voice_import(project, id, path)).await
}

#[tauri::command]
pub async fn voice_inputs(
    core: Core<'_>,
    driver: Option<String>,
) -> Result<Vec<xhape_engine::recording::Input>> {
    worker(&core, move |app| app.voice_inputs(driver)).await
}

#[tauri::command]
pub async fn voice_record_start(core: Core<'_>, project: Project, id: String) -> Result<()> {
    worker(&core, move |app| app.voice_record_start(project, id)).await
}

/// Sends how the recording goes (`None` while none runs) down `on_status` whenever it changes, until
/// [`crate::watch::watch_stop`].
#[tauri::command]
pub fn voice_record_watch(
    core: Core<'_>,
    on_status: Channel<Option<xhape_engine::recording::Status>>,
) {
    let (id, send) = sink(on_status);
    core.voice_record_watch(id, send);
}

#[tauri::command]
pub async fn voice_record_stop(core: Core<'_>) -> Result<String> {
    worker(&core, |app| app.voice_record_stop()).await
}

#[tauri::command]
pub async fn voice_record_cancel(core: Core<'_>) -> Result<()> {
    worker(&core, |app| app.voice_record_cancel()).await
}

#[tauri::command]
pub async fn voice_job_discard(core: Core<'_>, job_id: String) -> Result<()> {
    worker(&core, move |app| app.voice_job_discard(job_id)).await
}

#[tauri::command]
pub fn voice_activity(core: Core<'_>) -> Activity {
    core.voice_activity()
}

#[tauri::command]
pub async fn voice_cache(core: Core<'_>, clear: bool) -> Result<String> {
    worker(&core, move |app| Ok(app.voice_cache(clear))).await
}

#[tauri::command]
pub fn operator_freeze(core: Core<'_>, project: Project) -> Result<ProjectState> {
    core.operator_freeze(project)
}

#[tauri::command]
pub async fn voice_test_output(core: Core<'_>, output_id: Option<String>) -> Result<()> {
    worker(&core, move |app| app.voice_test_output(output_id)).await
}

#[tauri::command]
pub async fn voice_job_preview(core: Core<'_>, job_id: String) -> Result<()> {
    worker(&core, move |app| app.voice_job_preview(job_id)).await
}

#[tauri::command]
pub fn voice_pending(core: Core<'_>) -> bool {
    core.voice_pending()
}

#[tauri::command]
pub async fn voice_retry_save(core: Core<'_>) -> Result<String> {
    worker(&core, |app| app.voice_retry_save()).await
}

#[tauri::command]
pub async fn voice_preview(core: Core<'_>, project: Project, id: String) -> Result<()> {
    worker(&core, move |app| app.voice_preview(project, id)).await
}

#[tauri::command]
pub async fn voice_preview_stop(core: Core<'_>) -> Result<()> {
    worker(&core, |app| {
        app.voice_preview_stop();
        Ok(())
    })
    .await
}
