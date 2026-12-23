//! The presets and templates of the VJ window: the menu under the preset key of an effect or a stack, the question
//! for a name, the list to rename and delete from, and what each does to the show or to the lists the backend keeps
//! (`xhape_app::vj_view::presets`). What is open is `Presets`; this writes it into `PresetsData` when it changes and
//! hears what the user answered.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use xhape_app::vj::presets::PresetTo;
use xhape_app::vj_view::inspector::Tab as Inspected;
use xhape_app::vj_view::library;
use xhape_app::vj_view::presets::{self, Ask, Line, List, Menu, Note, Outcome, Pick, Removal};
use xhape_project::vj::EffectTarget;

use super::{Context, Then, VjEditor};
use crate::{PresetRow, PresetsData, Words, editor};

impl VjEditor {
    fn on_presets<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&PresetsData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<PresetsData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    /// Hooks the callbacks of the dialogs of presets to the methods below.
    pub(super) fn wire_presets(self: &Rc<Self>) {
        self.on_presets(
            |d, f| d.on_ask_answered(move |text| f(text.to_string())),
            |e, text| e.answer_name(&text),
        );
        self.on_presets(
            |d, f| d.on_ask_cancelled(move || f(())),
            |e, ()| {
                e.presets.borrow_mut().ask = None;
                e.sync_presets();
            },
        );
        self.on_presets(
            |d, f| d.on_list_closed(move || f(())),
            |e, ()| {
                e.presets.borrow_mut().manage = None;
                e.sync_presets();
            },
        );
        self.on_presets(
            |d, f| d.on_row_renamed(f),
            |e, at| {
                let ask = e.row(at).and_then(|(list, item)| {
                    let presets = e.presets.borrow();
                    match list {
                        List::Presets => presets
                            .list
                            .iter()
                            .find(|preset| preset.id == item.id)
                            .map(Ask::rename_preset),
                        List::Templates => e
                            .state
                            .borrow()
                            .templates
                            .iter()
                            .find(|template| template.id == item.id)
                            .map(Ask::rename_template),
                    }
                });
                if let Some(ask) = ask {
                    e.presets.borrow_mut().ask = Some(ask);
                    e.sync_presets();
                }
            },
        );
        self.on_presets(
            |d, f| d.on_row_removed(f),
            |e, at| {
                if let Some((list, item)) = e.row(at) {
                    e.presets.borrow_mut().removing = Some(Removal {
                        list,
                        id: item.id,
                        name: item.name,
                    });
                    e.sync_presets();
                }
            },
        );
        self.on_presets(
            |d, f| d.on_row_started(f),
            |e, at| {
                // A new show starts from the template of this place in the list, once the one open is settled.
                if let Ok(at) = usize::try_from(at) {
                    e.presets.borrow_mut().manage = None;
                    e.sync_presets();
                    e.guard(Then::Template(at));
                }
            },
        );
        self.on_presets(
            |d, f| d.on_template_wanted(move || f(())),
            |e, ()| e.save_template(),
        );
        self.on_presets(
            |d, f| d.on_removal_confirmed(move || f(())),
            |e, ()| {
                let removal = e.presets.borrow_mut().removing.take();
                if let Some(removal) = removal {
                    match removal.run(&e.app) {
                        Ok(outcome) => e.take(&outcome),
                        Err(err) => e.refused(&err.to_string()),
                    }
                }
                e.sync_presets();
            },
        );
        self.on_presets(
            |d, f| d.on_removal_cancelled(move || f(())),
            |e, ()| {
                e.presets.borrow_mut().removing = None;
                e.sync_presets();
            },
        );
    }

    /// The row `at` of the list that is open, and which list it is.
    fn row(&self, at: i32) -> Option<(List, presets::Item)> {
        let list = self.presets.borrow().manage?;
        let state = self.state.borrow();
        let presets = self.presets.borrow();
        let at = usize::try_from(at).ok()?;
        presets::items(list, &presets.list, &state.templates)
            .into_iter()
            .nth(at)
            .map(|item| (list, item))
    }

    fn refused(&self, why: &str) {
        log::warn!("the preset was refused: {why}");
        self.data().set_message(self.told(why).into());
    }

    /// Takes in what a name or a delete did to the lists, and says what was saved.
    fn take(self: &Rc<Self>, outcome: &Outcome) {
        self.presets.borrow_mut().take(outcome);
        if let Some(templates) = &outcome.templates {
            let mut state = self.state.borrow_mut();
            state.templates.clone_from(templates);
            // The File menu lists the templates, so its rows are made again.
            state.menu_state = None;
        }
        if let Some(layout) = &outcome.layout {
            // A saved layout joins the Layouts menu: the dock keeps what the backend answered and the menus are remade.
            self.dock_take(layout.clone());
        }
        self.library.borrow_mut().changed();
        if let Some((key, name)) = &outcome.saved {
            self.data().set_message(self.say1(key, name).into());
        }
        self.refresh();
    }

    /// The question for a name was answered with `text`.
    fn answer_name(self: &Rc<Self>, text: &str) {
        if !Ask::accepts(text) {
            return;
        }
        let Some(ask) = self.presets.borrow_mut().ask.take() else {
            return;
        };
        let project = self.state.borrow().document.project().clone();
        match ask.run(&self.app, &project, text) {
            Ok(outcome) => self.take(&outcome),
            Err(err) => self.refused(&err.to_string()),
        }
        self.sync_presets();
    }

