//! Presets and templates of the VJ screen (plan item V5b): the menu of presets under an effect or a stack, the
//! question for a name, the list that renames and deletes, and what each of them asks of the backend
//! (`crate::vj::presets`). The lists live in the app data folder, outside any show. Nothing here knows Slint.

use serde_json::Value;
use xhape_project::Project;
use xhape_project::Result;
use xhape_project::vj::EffectTarget;
use xhape_project::vj_layout::{SavedInfo, State};
use xhape_project::vj_presets::{EffectPreset, TemplateInfo};

use super::inspector::Word;
use crate::App;
use crate::vj::presets::{PresetSource, PresetTo};

/// The most rows a menu of presets lists.
const MENU_ROWS: usize = 120;

// ---- What a preset is for ----

/// What a preset is for: one effect of a kind, or a stack of several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Effect(String),
    Stack(usize),
}

impl Kind {
    /// What the list of presets says of it.
    pub fn word(&self) -> Word {
        match self {
            Self::Effect(kind) => Word::key(format!("vj.effect.{kind}")),
            Self::Stack(n) => Word::with("vj.preset.stackOf", n),
        }
    }
}

/// The kind of `preset`: the effect of its only one, else a stack.
pub fn kind(preset: &EffectPreset) -> Kind {
    match preset.effects.as_slice() {
        [one] => one
            .settings
            .get("effect")
            .and_then(Value::as_str)
            .map_or(Kind::Stack(1), |kind| Kind::Effect(kind.to_owned())),
        many => Kind::Stack(many.len()),
    }
}

/// The presets that fit: those of effects of the kind `only`, or all of them for a stack.
pub fn fitting<'a>(
    presets: &'a [EffectPreset],
    only: Option<&'a str>,
) -> impl Iterator<Item = &'a EffectPreset> {
    presets.iter().filter(move |preset| match only {
        None => true,
        Some(only) => matches!(kind(preset), Kind::Effect(kind) if kind == only),
    })
}

/// A preset as a menu lists it: its name, and what a stack holds.
pub fn listed(name: &str, stack: Option<usize>, with: &dyn Fn(&str, &str) -> String) -> String {
    match stack {
        None => name.to_owned(),
        Some(n) => format!("{name} ({})", with("vj.preset.stackOf", &n.to_string())),
    }
}

// ---- The menu under an effect or a stack ----

/// What a preset is saved from and used on: one effect, or the stack of a clip, a layer, a group or the composition.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Effect(String),
    Stack(EffectTarget),
}

impl Target {
    pub fn source(&self) -> PresetSource {
        match self {
            Self::Effect(id) => PresetSource::Effect(id.clone()),
            Self::Stack(target) => PresetSource::Stack(target.clone()),
        }
    }

    pub fn to(&self) -> PresetTo {
        match self {
            Self::Effect(id) => PresetTo::Effect(id.clone()),
            Self::Stack(target) => PresetTo::Stack(target.clone()),
        }
    }
}

/// The menu of the preset key of an effect or a stack.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub target: Target,
    /// The name offered when it is saved: the effect's, or the stack's title.
    pub suggestion: Word,
    /// The kind of effect the presets must be of; any, for a stack.
    pub only: Option<String>,
    /// There is something to save (a stack with no effects has none).
    pub can_save: bool,
}

/// A row of the menu.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Heading(Word),
    Preset {
        id: String,
        name: String,
        stack: Option<usize>,
    },
    /// No preset fits.
    Empty(Word),
    Rule,
    Save {
        enabled: bool,
    },
    Manage,
}

/// What choosing a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Use(String),
    Save,
    Manage,
}

impl Line {
    pub fn pick(&self) -> Option<Pick> {
        match self {
            Self::Preset { id, .. } => Some(Pick::Use(id.clone())),
            Self::Save { enabled: true } => Some(Pick::Save),
            Self::Manage => Some(Pick::Manage),
            _ => None,
        }
    }
}

