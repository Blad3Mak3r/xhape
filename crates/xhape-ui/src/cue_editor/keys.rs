//! The shortcuts and the menu entries, and what each one runs.

use super::*;
use crate::preferences::Page;

impl CueEditor {
    pub(super) fn key(
        self: &Rc<Self>,
        text: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> bool {
        if !self.accepts_project_input() {
            return true;
        }
        if self.window.global::<crate::AboutState>().get_visible() {
            return true;
        }
        // Enter is GO in a prepared show; a button or a row that has the focus takes it for itself first.
        if text == "\n"
            && !(ctrl || alt || meta)
            && self.state.borrow().live
            && self
                .show
                .borrow()
                .panel()
                .is_some_and(|panel| panel.header.go_enabled)
        {
            self.show_action(ShowAction::Go);
            return true;
        }
        let Some(combo) = editor::combo_of(text, ctrl, alt, shift, meta) else {
            return false;
        };
        let binding = self.state.borrow().keys.find(&combo).cloned();
        let Some(binding) = binding else {
            return false;
        };
        let (live, locked) = {
            let state = self.state.borrow();
            (state.live, state.show_locked)
        };
        // Live only follows the show: what places things belongs to the editor.
        if binding.edit_only && live {
            return false;
        }
        // A locked show keeps to the show: nothing that edits, opens, closes or leaves Live.
        if binding.locked && locked {
            return true;
        }
        if let Some(run) = Run::of_action(&binding.action) {
            self.run(run);
        }
        true
    }

    /// The arrow keys: with items selected in the editor they nudge them (a frame, or 25 with Shift), else they move
    /// the playhead.
    pub(super) fn step_key(self: &Rc<Self>, sign: i64, second: bool) {
        if self.nudge_point(sign * if second { 25 } else { 1 }, 0) {
            return;
        }
        let nudge = !self.state.borrow().live && self.timeline.borrow().can_nudge();
        if !nudge {
            self.seek_by(sign, second);
            return;
        }
        let request = self
            .timeline
            .borrow()
            .nudge_request(sign * if second { 25 } else { 1 });
        if let Some(request) = request {
            self.edit(request);
        }
    }

    /// An arrow key with a point of a curve chosen moves it. False when none is.
    fn nudge_point(self: &Rc<Self>, frames: i64, steps: i64) -> bool {
        if self.state.borrow().live {
            return false;
        }
        let Some(request) = self.timeline.borrow().nudge_point(frames, steps) else {
            return false;
        };
        if let Some(request) = request {
            self.edit(request);
        }
        true
    }

    /// Copies the items that are selected. False when there are none.
    fn copy(&self) -> bool {
        let ids = self.timeline.borrow().selection().to_vec();
        let project = self.state.borrow().document.project().clone();
        let copied = self.app.timeline_copy(project, &ids);
        copied.unwrap_or_else(|err| {
            self.tell_error(&err.to_string());
            false
        })
    }

    /// The place and the id of the active timeline.
    fn active_at(&self) -> (i32, String) {
        let state = self.state.borrow();
        let active = &state.document.active_timeline().id;
        let timelines = &state.document.project().timelines;
        let at = timelines.iter().position(|t| &t.id == active);
        (at.unwrap_or_default() as i32, active.clone())
    }

    /// The place and the id of the track that the Track menu acts on.
    fn menu_track(&self) -> Option<(usize, String)> {
        let view = self.timeline.borrow();
        let at = view.selected_lane()?;
        Some((at, view.track_at(at)?))
    }

    /// Moves the playhead to the marker before or after it, or says that there is none.
    fn step_marker(self: &Rc<Self>, forward: bool) {
        let to = {
            let state = self.state.borrow();
            let project = state.document.project();
            let timeline = &state.document.active_timeline().id;
            let from = Self::frame_of(&state).saturating_sub(Self::rate_and_start(&state).1);
            self.app.marker_step_at(project, timeline, from, forward)
        };
        match to {
            Some(frame) => self.seek_to_offset(frame),
            None if forward => self.tell("marks.step.none.next"),
            None => self.tell("marks.step.none.previous"),
        }
    }

    pub(super) fn run(self: &Rc<Self>, run: Run) {
        match run {
            Run::AdvancedOutput => self.open_advanced(),
            Run::Fullscreen(n) => self.route(n, true),
            Run::Windowed(n) => self.route(n, false),
            Run::New => self.guard(Then::New),
            Run::Open => self.guard(Then::Open),
            Run::Save => self.save(false, None),
            Run::SaveAs => self.save(true, None),
            Run::Close => self.guard(Then::Leave),
            Run::Undo => self.step_history(true),
            Run::Redo => self.step_history(false),
            Run::PlayPause => {
                if self.playing() {
                    self.pause();
                } else {
                    self.play();
                }
            }
            Run::Stop => self.stop(),
            Run::FrameBack => self.step_key(-1, false),
            Run::FrameForward => self.step_key(1, false),
            Run::SecondBack => self.step_key(-1, true),
            Run::SecondForward => self.step_key(1, true),
            Run::ViewEdit => self.set_view(false),
            Run::ViewLive => self.set_view(true),
            Run::Panic => self.panic(),
            Run::CutClip => {
                if self.copy() {
                    let request = self.timeline.borrow().delete_request();
                    if let Some(request) = request {
                        self.edit(request);
                    }
                }
            }
            Run::CopyClip => {
                if self.copy() {
                    self.tell("status.copied");
                }
            }
            Run::PasteClip => {
                if self.app.timeline_pasteable().items {
                    self.edit(Request::Paste {
                        at: self.playhead_offset(),
                    });
                } else {
                    self.tell("status.nothingToPaste");
                }
            }
            Run::Normalise => self.edit(Request::Normalise { ids: Vec::new() }),
            Run::SelectAll => {
                self.timeline.borrow_mut().select_all(&self.window);
                self.after_edit_state();
            }
            Run::StepItem(forward) => {
                self.timeline.borrow_mut().step_item(&self.window, forward);
                self.after_edit_state();
            }
            Run::StepTrack(down) => {
                if self.nudge_point(0, if down { -1 } else { 1 }) {
                    return;
                }
                self.timeline.borrow_mut().step_track(&self.window, down);
                self.after_edit_state();
            }
            Run::Deselect => {
                let dragging = self.timeline.borrow_mut().lane_cancel(&self.window)
                    || self.timeline.borrow_mut().rail_cancel(&self.window);
                // The point first, then the clip.
                if !dragging && self.timeline.borrow_mut().drop_point(&self.window) {
                    self.after_edit_state();
                    return;
                }
                if !dragging {
                    self.timeline.borrow_mut().drop_mark(&self.window);
                }
                self.timeline.borrow_mut().deselect(&self.window);
                self.after_edit_state();
            }
            Run::Rail(index) => self.rail_action(index),
            Run::GoToTimeline(index) => self.select_timeline(i32::from(index)),
            Run::StepTimeline(forward) => {
                if self.playing() {
                    return self.tell("timeline.lockedPlaying");
                }
                let (at, _) = self.active_at();
                self.select_timeline(if forward { at + 1 } else { at - 1 });
            }
            Run::AddTimeline => self.add_timeline(),
            Run::RenameTimeline => self.rename_tab(self.active_at().0),
            Run::DeleteTimeline => self.ask_remove(&self.active_at().1),
            Run::MoveTimeline(right) => {
                let (at, id) = self.active_at();
                if let Ok(to) = usize::try_from(if right { at + 1 } else { at - 1 }) {
                    self.act(Action::Edit(Request::MoveTimeline { id, to }));
                }
            }
            Run::AddTrack(kind) => self.act(Action::AddTrack(kind)),
            Run::AddNote => {
                let track = self.timeline.borrow().selected_notes();
                self.act(Action::AddNote {
                    track,
                    at: self.playhead_offset(),
                });
            }
            Run::RenameTrack => {
                if let Some((_, track)) = self.menu_track() {
                    self.act(Action::RenameTrack(track));
                }
            }
            Run::MuteTrack => {
                if let Some((_, track)) = self.menu_track() {
                    self.edit(Request::ToggleMute { track });
                }
            }
            Run::MoveTrack(down) => {
                if let Some((at, id)) = self.menu_track()
                    && let Some(to) = at.checked_add_signed(if down { 1 } else { -1 })
                {
                    self.edit(Request::MoveTrack { id, to });
                }
            }
            Run::DeleteTrack => {
                if let Some((_, id)) = self.menu_track() {
                    self.edit(Request::RemoveTrack { id });
                }
            }
            Run::AddMarker => self.act(Action::AddMarker(self.playhead_offset())),
            Run::AddRegion => {
                let label = self.say("marks.region.label");
                let request = self.timeline.borrow().region_request(&label);
                match request {
                    Some(request) => self.edit(request),
                    None => self.tell("marks.region.needSelection"),
                }
            }
            Run::StepMarker(forward) => self.step_marker(forward),
            Run::ToggleInspector => {
                let data = self.window.global::<crate::TimelineData>();
                data.set_inspector_open(!data.get_inspector_open());
                self.refresh();
            }
            Run::Setlists => self.window.global::<crate::ShowData>().invoke_manage(),
            Run::CheckShow => self.window.global::<crate::ShowData>().invoke_check(),
            Run::Delete => {
                let request = {
                    let mut view = self.timeline.borrow_mut();
                    view.delete_mark_request()
                        .or_else(|| view.delete_point_request())
                        .or_else(|| view.delete_request())
                };
                if let Some(request) = request {
                    self.edit(request);
                }
            }
            Run::Split => {
                let request = self.timeline.borrow().split_request();
                match request {
                    Ok(request) => self.edit(request),
                    Err(key) => self.tell(key),
                }
            }
            Run::ToggleSnap => {
                self.timeline.borrow_mut().toggle_snap(&self.window);
                self.after_edit_state();
            }
            Run::SnapSource(which) => {
                self.timeline.borrow_mut().toggle_source(which);
                self.after_edit_state();
            }
            Run::Ripple(mode) => {
                let ripple = match mode {
                    0 => xhape_project::Ripple::Off,
                    1 => xhape_project::Ripple::Track,
                    _ => xhape_project::Ripple::All,
                };
                self.timeline.borrow_mut().set_ripple(&self.window, ripple);
                self.after_edit_state();
            }
            Run::GridStep(index) => {
                self.timeline.borrow_mut().set_grid_step(index);
                self.after_edit_state();
            }
            Run::CycleRipple => {
                self.timeline.borrow_mut().cycle_ripple(&self.window);
                self.after_edit_state();
            }
            Run::ZoomIn => self.timeline.borrow_mut().zoom_in(&self.window),
            Run::ZoomOut => self.timeline.borrow_mut().zoom_out(&self.window),
            Run::ZoomFit => self.timeline.borrow_mut().fit(&self.window),
            Run::Follow => {
                let mut view = self.timeline.borrow_mut();
                let on = !view.follow();
                view.set_follow(&self.window, on);
                drop(view);
                self.refresh();
            }
            Run::LtcWav => self
                .window
                .global::<crate::LtcExport>()
                .invoke_open(xhape_engine::ltc_wav::MAX_PRE_ROLL_SECONDS as i32),
            Run::Sheet(all) => self.export_sheet(all),
            Run::Media => self
                .window
                .global::<crate::MediaData>()
                .invoke_request("list".into(), Default::default()),
            Run::About => self.with_shell(|shell| shell.show_about()),
            Run::ImportFiles(video) => {
                if !self.can_import() {
                    return;
                }
                let dialog = rfd::FileDialog::new();
                let dialog = if video {
                    dialog.add_filter(
                        self.say("menu.video"),
                        &["mp4", "mov", "mkv", "webm", "avi"],
                    )
                } else {
                    dialog.add_filter(
                        self.say("menu.audio"),
                        &["wav", "mp3", "ogg", "aiff", "flac", "m4a"],
                    )
                };
                self.background(
                    |_| dialog.pick_files(),
                    |editor, paths| {
                        if let Some(paths) = paths.filter(|_| editor.can_import()) {
                            let track =
                                editor.timeline.borrow().selected_track().map(str::to_owned);
                            editor.import_files(paths, track, editor.playhead_offset());
                        }
                    },
                );
            }
            Run::Preferences => self.with_shell(|shell| shell.preferences(Page::Project)),
            Run::OpenDocs => links::open("docs", ""),
            Run::ReportIssue => links::open("issues", ""),
            Run::OpenLogs => self.background(
                |app| app.diagnostics_log_dir().map_err(|err| err.to_string()),
                |_, dir| match dir {
                    Ok(dir) => {
                        if let Err(err) = open::that_detached(&dir) {
                            log::warn!("the log folder did not open: {err}");
                        }
                    }
                    Err(err) => log::warn!("the log folder is not there: {err}"),
                },
            ),
            Run::ExportDiagnostics => self.background(
                |app| {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("Zip", &["zip"])
                        .set_file_name("xhape-diagnostics.zip")
                        .save_file()
                    else {
                        return Ok(());
                    };
                    app.diagnostics_export(&path).map_err(|err| err.to_string())
                },
                |_, done| {
                    if let Err(err) = done {
                        log::warn!("the diagnostics were not exported: {err}");
                    }
                },
            ),
            // The VJ screen's own rows: its window answers them, this one has no such screen.
            Run::NewVj
            | Run::NewCue
            | Run::NewFromTemplate(_)
            | Run::MapMode
            | Run::MapImport
            | Run::ControllerPreset(_)
            | Run::MapExport
            | Run::ImportMedia
            | Run::ImportSequence
            | Run::SaveTemplate
            | Run::ManageTemplates
            | Run::Panel(_)
            | Run::NewMonitor(_)
            | Run::Layout(_)
            | Run::LayoutDelete(_)
            | Run::LayoutRename(_)
            | Run::LayoutSave
            | Run::LayoutReset
            | Run::StopAll
            | Run::ClockToggle
            | Run::ClockStop
            | Run::Crossfader(_)
            | Run::AddDeck
            | Run::AddColumn
            | Run::DeckStep(_)
            | Run::GoToDeck(_)
            | Run::AddLayer(_)
            | Run::LayerKey(_)
            | Run::LayerSide(_)
            | Run::Composition
            | Run::LayerEject
            | Run::LayerGroup(_)
            | Run::LayerMove(_)
            | Run::RemoveLayer
            | Run::RemoveDeck
            | Run::RemoveDeckAt(_)
            | Run::OpenGraph
            | Run::OutputPresetImport
            | Run::OutputPresetExport
            | Run::DisableOutput
            | Run::TestCard
            | Run::Snapshot
            | Run::Record
            | Run::LaunchClip
            | Run::DuplicateClip
            | Run::LockEditing
            | Run::ClearClip
            | Run::Context(_) => {}
        }
    }
}
