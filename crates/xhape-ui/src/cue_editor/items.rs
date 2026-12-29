//! The items of the timeline: the inspector, its jobs (voice, conversion, tempo, relinking) and the edits.

use super::*;

impl CueEditor {
    /// The SELECTION panel: the rows of the item or track selected, or else the summary of what has none.
    pub(super) fn sync_panel(&self) {
        use xhape_app::timeline_view::lanes::Kind;
        self.show_panel(false);
        let kind = self.timeline.borrow().selected_kind();
        if matches!(kind, Some(Kind::Midi | Kind::Audio | Kind::Video)) {
            self.look_around();
        }
    }

    /// Asks for the MIDI ports and the offline media the panel shows, off the UI thread: neither a MIDI service nor a
    /// drive has to answer. The panel is drawn again when they changed.
    pub(super) fn look_around(&self) {
        let ticket = self.around_ticket.get().wrapping_add(1);
        self.around_ticket.set(ticket);
        if self.looking_around.replace(true) {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| Around {
                ports: app
                    .devices_list_midi()
                    .map(|ports| ports.into_iter().map(|port| port.name).collect())
                    .unwrap_or_default(),
                offline: xhape_project::media::offline_ids(&project)
                    .into_iter()
                    .collect(),
            },
            move |editor, around| {
                editor.looking_around.set(false);
                if editor.around.replace(around.clone()) != around {
                    editor.show_panel(false);
                }
                if editor.around_ticket.get() != ticket {
                    editor.look_around();
                }
            },
        );
    }

    fn show_panel(&self, kept: bool) {
        let (rate, start) = Self::rate_and_start(&self.state.borrow());
        self.timeline.borrow().show_selection(
            &self.window,
            rate,
            start,
            &|count| self.say1("inspector.manySelected", &count.to_string()),
            &self.say("inspector.manyHint"),
        );
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        let live = self.live(&project);
        self.timeline.borrow_mut().show_inspector(
            &self.window,
            &project,
            &active,
            live,
            &|key, values| self.say_with(key, values),
            kept,
        );
    }

    /// What the panel reads from the running application, for the kind of item that is selected.
    pub(super) fn live(&self, project: &Project) -> Live {
        use xhape_app::timeline_view::lanes::Kind;
        let kind = self.timeline.borrow().selected_kind();
        let (stopped, audition) = {
            let state = self.state.borrow();
            (
                state
                    .position
                    .is_none_or(|position| position.state == TransportState::Stopped),
                !state.live,
            )
        };
        let mut jobs = self.jobs.borrow_mut();
        let mut live = Live {
            takes: jobs
                .takes
                .clone()
                .or_else(|| self.app.voice_pending().then_some(Takes::Unsaved)),
            generating: jobs.generating.clone(),
            detecting: jobs.detecting.clone(),
            converting: jobs.converting.clone(),
            stopped,
            routing: self.app.audio_routing(),
            audition: audition
                && self
                    .app
                    .preferences_get()
                    .is_ok_and(|prefs| prefs.preview.is_some()),
            ..Live::default()
        };
        match kind {
            Some(Kind::Voice) => {
                live.microphone = self
                    .app
                    .preferences_get()
                    .ok()
                    .and_then(|p| p.microphone)
                    .filter(|m| !m.device.is_empty())
                    .map(|m| format!("{} · {}", m.device, m.channel));
                live.views = self.app.operator_views(project.clone()).unwrap_or_default();
            }
            Some(Kind::Midi) => {
                live.ports.clone_from(&self.around.borrow().ports);
            }
            Some(Kind::Audio | Kind::Video) => {
                live.media =
                    xhape_project::media::list_known(project, &self.around.borrow().offline).items;
                if kind == Some(Kind::Video) {
                    live.codecs = self.timeline.borrow().codecs();
                    live.hap = *jobs
                        .hap
                        .get_or_insert_with(xhape_app::video::files::video_hap_available);
                }
            }
            _ => {}
        }
        live
    }