impl Menu {
    /// The rows: the presets that fit to use, then saving this one and managing them all.
    pub fn lines(&self, presets: &[EffectPreset]) -> Vec<Line> {
        let mut lines = vec![Line::Heading(Word::key("vj.preset.menu"))];
        let before = lines.len();
        lines.extend(
            fitting(presets, self.only.as_deref())
                .take(MENU_ROWS)
                .map(|preset| Line::Preset {
                    id: preset.id.clone(),
                    name: preset.name.clone(),
                    stack: match kind(preset) {
                        Kind::Effect(_) => None,
                        Kind::Stack(n) => Some(n),
                    },
                }),
        );
        if lines.len() == before {
            lines.push(Line::Empty(Word::key("vj.preset.none")));
        }
        lines.push(Line::Rule);
        lines.push(Line::Save {
            enabled: self.can_save,
        });
        lines.push(Line::Manage);
        lines
    }
}

// ---- The question for a name ----

/// What the answer to the question for a name is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    SavePreset(PresetSource),
    RenamePreset(String),
    SaveTemplate,
    RenameTemplate(String),
    /// The layout of the dock, kept under the name.
    SaveLayout,
    RenameLayout(String),
}

/// A question for a name: the words of its title and key, and what the text starts as.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub subject: Subject,
    pub title: &'static str,
    pub confirm: &'static str,
    pub value: String,
}

/// What a name that was asked for did to the lists.
#[derive(Debug, Default)]
pub struct Outcome {
    pub presets: Option<Vec<EffectPreset>>,
    pub templates: Option<Vec<TemplateInfo>>,
    /// The layouts, after one was saved or renamed.
    pub layout: Option<State>,
    /// The key and the name of what was saved, for the status line.
    pub saved: Option<(&'static str, String)>,
}

impl Ask {
    pub fn save_preset(source: PresetSource, suggestion: String) -> Self {
        Self {
            subject: Subject::SavePreset(source),
            title: "vj.preset.saveTitle",
            confirm: "vj.preset.save",
            value: suggestion,
        }
    }

    pub fn rename_preset(preset: &EffectPreset) -> Self {
        Self {
            subject: Subject::RenamePreset(preset.id.clone()),
            title: "vj.preset.renameTitle",
            confirm: "vj.preset.rename",
            value: preset.name.clone(),
        }
    }

    pub fn save_template(name: String) -> Self {
        Self {
            subject: Subject::SaveTemplate,
            title: "vj.template.saveTitle",
            confirm: "vj.template.save",
            value: name,
        }
    }

    pub fn rename_template(template: &TemplateInfo) -> Self {
        Self {
            subject: Subject::RenameTemplate(template.id.clone()),
            title: "vj.template.renameTitle",
            confirm: "vj.preset.rename",
            value: template.name.clone(),
        }
    }

    pub fn save_layout() -> Self {
        Self {
            subject: Subject::SaveLayout,
            title: "vj.layout.saveTitle",
            confirm: "dialog.save",
            value: String::new(),
        }
    }

    pub fn rename_layout(layout: &SavedInfo) -> Self {
        Self {
            subject: Subject::RenameLayout(layout.id.clone()),
            title: "vj.layout.rename",
            confirm: "vj.preset.rename",
            value: layout.name.clone(),
        }
    }

    /// Whether `name` can answer: it holds something besides spaces.
    pub fn accepts(name: &str) -> bool {
        !name.trim().is_empty()
    }

    /// Does what the answer `name` is for, and tells what the lists are now.
    pub fn run(&self, app: &App, project: &Project, name: &str) -> Result<Outcome> {
        Ok(match &self.subject {
            Subject::SavePreset(source) => Outcome {
                presets: Some(app.vj_preset_save(project, source, name)?),
                saved: Some(("vj.preset.saved", name.to_owned())),
                ..Outcome::default()
            },
            Subject::RenamePreset(id) => Outcome {
                presets: Some(app.vj_preset_rename(id, name)?),
                ..Outcome::default()
            },
            Subject::SaveTemplate => Outcome {
                templates: Some(app.vj_template_save(project, name)?),
                saved: Some(("vj.template.saved", name.to_owned())),
                ..Outcome::default()
            },
            Subject::RenameTemplate(id) => Outcome {
                templates: Some(app.vj_template_rename(id, name)?),
                ..Outcome::default()
            },
            Subject::SaveLayout => Outcome {
                layout: Some(app.vj_layout_save(name.trim())?),
                saved: Some(("vj.layout.saved", name.trim().to_owned())),
                ..Outcome::default()
            },
            Subject::RenameLayout(id) => Outcome {
                layout: Some(app.vj_layout_rename(id, name)?),
                ..Outcome::default()
            },
        })
    }
}

// ---- The lists to rename and delete from ----

/// A list the user manages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    Presets,
    Templates,
}

