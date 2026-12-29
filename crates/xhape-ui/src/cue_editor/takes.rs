//! Microphone and retained audio share the existing project worker and voice job store.
use super::*;
use xhape_app::timeline_view::inspector::Take;

pub(super) const WATCH: u32 = 0x4355_0007;

impl CueEditor {
    pub(crate) fn sync_voice_panel(&self) {
        if self.jobs.borrow().takes.is_some()
            || self.timeline.borrow().selected_kind()
                == Some(xhape_app::timeline_view::lanes::Kind::Voice)
        {
            self.sync_panel();
        }
    }

    fn show_takes(&self, takes: Option<Takes>) {
        self.jobs.borrow_mut().takes = takes;
        self.sync_panel();
    }

    pub(super) fn take_action(self: &Rc<Self>, action: Take) {
        match action {
            Take::Silence => self.background(App::voice_preview_stop, |_, ()| {}),
            Take::Close => {
                self.background(App::voice_preview_stop, |_, ()| {});
                self.show_takes(None);
            }
            Take::Listen(id) => self.background(
                move |app| app.voice_job_preview(id),
                |editor, result| {
                    if let Err(error) = result {
                        editor.tell(&error.message_key());
                    }
                },
            ),
            Take::Attach { id, recover } => {
                let project = self.state.borrow().document.project().clone();
                let previous = self.jobs.borrow_mut().takes.take();
                self.show_takes(Some(Takes::Working));
                self.background(
                    move |app| {
                        app.voice_preview_stop();
                        app.voice_commit(project, id, recover)
                    },
                    move |editor, result| match result {
                        Ok(state) => {
                            editor.jobs.borrow_mut().takes = None;
                            editor.edited(Ok(state));
                            editor.load_media();
                        }
                        Err(error) => {
                            editor.show_takes(previous);
                            editor.tell(&error.message_key());
                        }
                    },
                );
            }
            action => {
                self.app.watches().stop(WATCH);
                let project = self.state.borrow().document.project().clone();
                self.show_takes(Some(Takes::Working));
                self.background(
                    move |app| match action {
                        Take::Record(id) => app.voice_record_start(project, id).map(|()| {
                            Some(Takes::Recording {
                                duration: "0.0".into(),
                                peak: 0.,
                            })
                        }),
                        Take::Stop => app.voice_record_stop().map(|id| Some(Takes::Review(id))),
                        Take::Cancel => app.voice_record_cancel().map(|()| None),
                        Take::Discard(id) => app.voice_job_discard(id).map(|()| None),
                        Take::List(order) => app
                            .voice_jobs(project)
                            .map(|jobs| Some(Takes::retained(&order, jobs))),
                        Take::Retry => Takes::retry(app, project).map(Some),
                        _ => unreachable!(),
                    },
                    |editor, result| match result {
                        Ok(takes) => {
                            if matches!(takes, Some(Takes::Recording { .. })) {
                                editor.watch_take();
                            }
                            editor.show_takes(takes);
                        }
                        Err(error) => {
                            editor.show_takes(None);
                            editor.tell(&error.message_key());
                        }
                    },
                );
            }
        }
    }

    fn watch_take(&self) {
        self.app.voice_record_watch(WATCH, |status| {
            let Some(status) = status else { return false };
            on_editor(move |editor| {
                if !matches!(editor.jobs.borrow().takes, Some(Takes::Recording { .. })) {
                    return;
                }
                if status.done {
                    editor.take_action(Take::Stop);
                } else {
                    editor.jobs.borrow_mut().takes = Some(Takes::Recording {
                        duration: status.duration.clone(),
                        peak: status.peak,
                    });
                    editor.timeline.borrow().recording_level(Takes::meter(
                        &status.duration,
                        status.peak,
                        &|k, v| editor.say_with(k, v),
                    ));
                }
            });
            true
        });
    }
}
