//! The files of mappings of the VJ window (plan item V7b): Import mappings and Export mappings, from the Remote
//! control menu and from the Mappings panel. The backend reads and writes the file and finds what an import would
//! overwrite (`App::vj_mappings_*`); this asks for the file, asks the question when something clashes
//! (`xhape_app::vj_view::mapfile`) and shows what was done in the status bar.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use xhape_app::App;
use xhape_app::session::{MapSource, MappingsImported};
use xhape_app::vj_view::mapfile::{self, Pending};
use xhape_project::Project;
use xhape_project::vj_mapfile::{Controller, ImportChoice};

use super::VjEditor;
use crate::{ClashRow, MapFileData};

/// What reading the mappings of `from` would do.
fn look(app: &App, project: Project, from: MapSource) -> Result<Pending, String> {
    app.vj_mappings_import_preview(project, &from)
        .map(|plan| Pending::new(from, plan))
        .map_err(|err| err.to_string())
}

impl VjEditor {
    fn on_mapfile<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&MapFileData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<MapFileData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    /// Hooks the callbacks of the question an import asks.
    pub(super) fn wire_mapfile(self: &Rc<Self>) {
        self.on_mapfile(
            |d, f| d.on_set(move |at, keep| f((at, keep))),
            |e, (at, keep)| {
                if let (Some(pending), Ok(at)) =
                    (e.mapfile.borrow_mut().as_mut(), usize::try_from(at))
                {
                    pending.set(at, keep);
                }
                e.sync_mapfile();
            },
        );
        self.on_mapfile(
            |d, f| d.on_replace_all_chosen(move || f(())),
            |e, ()| e.finish_import(Pending::replace_all),
        );
        self.on_mapfile(
            |d, f| d.on_keep_existing_chosen(move || f(())),
            |e, ()| e.finish_import(Pending::keep_existing),
        );
        self.on_mapfile(
            |d, f| d.on_go_chosen(move || f(())),
            |e, ()| e.finish_import(Pending::choice),
        );
        self.on_mapfile(
            |d, f| d.on_cancelled(move || f(())),
            |e, ()| {
                *e.mapfile.borrow_mut() = None;
                e.sync_mapfile();
            },
        );
    }

    /// Picks a `.xhapemap` file; without clashes it is read at once, otherwise the question is asked.
    pub(super) fn import_mappings(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let format = self.say("vj.mapfile.import");
        self.background(
            move |app| {
                let path = rfd::FileDialog::new()
                    .add_filter(format, &[mapfile::EXTENSION])
                    .pick_file()?
                    .to_string_lossy()
                    .into_owned();
                Some(look(app, project, MapSource::File(path)))
            },
            |editor, looked| {
                if let Some(looked) = looked {
                    editor.ask_import(looked);
                }
            },
        );
    }

    /// Reads the preset of a controller into the show, asking first about what it would overwrite.
    pub(super) fn controller_preset(self: &Rc<Self>, controller: Controller) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| look(app, project, MapSource::Controller(controller)),
            Self::ask_import,
        );
    }

    /// Without clashes the mappings are read at once, otherwise the question is asked.
    fn ask_import(self: &Rc<Self>, looked: Result<Pending, String>) {
        match looked {
            Ok(pending) if pending.is_clear() => {
                self.run_import(pending.from, ImportChoice::default());
            }
            Ok(pending) => {
                *self.mapfile.borrow_mut() = Some(pending);
                self.sync_mapfile();
            }
            Err(err) => self.mapfile_failed(&err),
        }
    }

    /// Writes the mappings and knob links of the show to a file.
    pub(super) fn export_mappings(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let format = self.say("vj.mapfile.export");
        self.background(
            move |app| {
                let path = rfd::FileDialog::new()
                    .add_filter(format, &[mapfile::EXTENSION])
                    .set_file_name(mapfile::file_name(&project.name))
                    .save_file()?
                    .to_string_lossy()
                    .into_owned();
                Some(
                    app.vj_mappings_export(project, &path)
                        .map_err(|err| err.to_string()),
                )
            },
            |editor, done| match done {
                Some(Ok(())) => editor
                    .data()
                    .set_message(editor.say("vj.mapfile.exported").into()),
                Some(Err(err)) => editor.mapfile_failed(&err),
                None => {}
            },
        );
    }

    fn mapfile_failed(&self, why: &str) {
        log::warn!("the mappings file was not used: {why}");
        self.data().set_message(self.told(why).into());
    }

    /// The question was answered: the file is read as `choice` says, and the question goes.
    fn finish_import(self: &Rc<Self>, choice: impl FnOnce(&Pending) -> ImportChoice) {
        let Some(pending) = self.mapfile.borrow_mut().take() else {
            return;
        };
        self.sync_mapfile();
        let choice = choice(&pending);
        self.run_import(pending.from, choice);
    }

    /// Reads the file into the show: one step of undo, and what was imported, skipped and kept is said.
    fn run_import(self: &Rc<Self>, from: MapSource, choice: ImportChoice) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                app.vj_mappings_import(project, &from, &choice)
                    .map_err(|err| err.to_string())
            },
            |editor, done| match done {
                Ok(MappingsImported {
                    state,
                    imported,
                    skipped,
                    kept,
                }) => {
                    editor
                        .state
                        .borrow_mut()
                        .document
                        .apply(state.project, state.active);
                    editor.after_edit();
                    let said = editor.window.global::<crate::Words>().invoke_label3(
                        "vj.mapfile.imported".into(),
                        imported.to_string().into(),
                        skipped.to_string().into(),
                        kept.to_string().into(),
                    );
                    editor.data().set_message(said);
                }
                Err(err) => editor.mapfile_failed(&err),
            },
        );
    }

    /// Writes the question into the window, or takes it away.
    pub(super) fn sync_mapfile(&self) {
        let data = self.window.global::<MapFileData>();
        let pending = self.mapfile.borrow();
        let Some(pending) = pending.as_ref() else {
            data.set_asking(false);
            return;
        };
        let state = self.state.borrow();
        let project = state.document.project();
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        let words = self.window.global::<crate::Words>();
        let rows: Vec<ClashRow> = pending
            .lines(&project.vj, &project.videos)
            .iter()
            .map(|line| ClashRow {
                source: line.source.text(&say, &with).into(),
                was: line.existing.text(&say, &with).into(),
                now: line.incoming.text(&say, &with).into(),
                keep: line.keep,
            })
            .collect();
        data.set_title(
            self.say1(
                "vj.mapfile.conflictTitle",
                &pending.plan.conflicts.len().to_string(),
            )
            .into(),
        );
        data.set_body(words.invoke_label2(
            "vj.mapfile.conflictBody".into(),
            pending.plan.taken.to_string().into(),
            pending.plan.skipped.to_string().into(),
        ));
        data.set_overwrite(self.say("vj.mapfile.overwrite").into());
        data.set_keep(self.say("vj.mapfile.keep").into());
        data.set_cancel(self.say("dialog.cancel").into());
        data.set_replace_all(self.say("vj.mapfile.replaceAll").into());
        data.set_keep_existing(self.say("vj.mapfile.keepExisting").into());
        data.set_go(self.say(pending.go_key()).into());
        data.set_rows(ModelRc::new(VecModel::from(rows)));
        data.set_asking(true);
    }
}
