//! Tauri commands of the user's effect presets and show templates. The logic is
//! `xhape_app::vj::presets`.

use crate::commands::on_core;
use xhape_app::vj::presets::{PresetSource, PresetTo};
use xhape_project::vj_presets::{EffectPreset, TemplateInfo};
use xhape_project::{Project, ProjectState, Result};

#[tauri::command]
pub async fn vj_presets_list(core: crate::Core<'_>) -> Result<Vec<EffectPreset>> {
    on_core(&core, |app| app.vj_presets_list()).await
}

#[tauri::command]
pub async fn vj_preset_save(
    core: crate::Core<'_>,
    project: Project,
    source: PresetSource,
    name: String,
) -> Result<Vec<EffectPreset>> {
    on_core(&core, move |app| {
        app.vj_preset_save(&project, &source, &name)
    })
    .await
}

#[tauri::command]
pub async fn vj_preset_rename(
    core: crate::Core<'_>,
    id: String,
    name: String,
) -> Result<Vec<EffectPreset>> {
    on_core(&core, move |app| app.vj_preset_rename(&id, &name)).await
}

#[tauri::command]
pub async fn vj_preset_delete(core: crate::Core<'_>, id: String) -> Result<Vec<EffectPreset>> {
    on_core(&core, move |app| app.vj_preset_delete(&id)).await
}

/// Uses a preset: it sets the settings of an effect of its kind, or its effects are added to a
/// stack. The answer is the project with it done, one undo step.
#[tauri::command]
pub async fn vj_preset_apply(
    core: crate::Core<'_>,
    project: Project,
    id: String,
    to: PresetTo,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.vj_preset_apply(project, &id, to)).await
}

#[tauri::command]
pub async fn vj_templates_list(core: crate::Core<'_>) -> Result<Vec<TemplateInfo>> {
    on_core(&core, |app| Ok(app.vj_templates_list())).await
}

/// Saves the structure of the VJ show being edited, without its clips, as a template.
#[tauri::command]
pub async fn vj_template_save(
    core: crate::Core<'_>,
    project: Project,
    name: String,
) -> Result<Vec<TemplateInfo>> {
    on_core(&core, move |app| app.vj_template_save(&project, &name)).await
}

#[tauri::command]
pub async fn vj_template_rename(
    core: crate::Core<'_>,
    id: String,
    name: String,
) -> Result<Vec<TemplateInfo>> {
    on_core(&core, move |app| app.vj_template_rename(&id, &name)).await
}

#[tauri::command]
pub async fn vj_template_delete(core: crate::Core<'_>, id: String) -> Result<Vec<TemplateInfo>> {
    on_core(&core, move |app| app.vj_template_delete(&id)).await
}

/// Starts a new VJ show with the structure of a template, as `project_new` starts a blank one.
#[tauri::command]
pub async fn vj_template_new(
    core: crate::Core<'_>,
    id: String,
    name: String,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.vj_template_new(&id, &name)).await
}
