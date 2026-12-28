//! The document: undo and redo, saving, the recording it stops, and what waits for an answer.

use super::*;

impl VjEditor {
    pub(super) fn step_history(self: &Rc<Self>, undo: bool) {
        // A step can take a clip away or bring it back.
        if self.data().get_locked() {
            let message = self.told("show.error.gridLocked");
            return self.data().set_message(message.into());
        }
        let playing = self.playing();
        let mut refused = false;
        self.step_document(|document| refused = !document.step_clock(undo, playing));
        if refused {
            self.data().set_message(self.told("prefs.stop").into());
        }
    }

    pub(super) fn step_document(self: &Rc<Self>, step: impl FnOnce(&mut Document)) {
        let (project, shared, clock) = {
            let mut state = self.state.borrow_mut();
            let clock = state.document.clock();
            let graphs = state.document.project().vj.graphs.clone();
            step(&mut state.document);
            let project = state.document.project().clone();
            let shared = xhape_app::history::shared_edits(&graphs, &project.vj.graphs);
            (project, shared, clock)
        };
        self.after_edit();
        // The backend keeps the project the window shows.
        self.background(
            move |app| {
                let mut active = app.project_sync(project)?;
                // The backend keeps its own graph library: the values the step changed are edits of it.
                for op in shared {
                    active = app.vj_edit(None, op)?.active;
                }
                Ok(active)
            },
            move |editor, synced: xhape_project::Result<String>| match synced {
                Ok(active) => {
                    editor.state.borrow_mut().document.set_active(active);
                    // The output that is open counts the old timecode.
                    if editor.state.borrow().document.clock() != clock {
                        editor.routes_changed();
                    }
                }
                Err(err) => log::warn!("the project was not synced: {err}"),
            },
        );
    }

