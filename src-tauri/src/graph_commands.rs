//! Tauri commands of the Graph Editor. The work is `xhape_app::graph`, on the blocking pool; the
//! pictures of the preview and the thumbnails go to the webview as raw bytes.

use std::collections::BTreeMap;
use std::path::PathBuf;

use tauri::ipc::Response;
use xhape_app::graph::{Catalog, MacroSaved, MediaAsset};
use xhape_project::Result;
use xhape_project::graph::{
    CanvasEdit, CanvasEditResult, Macro, NodeKind, Patch, PatchKind, ScopeView,
};

use crate::Core;
use crate::commands::on_core;

#[tauri::command]
pub fn graph_catalog() -> Catalog {
    xhape_app::graph::graph_catalog()
}

#[tauri::command]
pub fn graph_copy_preset(id: String) -> Result<Patch> {
    xhape_app::graph::graph_copy_preset(&id)
}

#[tauri::command]
pub fn graph_template(kind: PatchKind) -> Patch {
    xhape_app::graph::graph_template(kind)
}

#[tauri::command]
pub async fn graph_project(core: Core<'_>) -> Result<Option<String>> {
    on_core(&core, |app| app.graph_project()).await
}

#[tauri::command]
pub async fn graph_patches(core: Core<'_>) -> Result<Vec<Patch>> {
    on_core(&core, |app| app.graph_patches()).await
}

/// The project's videos and images, for the picker of a media node.
#[tauri::command]
pub async fn graph_media_assets(core: Core<'_>) -> Result<Vec<MediaAsset>> {
    on_core(&core, |app| app.graph_media_assets()).await
}

#[tauri::command]
pub async fn graph_active(core: Core<'_>) -> Result<BTreeMap<PatchKind, String>> {
    on_core(&core, |app| app.graph_active()).await
}

#[tauri::command]
pub fn graph_validate(patch: Patch) -> Result<()> {
    xhape_app::graph::graph_validate(&patch)
}

#[tauri::command]
pub async fn graph_canvas_edit(
    core: Core<'_>,
    patch: Patch,
    selected: Vec<String>,
    edit: CanvasEdit,
    scope: Option<String>,
) -> Result<CanvasEditResult> {
    on_core(&core, move |app| {
        app.graph_canvas_edit(patch, selected, edit, scope)
    })
    .await
}

/// What the canvas draws of the draft: its top level, or the inside of the subgraph `scope`.
#[tauri::command]
pub async fn graph_view(core: Core<'_>, patch: Patch, scope: Option<String>) -> Result<ScopeView> {
    on_core(&core, move |app| app.graph_view(patch, scope)).await
}

#[tauri::command]
pub async fn graph_macros(core: Core<'_>) -> Result<Vec<Macro>> {
    on_core(&core, |app| app.graph_macros()).await
}

/// Makes the subgraph `group` of the draft a macro, or updates the one it is linked to.
#[tauri::command]
pub async fn graph_macro_save(
    core: Core<'_>,
    patch: Patch,
    group: String,
    name: String,
    project_id: Option<String>,
) -> Result<MacroSaved> {
    on_core(&core, move |app| {
        app.graph_macro_save(patch, &group, name, project_id)
    })
    .await
}

#[tauri::command]
pub async fn graph_macro_rename(
    core: Core<'_>,
    id: String,
    name: String,
    project_id: Option<String>,
) -> Result<Vec<Macro>> {
    on_core(&core, move |app| {
        app.graph_macro_rename(&id, name, project_id)
    })
    .await
}

/// Removes a macro; the copies of it stay as plain subgraphs.
#[tauri::command]
pub async fn graph_macro_remove(
    core: Core<'_>,
    id: String,
    project_id: Option<String>,
) -> Result<Vec<Macro>> {
    on_core(&core, move |app| app.graph_macro_remove(&id, project_id)).await
}

/// The kinds of node that can be added with the output of `from` wired into them, for the search
/// a wire dropped on empty canvas opens.
#[tauri::command]
pub fn graph_connectable(patch: Patch, from: String) -> Result<Vec<NodeKind>> {
    xhape_app::graph::graph_connectable(&patch, &from)
}

#[tauri::command]
pub async fn graph_import(core: Core<'_>, path: PathBuf) -> Result<Patch> {
    on_core(&core, move |app| app.graph_import(&path)).await
}

#[tauri::command]
pub async fn graph_export(core: Core<'_>, path: PathBuf, patch: Patch) -> Result<()> {
    on_core(&core, move |app| app.graph_export(path, &patch)).await
}

#[tauri::command]
pub async fn graph_save(
    core: Core<'_>,
    patch: Patch,
    expected: Option<Patch>,
    project_id: Option<String>,
) -> Result<Patch> {
    on_core(&core, move |app| {
        app.graph_save(patch, expected, project_id)
    })
    .await
}

#[tauri::command]
pub async fn graph_remove(
    core: Core<'_>,
    id: String,
    expected: Patch,
    project_id: Option<String>,
) -> Result<()> {
    on_core(&core, move |app| {
        app.graph_remove(&id, &expected, project_id)
    })
    .await
}

#[tauri::command]
pub async fn graph_activate(core: Core<'_>, id: String, project_id: Option<String>) -> Result<()> {
    on_core(&core, move |app| app.graph_activate(&id, project_id)).await
}

#[tauri::command]
pub async fn graph_deactivate(
    core: Core<'_>,
    kind: PatchKind,
    project_id: Option<String>,
) -> Result<()> {
    on_core(&core, move |app| app.graph_deactivate(kind, project_id)).await
}

#[tauri::command]
pub async fn graph_preview(core: Core<'_>, patch: Patch, show_input: bool) -> Result<Response> {
    on_core(&core, move |app| app.graph_preview(patch, show_input))
        .await
        .map(Response::new)
}

/// A small picture of one node of the draft, as the preview would show it with that node as the
/// output: the thumbnails on the canvas. The picture is as `graph_preview` gives it.
#[tauri::command]
pub async fn graph_thumbnail(
    core: Core<'_>,
    patch: Patch,
    node: String,
    show_input: bool,
) -> Result<Response> {
    on_core(&core, move |app| {
        app.graph_thumbnail(patch, node, show_input)
    })
    .await
    .map(Response::new)
}