    /// Runs what a button of the panel asked for; what is long runs off the UI thread and shows while it runs.
    pub(super) fn run_job(self: &Rc<Self>, job: Job) {
        match job {
            Job::Take(action) => self.take_action(action),
            Job::Generate(id) => self.voice_work(id, false),
            Job::Import(id) => self.voice_work(id, true),
            Job::Listen(id) => {
                let project = self.state.borrow().document.project().clone();
                self.background(
                    move |app| app.voice_preview(project, id),
                    |editor, done| {
                        if let Err(err) = done {
                            editor.tell(&err.message_key());
                        }
                    },
                );
            }
            Job::StopListening => self.background(App::voice_preview_stop, |_, ()| {}),
            Job::Convert(asset) => self.convert(&asset),
            Job::CancelConvert => {
                if let Some(run) = self.jobs.borrow_mut().converting.as_mut() {
                    run.cancelled = true;
                }
                xhape_app::video::files::video_convert_cancel();
                self.sync_panel();
            }
            Job::Detect(asset) => self.detect(&asset),
            Job::Relink(id) => self.relink(id),
        }
    }

    /// Has the provider speak the order, or takes its recording from a file the user picks; the audio is then attached.
    pub(super) fn voice_work(self: &Rc<Self>, id: String, import: bool) {
        if self.jobs.borrow().generating.is_some() {
            return;
        }
        self.jobs.borrow_mut().generating = Some(id.clone());
        self.sync_panel();
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                let job = if import {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("Audio", &["wav", "mp3", "aif", "aiff", "flac", "ogg"])
                        .pick_file()
                    else {
                        return Ok(None);
                    };
                    app.voice_import(project.clone(), id, path)?
                } else {
                    app.voice_generate(project.clone(), id)?
                };
                app.voice_commit(project, job, false).map(Some)
            },
            |editor, done| {
                editor.jobs.borrow_mut().generating = None;
                match done {
                    Ok(Some(state)) => {
                        editor.edited(Ok(state));
                        editor.load_media();
                    }
                    Ok(None) => editor.sync_panel(),
                    Err(err) => {
                        editor.sync_panel();
                        editor.tell(&err.message_key());
                    }
                }
            },
        );
    }

    /// Converts the video to HAP, with its progress on the panel, and shows the copy in every clip of the video.
    pub(super) fn convert(self: &Rc<Self>, id: &str) {
        let project = self.state.borrow().document.project().clone();
        let Some(asset) = project.videos.iter().find(|v| v.id == id).cloned() else {
            return;
        };
        if self.jobs.borrow().converting.is_some() {
            return;
        }
        self.jobs.borrow_mut().converting = Some(Converting {
            asset: asset.id.clone(),
            percent: 0,
            cancelled: false,
        });
        self.sync_panel();
        let name = asset.name.clone();
        self.background(
            move |app| {
                let path = app
                    .video_convert_hap(&asset, None)
                    .map_err(|e| e.to_string())?;
                app.project_replace_video(project, &asset.id, &path)
                    .map(|state| (state, asset.name))
                    .map_err(|e| e.to_string())
            },
            move |editor, done| {
                let cancelled = editor
                    .jobs
                    .borrow_mut()
                    .converting
                    .take()
                    .is_some_and(|run| run.cancelled);
                match done {
                    Ok((state, name)) => {
                        editor.edited(Ok(state));
                        editor.load_media();
                        let text = editor.say1("status.convertedHap", &name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                    }
                    Err(_) if cancelled => {
                        editor.sync_panel();
                        let text = editor.say1("status.convertCancelled", &name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                    }
                    Err(err) => {
                        editor.sync_panel();
                        editor.tell_error(&err);
                    }
                }
            },
        );
    }

    /// How far the conversion has got.
    pub fn convert_progress(&self, progress: &xhape_app::video::ConvertProgress) {
        let percent = progress.done * 100 / progress.total.max(1);
        let changed = {
            let mut jobs = self.jobs.borrow_mut();
            match jobs.converting.as_mut() {
                Some(run) if run.asset == progress.asset && run.percent != percent => {
                    run.percent = percent;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.sync_panel();
        }
    }

    /// Finds the tempo of the song and sets it, as an edit (one step of undo).
    pub(super) fn detect(self: &Rc<Self>, id: &str) {
        let project = self.state.borrow().document.project().clone();
        let Some(asset) = project.assets.iter().find(|a| a.id == id).cloned() else {
            return;
        };
        if self.jobs.borrow().detecting.is_some() {
            return;
        }
        self.jobs.borrow_mut().detecting = Some(asset.id.clone());
        self.sync_panel();
        self.background(
            move |app| {
                let bpm = app.audio_detect_bpm(&asset).map_err(|e| e.to_string());
                (asset, bpm)
            },
            |editor, (asset, bpm)| {
                editor.jobs.borrow_mut().detecting = None;
                let found = match bpm {
                    Ok(Some(bpm)) => (bpm * 100.0).round() / 100.0,
                    Ok(None) => {
                        editor.sync_panel();
                        let text = editor.say1("status.tempoNone", &asset.name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                        return;
                    }
                    Err(err) => {
                        editor.sync_panel();
                        let text = format!("{}: {}", asset.name, editor.told(&err));
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                        return;
                    }
                };
                editor.edit(Request::Item(xhape_project::ItemOp::SetAssetBpm {
                    id: asset.id.clone(),
                    bpm: Some(found),
                }));
                let text = editor
                    .window
                    .global::<Words>()
                    .invoke_label2(
                        "status.tempoFound".into(),
                        asset.name.as_str().into(),
                        found.to_string().into(),
                    )
                    .to_string();
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(text.into());
            },
        );
    }

    /// Links the media to the file the user picks (and the other offline media found beside it).
    pub(super) fn relink(self: &Rc<Self>, id: String) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new().pick_file() else {
                    return Ok(None);
                };
                app.media_relink(project, &id, &path)
                    .map(Some)
                    .map_err(|e| e.to_string())
            },
            |editor, done| match done {
                Ok(Some(relinked)) => {
                    editor.edited(Ok(relinked.state));
                    editor.load_media();
                    let text = editor.say1("media.relinked", &relinked.found.to_string());
                    editor
                        .window
                        .global::<crate::TimelineData>()
                        .set_message(text.into());
                }
                Ok(None) => {}
                Err(err) => editor.tell_error(&err),
            },
        );
    }

    /// Draws another curve over the pictures of the video clips.
    pub(super) fn show_curve(&self, of: xhape_project::ClipCurve) {
        let name = self.say(xhape_app::timeline_view::context::curve_keys(of).0);
        self.timeline
            .borrow_mut()
            .show_curve(&self.window, of, &name);
        self.sync_panel();
    }

    /// Something was used in the SELECTION panel: the edit it asks for is made, or the field says what is wrong.
    pub(super) fn inspect(self: &Rc<Self>, key: &str, used: Used<'_>) {
        if self.state.borrow().show_locked {
            return;
        }
        let outcome = self
            .timeline
            .borrow()
            .inspect(key, used, &|k, values| self.say_with(k, values));
        match outcome {
            Outcome::Edit(request) => self.edit(request),
            Outcome::Delete => {
                let request = self.timeline.borrow().delete_request();
                if let Some(request) = request {
                    self.edit(request);
                }
            }
            Outcome::Run(job) => self.run_job(job),
            Outcome::Show(of) => self.show_curve(of),
            Outcome::Invalid(message) => self.timeline.borrow().refuse(key, &message),
            Outcome::Nothing => {}
        }
    }

    /// Something of the panel is held and moves: the show follows it, and [`Self::let_go`] makes it one step of undo.
    pub(super) fn hold(self: &Rc<Self>, key: &str, used: Used<'_>) {
        if !self.accepts_project_input() || self.state.borrow().show_locked || self.editing.get() {
            return;
        }
        let outcome = self
            .timeline
            .borrow()
            .inspect(key, used, &|k, values| self.say_with(k, values));
        let Outcome::Edit(request) = outcome else {
            return;
        };
        if request.reads_media() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        match self.app.timeline_edit(project, request) {
            Ok(state) => {
                self.holding.set(true);
                self.state
                    .borrow_mut()
                    .document
                    .controlled(state.project, state.active, false);
                self.show_panel(true);
            }
            Err(err) => self.tell_error(&err.to_string()),
        }
    }

    /// What was held in the panel was let go.
    pub(super) fn let_go(&self) {
        if !self.holding.take() {
            return;
        }
        {
            let document = &mut self.state.borrow_mut().document;
            let (project, active) = (document.project().clone(), document.active().to_owned());
            document.controlled(project, active, true);
        }
        self.reload_timeline();
        self.show_panel(true);
        self.refresh();
    }

    /// Makes `request` on the timeline: one step of undo. What reads audio runs off the UI thread.
    pub fn edit(self: &Rc<Self>, request: Request) {
        if !self.accepts_project_input() || self.state.borrow().show_locked || self.editing.get() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let sound = match &request {
            Request::TrackGain { track, db } => {
                // The output follows the fader alone: rebuilding its clips would restart what plays.
                let _ = self.app.output_set_track_gain(track, *db);
                false
            }
            // How a track is drawn or locked changes nothing of what plays.
            Request::Collapse { .. } | Request::Item(xhape_project::ItemOp::ToggleLock { .. }) => {
                false
            }
            _ if request.only_looks() => false,
            _ => self.state.borrow().info.is_some(),
        };
        if !request.reads_media() {
            let copies = request
                .selects_new()
                .then(|| self.timeline.borrow().all_ids());
            let answer = self.app.timeline_edit(project, request);
            let done = answer.is_ok();
            self.edited(answer.map_err(|err| err.to_string()));
            if let Some(before) = copies.filter(|_| done) {
                self.timeline.borrow_mut().select_new(&self.window, &before);
                self.after_edit_state();
            }
            if sound {
                self.send_clips();
            }
            return;
        }
        self.editing.set(true);
        self.background(
            move |app| {
                app.timeline_edit(project, request)
                    .map_err(|err| err.to_string())
            },
            move |editor, answer| {
                editor.editing.set(false);
                editor.edited(answer);
                if sound {
                    editor.send_clips();
                }
            },
        );
    }

    /// Sends the clips the project has now to the running output, so an edit is heard at once.
    pub(super) fn send_clips(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.output_set_clips(project).map_err(|err| err.to_string()),
            |_, sent| {
                if let Err(err) = sent {
                    log::warn!("the edit was not sent to the output: {err}");
                }
            },
        );
    }

    /// A fader of a track header is dragged: the header follows the pointer and the running output hears the level.
    pub(super) fn preview_gain(&self, index: i32, position: f32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let db = xhape_app::timeline_view::meter::fader_to_db(position);
        let timeline = self.timeline.borrow();
        let Some(track) = timeline.track_id(index) else {
            return;
        };
        timeline.preview_gain(index, position, db);
        if let Err(err) = self.app.output_set_track_gain(track, db) {
            log::debug!("the fader was not sent to the output: {err}");
        }
    }

    /// The backend answered an edit: the project is the document's next step, or the status line says why not.
    pub(super) fn edited(self: &Rc<Self>, answer: Result<xhape_project::ProjectState, String>) {
        match answer {
            Ok(state) => {
                let clock = {
                    let document = &mut self.state.borrow_mut().document;
                    let clock = document.clock();
                    document.apply(state.project, state.active);
                    clock
                };
                self.reload_timeline();
                self.after_edit_state();
                self.follow_clock(&clock);
            }
            Err(err) => {
                self.reload_timeline();
                self.tell_error(&err);
            }
        }
    }
}