    /// Settles what `then` would lose first: asks when there are unsaved changes or clips on air.
    pub(super) fn guard(self: &Rc<Self>, then: Then) {
        if self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.changing_project())
        {
            return;
        }
        let (dirty, on_air) = {
            let state = self.state.borrow();
            (state.document.is_dirty(), !state.play.playing.is_empty())
        };
        self.window.set_leaving_on_air(on_air);
        if dirty {
            self.state.borrow_mut().then = Some(then);
            self.window.set_asking_unsaved(true);
        } else if on_air {
            self.state.borrow_mut().then = Some(then);
            self.window.set_asking_on_air(true);
        } else {
            self.perform(then);
        }
    }

    pub(super) fn save_and_then(self: &Rc<Self>) {
        let then = self.state.borrow_mut().then.take();
        self.save(false, then);
    }

    pub(super) fn discard_and_then(self: &Rc<Self>) {
        let then = self.state.borrow_mut().then.take();
        if let Some(then) = then {
            self.perform(then);
        }
    }

    pub(super) fn perform(self: &Rc<Self>, then: Then) {
        let project = Arc::clone(&self.project_work);
        let untitled = self.say("project.untitled");
        self.with_shell(|shell| match then {
            Then::Leave => shell.leave_editor(project),
            Then::New => shell.replace_editor(project, move |app, expected| {
                let state = app
                    .project_new_at(
                        untitled,
                        FrameRate::Fps25,
                        Some(ProjectMode::Vj),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
            Then::NewCue => shell.replace_editor(project, move |app, expected| {
                let state = app
                    .project_new_at(
                        untitled,
                        FrameRate::Fps25,
                        Some(ProjectMode::Timeline),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
            Then::Template(at) => {
                let id = self
                    .state
                    .borrow()
                    .templates
                    .get(at)
                    .map(|template| template.id.clone());
                if let Some(id) = id {
                    shell.replace_editor(project, move |app, expected| {
                        let state = app
                            .vj_template_new_at(&id, &untitled, Some(expected))
                            .map_err(|err| err.to_string())?;
                        Ok(Some(Document::load(state.project, None, state.active)))
                    });
                }
            }
            Then::Open => shell.replace_editor(project, |app, expected| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Xhape", &["xhape"])
                    .pick_file()
                else {
                    return Ok(None);
                };
                let state = app
                    .project_open_at(path.clone(), Some(expected))
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(
                    state.project,
                    Some(path),
                    state.active,
                )))
            }),
        });
    }

    /// Stops the recording, which adds its file to the media of the show.
    pub(super) fn stop_recording(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.vj_record_stop(project).map_err(|err| err.to_string()),
            |editor, stopped| {
                editor.state.borrow_mut().stopping_record = false;
                match stopped {
                    Ok(saved) => {
                        let name = std::path::Path::new(&saved.path).file_name().map_or_else(
                            || saved.path.clone(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        editor
                            .state
                            .borrow_mut()
                            .document
                            .apply(saved.state.project, saved.state.active);
                        editor.after_edit();
                        editor
                            .data()
                            .set_message(editor.say1("status.recordSaved", &name).into());
                    }
                    Err(err) => {
                        log::warn!("the recording did not stop cleanly: {err}");
                        editor.data().set_message(editor.told(&err).into());
                    }
                }
            },
        );
    }

    /// A recording that went wrong on its own is stopped, which saves what was written.
    pub(super) fn stop_failed_recording(self: &Rc<Self>) {
        let failed = {
            let mut state = self.state.borrow_mut();
            let failed = !state.stopping_record
                && state
                    .record
                    .as_ref()
                    .is_some_and(|record| record.recording && record.error.is_some());
            state.stopping_record |= failed;
            failed
        };
        if failed {
            self.stop_recording();
        }
    }

    /// Saves the show, asking where when it never was saved or `as_new`; `then` goes on afterwards.
    pub(super) fn save(self: &Rc<Self>, as_new: bool, then: Option<Then>) {
        if self.state.borrow().document.path().is_none() {
            self.state.borrow_mut().then = then;
            self.window.set_asking_name(true);
            return;
        }
        self.write_save(as_new, then);
    }

    /// The name of a project that was never saved is answered: it is set, and the file is asked for.
    pub(super) fn name_saved(self: &Rc<Self>, name: &str) {
        let then = self.state.borrow_mut().then.take();
        if name.trim() != self.state.borrow().document.project().name {
            let project = self.state.borrow().document.project().clone();
            match self.app.project_rename(project, name) {
                Ok(state) => self.media_changed(state),
                Err(err) => return log::warn!("the name was refused: {err}"),
            }
        }
        self.write_save(false, then);
    }

    pub(super) fn write_save(self: &Rc<Self>, as_new: bool, then: Option<Then>) {
        let (project, path) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.path().cloned().filter(|_| !as_new),
            )
        };
        self.background(
            move |app| {
                let path: PathBuf = path
                    .or_else(|| {
                        rfd::FileDialog::new()
                            .add_filter("Xhape", &["xhape"])
                            .set_file_name(format!("{}.xhape", project.name))
                            .save_file()
                    })
                    // No path is a dialog that was cancelled: the show stays as it is.
                    .ok_or_else(|| "the save was cancelled".to_string())?;
                let path = if path.extension().is_some() {
                    path
                } else {
                    path.with_extension("xhape")
                };
                let saved = app
                    .project_save(project.clone(), path.clone())
                    .map_err(|err| err.to_string())?;
                Ok::<_, String>((path, project, saved))
            },
            move |editor, saved| match saved {
                Ok((path, snapshot, saved)) => {
                    editor.state.borrow_mut().document.mark_saved(
                        path,
                        SaveResult {
                            meta: Some(saved.meta.clone()),
                            links: Some(SavedLinks {
                                assets: saved.assets.clone(),
                                videos: saved.videos.clone(),
                            }),
                            graphs: Some(saved.vj.graphs.clone()),
                            snapshot: Some(snapshot),
                        },
                    );
                    editor.refresh();
                    if let Some(then) = then {
                        // What was on air was said when it asked to save.
                        if editor.state.borrow().document.is_dirty() {
                            editor.guard(then);
                        } else {
                            editor.perform(then);
                        }
                    }
                }
                Err(err) => log::warn!("the show stays open: {err}"),
            },
        );
    }
}
