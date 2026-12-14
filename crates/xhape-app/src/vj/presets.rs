//! The user's effect presets and show templates: where they are kept (the app data folder) and the
//! methods that list, save, apply, rename and delete them. The rules are in
//! `xhape_project::vj_presets`.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;
use uuid::Uuid;

use crate::App;
use crate::session::ProjectRevision;
use xhape_project::vj::{EffectTarget, VjOp};
use xhape_project::vj_presets::{self, EffectPreset, Library, Template, TemplateInfo};
use xhape_project::{Project, ProjectState, Result};

/// Methods read and rewrite the whole library file, and windows can ask at the same time.
static LIBRARY: Mutex<()> = Mutex::new(());

/// What a preset is made from: one effect, or the whole stack of a clip, a layer, a group or the
/// composition.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PresetSource {
    Effect(String),
    Stack(EffectTarget),
}

/// What a preset is used on: an effect of its kind, or the end of a stack.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PresetTo {
    Effect(String),
    Stack(EffectTarget),
}

impl App {
    fn vj_presets_file(&self) -> PathBuf {
        self.paths().data.join("vj-presets.json")
    }

    fn vj_templates_dir(&self) -> PathBuf {
        self.paths().data.join("vj-templates")
    }

    /// Reads the library, lets `edit` change it and writes it back; answers with the presets.
    fn vj_presets_edit(
        &self,
        edit: impl FnOnce(&mut Library) -> Result<()>,
    ) -> Result<Vec<EffectPreset>> {
        let _guard = LIBRARY.lock().unwrap_or_else(PoisonError::into_inner);
        let file = self.vj_presets_file();
        let mut library = Library::load(&file)?;
        edit(&mut library)?;
        library.save(&file)?;
        Ok(library.presets)
    }

    pub fn vj_presets_list(&self) -> Result<Vec<EffectPreset>> {
        let _guard = LIBRARY.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Library::load(&self.vj_presets_file())?.presets)
    }

    pub fn vj_preset_save(
        &self,
        project: &Project,
        source: &PresetSource,
        name: &str,
    ) -> Result<Vec<EffectPreset>> {
        let id = Uuid::new_v4().to_string();
        let presets = self.vj_presets_edit(|library| {
            let preset = match source {
                PresetSource::Effect(effect) => {
                    EffectPreset::of_effect(&project.vj, effect, id, name)?
                }
                PresetSource::Stack(target) => {
                    EffectPreset::of_stack(&project.vj, target, id, name)?
                }
            };
            library.add(preset)
        })?;
        log::info!("effect preset {name:?} saved");
        Ok(presets)
    }

    pub fn vj_preset_rename(&self, id: &str, name: &str) -> Result<Vec<EffectPreset>> {
        self.vj_presets_edit(|library| library.rename(id, name))
    }

    pub fn vj_preset_delete(&self, id: &str) -> Result<Vec<EffectPreset>> {
        self.vj_presets_edit(|library| library.remove(id))
    }

    /// Uses a preset: it sets the settings of an effect of its kind, or its effects are added to a
    /// stack. The answer is the project with it done, one undo step.
    pub fn vj_preset_apply(
        &self,
        project: Project,
        id: &str,
        to: PresetTo,
    ) -> Result<ProjectState> {
        let preset = {
            let _guard = LIBRARY.lock().unwrap_or_else(PoisonError::into_inner);
            Library::load(&self.vj_presets_file())?.get(id).cloned()
        }?;
        let state = self.run(move |s| {
            s.update(project)?;
            s.edit_vj(match to {
                PresetTo::Effect(effect) => VjOp::ApplyEffectPreset { effect, preset },
                PresetTo::Stack(target) => VjOp::AddEffectPreset { target, preset },
            })
        })?;
        crate::modulation::wake();
        Ok(state)
    }

    pub fn vj_templates_list(&self) -> Vec<TemplateInfo> {
        vj_presets::list_templates(&self.vj_templates_dir())
    }

    /// Saves the structure of the VJ show being edited, without its clips, as a template.
    pub fn vj_template_save(&self, project: &Project, name: &str) -> Result<Vec<TemplateInfo>> {
        let dir = self.vj_templates_dir();
        let template = Template::of(project, name)?;
        vj_presets::save_template(&dir, &template, Uuid::new_v4().to_string())?;
        log::info!("template {name:?} saved");
        Ok(vj_presets::list_templates(&dir))
    }

    pub fn vj_template_rename(&self, id: &str, name: &str) -> Result<Vec<TemplateInfo>> {
        let dir = self.vj_templates_dir();
        vj_presets::rename_template(&dir, id, name)?;
        Ok(vj_presets::list_templates(&dir))
    }

    pub fn vj_template_delete(&self, id: &str) -> Result<Vec<TemplateInfo>> {
        let dir = self.vj_templates_dir();
        vj_presets::delete_template(&dir, id)?;
        Ok(vj_presets::list_templates(&dir))
    }

    /// Starts a new VJ show with the structure of a template, as `project_new` starts a blank one.
    pub fn vj_template_new(&self, id: &str, name: &str) -> Result<ProjectState> {
        self.vj_template_new_at(id, name, None)
    }

    pub fn vj_template_new_at(
        &self,
        id: &str,
        name: &str,
        expected: Option<&ProjectRevision>,
    ) -> Result<ProjectState> {
        self.project_ensure_editable()?;
        let _voice = self.voice_transition()?;
        let template = vj_presets::load_template(&self.vj_templates_dir(), id)?;
        log::info!("new show {name:?} from template {:?}", template.name);
        self.replace_project(expected, move |s| {
            s.ensure_editable()?;
            let project = s.new_project_from_template(&template, name)?;
            Ok(ProjectState {
                project,
                active: s.active(),
            })
        })
    }
}