impl List {
    pub fn title(self) -> &'static str {
        match self {
            Self::Presets => "vj.preset.manage",
            Self::Templates => "vj.template.manage",
        }
    }

    pub fn where_kept(self) -> &'static str {
        match self {
            Self::Presets => "vj.preset.where",
            Self::Templates => "vj.template.where",
        }
    }

    pub fn none(self) -> &'static str {
        match self {
            Self::Presets => "vj.preset.none",
            Self::Templates => "vj.template.none",
        }
    }

    pub fn delete(self) -> &'static str {
        match self {
            Self::Presets => "vj.preset.delete",
            Self::Templates => "vj.template.delete",
        }
    }
}

/// What a row of the list says under its name.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Word(Word),
    /// A template: how many layers and columns it keeps.
    Summary {
        layers: usize,
        columns: usize,
    },
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub note: Note,
}

/// The rows of `list`.
pub fn items(list: List, presets: &[EffectPreset], templates: &[TemplateInfo]) -> Vec<Item> {
    match list {
        List::Presets => presets
            .iter()
            .map(|preset| Item {
                id: preset.id.clone(),
                name: preset.name.clone(),
                note: Note::Word(kind(preset).word()),
            })
            .collect(),
        List::Templates => templates
            .iter()
            .map(|template| Item {
                id: template.id.clone(),
                name: template.name.clone(),
                note: Note::Summary {
                    layers: template.layers,
                    columns: template.columns,
                },
            })
            .collect(),
    }
}

/// An entry the user is asked to confirm the deletion of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub list: List,
    pub id: String,
    pub name: String,
}

impl Removal {
    pub fn run(&self, app: &App) -> Result<Outcome> {
        Ok(match self.list {
            List::Presets => Outcome {
                presets: Some(app.vj_preset_delete(&self.id)?),
                ..Outcome::default()
            },
            List::Templates => Outcome {
                templates: Some(app.vj_template_delete(&self.id)?),
                ..Outcome::default()
            },
        })
    }
}

// ---- What the screen keeps ----

/// The presets and what is open of them: the menu, the question and the list.
#[derive(Debug, Default)]
pub struct Presets {
    pub list: Vec<EffectPreset>,
    pub menu: Option<(Menu, Vec<Line>)>,
    pub ask: Option<Ask>,
    pub manage: Option<List>,
    pub removing: Option<Removal>,
}

impl Presets {
    /// Opens the menu `menu` and gives its rows.
    pub fn open(&mut self, menu: Menu) -> &[Line] {
        let lines = menu.lines(&self.list);
        &self.menu.insert((menu, lines)).1
    }

    /// What choosing the row `at` of the menu that is open does, and the menu it is of.
    pub fn pick(&self, at: usize) -> Option<(Pick, &Menu)> {
        let (menu, lines) = self.menu.as_ref()?;
        Some((lines.get(at)?.pick()?, menu))
    }

