//! The document: undo and redo, saving, and what waits for an answer about unsaved changes.

use super::*;

impl CueEditor {
    pub(super) fn step_history(self: &Rc<Self>, undo: bool) {
        let playing = self.playing();
        let mut refused = false;
        self.step_document(|document| refused = !document.step_clock(undo, playing));
        if refused {
            self.tell("timeline.lockedPlaying");
        }
    }

    pub(super) fn step_document(self: &Rc<Self>, step: impl FnOnce(&mut Document)) {
        let (project, clock) = {
            let mut state = self.state.borrow_mut();
            if state.show_locked {
                return;
            }
            let clock = state.document.clock();
            step(&mut state.document);
            (state.document.project().clone(), clock)
        };
        self.reload_timeline();
        self.after_edit_state();
        // The backend keeps the project the window shows, and says which timeline is active now.
        self.background(
            move |app| app.project_sync(project).map_err(|err| err.to_string()),
            move |editor, synced| match synced {
                Ok(active) => {
                    editor.state.borrow_mut().document.set_active(active);
                    editor.reload_timeline();
                    editor.after_edit_state();
                    editor.follow_clock(&clock);
                }
                Err(err) => log::warn!("the project was not synced: {err}"),
            },
        );
    }

    /// Settles the unsaved changes before `then`: asks when there are some.
    pub(super) fn guard(self: &Rc<Self>, then: Then) {
        if self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.changing_project())
        {
            return;
        }
        if self.state.borrow().show_locked {
            return;
        }
        let dirty = self.state.borrow().document.is_dirty();
        if dirty {
            self.state.borrow_mut().then = Some(then);
            self.window.set_asking_unsaved(true);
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
                        Some(ProjectMode::Timeline),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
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
                Ok(state) => self.edited(Ok(state)),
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
                let path = path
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
                        editor.guard(then);
                    }
                }
                Err(err) => log::warn!("the show stays open: {err}"),
            },
        );
    }
}