    /// "Save as template…": the name of the show is offered.
    pub(super) fn save_template(self: &Rc<Self>) {
        let name = self.state.borrow().document.project().name.clone();
        self.presets.borrow_mut().ask = Some(Ask::save_template(name));
        self.sync_presets();
    }

    /// The list of templates, to start a show from, rename and delete.
    pub(super) fn manage_templates(self: &Rc<Self>) {
        self.presets.borrow_mut().manage = Some(List::Templates);
        self.sync_presets();
    }

    /// The list of presets, to rename and delete.
    pub(super) fn manage_presets(self: &Rc<Self>) {
        self.presets.borrow_mut().manage = Some(List::Presets);
        self.sync_presets();
    }

    /// Opens the menu of presets of an effect or a stack, where the key under the pointer is.
    pub(super) fn open_presets_menu(self: &Rc<Self>, menu: Menu) {
        let lines = self.presets.borrow_mut().open(menu).to_vec();
        let rows = editor::vj_preset_rows(&lines, &|line| self.line_text(line));
        let mut state = self.state.borrow_mut();
        state.context = Context::Presets;
        self.show_context(&mut state, rows);
    }

    fn line_text(&self, line: &Line) -> String {
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        match line {
            Line::Heading(word) | Line::Empty(word) => word.text(&say, &with),
            Line::Preset { name, stack, .. } => presets::listed(name, *stack, &with),
            Line::Rule => String::new(),
            Line::Save { .. } => self.say("vj.preset.saveAs"),
            Line::Manage => self.say("vj.preset.manage"),
        }
    }

    /// A row of the menu of presets was chosen.
    pub(super) fn preset_row(self: &Rc<Self>, at: usize) {
        let picked = self
            .presets
            .borrow()
            .pick(at)
            .map(|(pick, menu)| (pick, menu.clone()));
        let Some((pick, menu)) = picked else { return };
        match pick {
            Pick::Use(id) => self.apply_preset(&id, menu.target.to()),
            Pick::Save => {
                let suggestion = menu
                    .suggestion
                    .text(&|key| self.say(key), &|key, value| self.say1(key, value));
                self.presets.borrow_mut().ask =
                    Some(Ask::save_preset(menu.target.source(), suggestion));
                self.sync_presets();
            }
            Pick::Manage => self.manage_presets(),
        }
    }

    /// Uses the preset `id` on an effect, or adds its effects to a stack: one step of undo.
    fn apply_preset(self: &Rc<Self>, id: &str, to: PresetTo) {
        let project = self.state.borrow().document.project().clone();
        match self.app.vj_preset_apply(project, id, to) {
            Ok(state) => {
                self.state
                    .borrow_mut()
                    .document
                    .apply(state.project, state.active);
                self.after_edit();
            }
            Err(err) => self.refused(&err.to_string()),
        }
    }

    /// A preset of the library panel was clicked: its effects go to the stack the inspector is about (the
    /// composition's for an effect that only works there).
    pub(super) fn add_preset(self: &Rc<Self>, id: &str, composition_only: bool) {
        let target = library::preset_target(composition_only, self.browser_target());
        let Some(target) = target else { return };
        self.apply_preset(id, PresetTo::Stack(target.clone()));
        if target == EffectTarget::Composition {
            self.show_inspector(Inspected::Composition, true);
            self.refresh();
        }
    }

    /// Writes what is open of the presets into the window: the question, the list and the delete that waits.
    pub(super) fn sync_presets(&self) {
        let (ask, manage, removing) = {
            let presets = self.presets.borrow();
            (
                presets.ask.clone(),
                presets.manage,
                presets.removing.clone(),
            )
        };
        let data = self.window.global::<PresetsData>();
        if let Some(ask) = &ask {
            data.set_ask_title(self.say(ask.title).into());
            data.set_ask_confirm(self.say(ask.confirm).into());
            data.set_ask_value(ask.value.as_str().into());
        }
        data.set_asking(ask.is_some());
        let shown = removing.as_ref().map(|r| r.list).or(manage);
        if let Some(list) = shown {
            data.set_list_title(self.say(list.title()).into());
            data.set_list_where(self.say(list.where_kept()).into());
            data.set_list_none(self.say(list.none()).into());
            data.set_list_delete(self.say(list.delete()).into());
            data.set_templates(list == List::Templates);
        }
        if let Some(list) = manage {
            let items = {
                let presets = self.presets.borrow();
                presets::items(list, &presets.list, &self.state.borrow().templates)
            };
            let words = self.window.global::<Words>();
            let rows: Vec<PresetRow> = items
                .iter()
                .map(|item| PresetRow {
                    name: item.name.as_str().into(),
                    note: match &item.note {
                        Note::Word(word) => {
                            word.text(&|key| self.say(key), &|key, value| self.say1(key, value))
                        }
                        Note::Summary { layers, columns } => words
                            .invoke_label2(
                                "vj.template.summary".into(),
                                layers.to_string().into(),
                                columns.to_string().into(),
                            )
                            .to_string(),
                    }
                    .into(),
                })
                .collect();
            data.set_rows(ModelRc::new(VecModel::from(rows)));
        }
        data.set_managing(manage.is_some());
        if let Some(removal) = &removing {
            data.set_remove_body(self.say1("vj.library.deleteBody", &removal.name).into());
        }
        data.set_removing(removing.is_some());
    }
}