    /// Takes in what a name did to the lists.
    pub fn take(&mut self, outcome: &Outcome) {
        if let Some(presets) = &outcome.presets {
            self.list.clone_from(presets);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use xhape_core::FrameRate;
    use xhape_project::ProjectMode;
    use xhape_project::VjOp;
    use xhape_project::vj_presets::PresetEffect;

    fn preset(id: &str, name: &str, kinds: &[&str]) -> EffectPreset {
        EffectPreset {
            id: id.into(),
            name: name.into(),
            effects: kinds
                .iter()
                .map(|kind| PresetEffect {
                    settings: json!({ "effect": kind }).as_object().cloned().unwrap(),
                    modulation: Default::default(),
                    bypass: false,
                })
                .collect(),
        }
    }

    fn library() -> Vec<EffectPreset> {
        vec![
            preset("1", "Warm", &["tint"]),
            preset("2", "Wide blur", &["blur"]),
            preset("3", "Look", &["tint", "blur"]),
            preset("4", "Cold", &["tint"]),
        ]
    }

    fn menu(only: Option<&str>, can_save: bool) -> Menu {
        Menu {
            target: Target::Effect("fx".into()),
            suggestion: Word::raw("Tint"),
            only: only.map(str::to_owned),
            can_save,
        }
    }

    #[test]
    fn a_preset_of_one_effect_should_be_of_its_kind_and_the_rest_stacks() {
        let all = library();
        assert_eq!(kind(&all[0]), Kind::Effect("tint".into()));
        assert_eq!(kind(&all[2]), Kind::Stack(2));
        assert_eq!(Kind::Stack(2).word(), Word::with("vj.preset.stackOf", 2));
        assert_eq!(
            Kind::Effect("tint".into()).word(),
            Word::key("vj.effect.tint")
        );
    }

    #[test]
    fn an_effect_should_be_offered_only_the_presets_of_its_kind() {
        let all = library();
        let names: Vec<_> = fitting(&all, Some("tint"))
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["Warm", "Cold"]);
        assert_eq!(fitting(&all, None).count(), 4);
    }

    #[test]
    fn a_stack_should_be_offered_every_preset() {
        let lines = menu(None, true).lines(&library());
        let presets: Vec<_> = lines
            .iter()
            .filter(|line| matches!(line, Line::Preset { .. }))
            .collect();
        assert_eq!(presets.len(), 4);
        assert!(matches!(presets[2], Line::Preset { stack: Some(2), .. }));
    }

    #[test]
    fn a_menu_with_nothing_that_fits_should_say_so_and_still_save_and_manage() {
        let lines = menu(Some("mirror"), true).lines(&library());
        assert_eq!(
            lines,
            [
                Line::Heading(Word::key("vj.preset.menu")),
                Line::Empty(Word::key("vj.preset.none")),
                Line::Rule,
                Line::Save { enabled: true },
                Line::Manage,
            ]
        );
    }

    #[test]
    fn rows_should_say_what_choosing_them_does() {
        let lines = menu(Some("blur"), false).lines(&library());
        let picks: Vec<_> = lines.iter().filter_map(Line::pick).collect();
        // The preset, and the list; saving is off, so it picks nothing.
        assert_eq!(picks, [Pick::Use("2".into()), Pick::Manage]);
    }

    #[test]
    fn an_open_menu_should_answer_what_a_row_does() {
        let mut presets = Presets {
            list: library(),
            ..Presets::default()
        };
        assert_eq!(presets.open(menu(Some("tint"), true)).len(), 6);
        let (pick, of) = presets.pick(1).unwrap();
        assert_eq!(pick, Pick::Use("1".into()));
        assert_eq!(of.target, Target::Effect("fx".into()));
        assert!(presets.pick(0).is_none(), "the heading does nothing");
        assert!(presets.pick(99).is_none());
    }

    #[test]
    fn a_stack_preset_should_be_listed_with_what_it_holds() {
        let with = |key: &str, value: &str| format!("{key}={value}");
        assert_eq!(listed("Look", None, &with), "Look");
        assert_eq!(listed("Look", Some(2), &with), "Look (vj.preset.stackOf=2)");
    }

    #[test]
    fn a_name_of_spaces_should_not_answer() {
        assert!(!Ask::accepts("   "));
        assert!(!Ask::accepts(""));
        assert!(Ask::accepts(" a "));
    }

    #[test]
    fn a_question_should_start_from_the_name_it_renames() {
        let all = library();
        let ask = Ask::rename_preset(&all[1]);
        assert_eq!(ask.value, "Wide blur");
        assert_eq!(ask.subject, Subject::RenamePreset("2".into()));
        let ask = Ask::save_preset(PresetSource::Effect("fx".into()), "Tint".into());
        assert_eq!(
            (ask.title, ask.value.as_str()),
            ("vj.preset.saveTitle", "Tint")
        );
    }

    #[test]
    fn the_rows_of_the_lists_should_say_what_each_is() {
        let templates = vec![TemplateInfo {
            id: "t".into(),
            name: "Club".into(),
            layers: 4,
            decks: 1,
            columns: 8,
        }];
        let rows = items(List::Presets, &library(), &templates);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].note, Note::Word(Word::key("vj.effect.tint")));
        let rows = items(List::Templates, &library(), &templates);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].note,
            Note::Summary {
                layers: 4,
                columns: 8
            }
        );
    }

    #[test]
    fn a_preset_should_be_saved_applied_renamed_and_deleted_through_the_backend() {
        let scratch = tempfile::tempdir().unwrap();
        let app = App::new(crate::Paths {
            data: scratch.path().join("data"),
            logs: scratch.path().join("logs"),
            cache: scratch.path().join("cache"),
        });
        let state = app
            .project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap();
        let layer = state.project.vj.layers[0].id.clone();
        let target = EffectTarget::Layer(layer.clone());
        let added = app
            .vj_edit(
                Some(state.project),
                VjOp::AddEffect {
                    target: target.clone(),
                    kind: "tint".into(),
                },
            )
            .unwrap();
        let effect = added.project.vj.layers[0].effects[0].id.clone();
        // Saving: a blank name is the backend's to refuse, a good one lists it.
        let ask = Ask::save_preset(PresetSource::Effect(effect.clone()), "Tint".into());
        let outcome = ask.run(&app, &added.project, "Warm").unwrap();
        assert_eq!(outcome.saved, Some(("vj.preset.saved", "Warm".to_owned())));
        let mut presets = Presets::default();
        presets.take(&outcome);
        assert_eq!(presets.list.len(), 1);
        assert_eq!(kind(&presets.list[0]), Kind::Effect("tint".into()));
        // Using it on the stack adds an effect with its settings.
        let id = presets.list[0].id.clone();
        let used = app
            .vj_preset_apply(added.project.clone(), &id, Target::Stack(target).to())
            .unwrap();
        assert_eq!(used.project.vj.layers[0].effects.len(), 2);
        // Renaming and deleting change the list.
        let renamed = Ask::rename_preset(&presets.list[0])
            .run(&app, &added.project, "Hot")
            .unwrap();
        presets.take(&renamed);
        assert_eq!(presets.list[0].name, "Hot");
        let removal = Removal {
            list: List::Presets,
            id,
            name: "Hot".into(),
        };
        presets.take(&removal.run(&app).unwrap());
        assert!(presets.list.is_empty());
    }

    #[test]
    fn a_template_should_be_saved_renamed_and_deleted_through_the_backend() {
        let scratch = tempfile::tempdir().unwrap();
        let app = App::new(crate::Paths {
            data: scratch.path().join("data"),
            logs: scratch.path().join("logs"),
            cache: scratch.path().join("cache"),
        });
        let state = app
            .project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap();
        let saved = Ask::save_template("Show".into())
            .run(&app, &state.project, "Club")
            .unwrap();
        assert_eq!(saved.saved, Some(("vj.template.saved", "Club".to_owned())));
        let templates = saved.templates.unwrap();
        assert_eq!(templates.len(), 1);
        let renamed = Ask::rename_template(&templates[0])
            .run(&app, &state.project, "Festival")
            .unwrap();
        assert_eq!(renamed.templates.as_ref().unwrap()[0].name, "Festival");
        let removal = Removal {
            list: List::Templates,
            id: templates[0].id.clone(),
            name: "Festival".into(),
        };
        assert!(removal.run(&app).unwrap().templates.unwrap().is_empty());
    }
}
