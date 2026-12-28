//! The shortcuts and the menu entries, and what each one runs.

use super::*;
use crate::preferences::Page;

impl VjEditor {
    pub(super) fn key(self: &Rc<Self>, text: &str, mods: [bool; 4], repeat: bool) -> bool {
        if !self.accepts_project_input() {
            return true;
        }
        if self.window.global::<crate::AboutState>().get_visible() {
            return true;
        }
        if self.map_key(text, mods, repeat) {
            return true;
        }
        let [ctrl, alt, shift, meta] = mods;
        let Some(combo) = editor::combo_of(text, ctrl, alt, shift, meta) else {
            return false;
        };
        // A VJ show has no timeline: only the keys of the files and of the history mean something here.
        let run = {
            let state = self.state.borrow();
            state
                .keys
                .find(&combo)
                .and_then(|binding| match binding.action.as_str() {
                    "new" => Some(Run::NewVj),
                    action @ ("open" | "save" | "saveAs" | "undo" | "redo" | "setup") => {
                        Run::of_action(action)
                    }
                    "mapKeys" | "mapMidi" | "mapOsc" | "mapDmx" => Some(Run::MapMode),
                    "composition" => Some(Run::Composition),
                    "newDeck" => Some(Run::AddDeck),
                    "newColumn" => Some(Run::AddColumn),
                    "newLayer" => Some(Run::AddLayer(false)),
                    "newGroup" => Some(Run::LayerGroup(editor::GROUP_NEW)),
                    "copyClip" => Some(Run::CopyClip),
                    "cutClip" => Some(Run::CutClip),
                    "pasteClip" => Some(Run::PasteClip),
                    "clearClip" => Some(Run::ClearClip),
                    "disableOutput" => Some(Run::DisableOutput),
                    "testCard" => Some(Run::TestCard),
                    "snapshot" => Some(Run::Snapshot),
                    "output" => Some(Run::AdvancedOutput),
                    action => output::display_of_action(action)
                        .and_then(|n| u8::try_from(n).ok())
                        .map(Run::Fullscreen),
                })
        };
        // A name typed in place keeps its own copy, paste and delete.
        let data = self.data();
        let typing = [
            data.get_renaming_cell(),
            data.get_renaming_column(),
            data.get_renaming_layer(),
            data.get_renaming_deck(),
        ]
        .iter()
        .any(|at| *at >= 0);
        if typing
            && matches!(
                run,
                Some(Run::CopyClip | Run::CutClip | Run::PasteClip | Run::ClearClip)
            )
        {
            return false;
        }
        match run {
            // A key held down does its thing once: not a layer, or a blackout, on every repeat.
            Some(run) => {
                if !repeat || matches!(run, Run::Undo | Run::Redo) {
                    self.run(run);
                }
                true
            }
            None => false,
        }
    }

    pub(super) fn run(self: &Rc<Self>, run: Run) {
        match run {
            Run::NewVj => self.guard(Then::New),
            Run::NewCue => self.guard(Then::NewCue),
            Run::NewFromTemplate(at) => self.guard(Then::Template(usize::from(at))),
            Run::Open => self.guard(Then::Open),
            Run::MapMode => self.map_toggle(),
            Run::MapImport => self.import_mappings(),
            Run::ControllerPreset(controller) => self.controller_preset(controller),
            Run::MapExport => self.export_mappings(),
            Run::Save => self.save(false, None),
            Run::SaveAs => self.save(true, None),
            Run::Close => self.guard(Then::Leave),
            Run::Undo => self.step_history(true),
            Run::Redo => self.step_history(false),
            Run::StopAll => self.play_answer(|app| app.vj_stop(None)),
            Run::ClockToggle => {
                if self.playing() {
                    self.send(Command::Pause);
                } else {
                    self.play();
                }
            }
            Run::ClockStop => self.stop(),
            Run::Crossfader(side) => {
                let position = f32::from(side) / 2.0;
                self.play_answer(|app| app.vj_crossfader(position));
            }
            Run::AddDeck => self.edit(VjOp::AddDeck),
            Run::AddColumn => self.edit(VjOp::AddColumn),
            Run::DeckStep(step) => self.step_deck(i64::from(step)),
            Run::GoToDeck(at) => {
                if let Some(id) = self.deck_id(i32::from(at)) {
                    self.edit(VjOp::SelectDeck { deck: id });
                }
            }
            Run::AddLayer(global) => self.edit(VjOp::AddLayer { global }),
            Run::LayerKey(key) => {
                let toggle = [Toggle::Bypass, Toggle::Solo, Toggle::Fold][usize::from(key.min(2))];
                let op = self.selected_layer(|layer| grid::toggle(layer, toggle));
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::LayerSide(side) => {
                let side = match side {
                    1 => Some(Side::A),
                    2 => Some(Side::B),
                    _ => None,
                };
                let op = self.selected_layer(|layer| VjOp::LayerCrossfade {
                    layer: layer.id.clone(),
                    side,
                });
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::LayerEject => {
                let id = self.state.borrow().selected.clone();
                if let Some(id) = id {
                    self.play_answer(|app| app.vj_stop(Some(&id)));
                }
            }
            Run::Composition => self.show_inspector(Tab::Composition, true),
            Run::LayerGroup(index) => {
                let id = self.selected_layer(|layer| layer.id.clone());
                if let Some(id) = id {
                    self.layer_group_row(id, index);
                }
            }
            Run::LayerMove(step) => {
                let op = self
                    .selected_layer(|layer| layer.id.clone())
                    .and_then(|id| {
                        let at = self
                            .state
                            .borrow()
                            .document
                            .project()
                            .vj
                            .layers
                            .iter()
                            .position(|layer| layer.id == id)?;
                        let to = usize::try_from(i64::try_from(at).ok()? + i64::from(step)).ok()?;
                        Some(VjOp::MoveLayer { layer: id, to })
                    });
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::RemoveLayer => {
                let id = self.state.borrow().selected.clone();
                if let Some(id) = id {
                    self.edit(VjOp::RemoveLayer { layer: id });
                }
            }
            Run::RemoveDeck => {
                let deck = self.state.borrow().document.project().vj.deck.clone();
                self.edit(VjOp::RemoveDeck { deck });
            }
            Run::RemoveDeckAt(at) => {
                if let Some(id) = self.deck_id(i32::from(at)) {
                    self.edit(VjOp::RemoveDeck { deck: id });
                }
            }
            Run::CopyClip => {
                self.copy_clips();
            }
            Run::CutClip => {
                if self.copy_clips() {
                    self.run(Run::ClearClip);
                }
            }
            Run::ClearClip => {
                let clips = self.selected_clips();
                self.edit_all(clips.iter().map(|id| cells::remove(id)).collect());
            }
            Run::PasteClip => {
                let op = {
                    let state = self.state.borrow();
                    let target = state.selection.target(&state.document.project().vj);
                    target
                        .filter(|_| !state.clipboard.is_empty())
                        .map(|(layer, column)| cells::paste(&state.clipboard, &layer, &column))
                };
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::DuplicateClip => {
                let clips = self.selected_clips().into_iter();
                self.edit_all(clips.map(|clip| VjOp::DuplicateClip { clip }).collect());
            }
            Run::LockEditing => self.set_locked(!self.data().get_locked()),
            Run::LaunchClip => {
                if let Some(clip) = self.selected_clip() {
                    self.play_answer(|app| app.vj_launch(&clip.id));
                }
            }
            Run::Deselect => {
                self.state.borrow_mut().selection = Selection::default();
                self.refresh();
            }
            Run::OpenGraph => self.with_shell(|shell| shell.open_graph()),
            Run::Media => self
                .window
                .global::<crate::MediaData>()
                .invoke_request("list".into(), Default::default()),
            Run::About => self.with_shell(|shell| shell.show_about()),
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
            Run::ImportMedia => self.import_media(),
            Run::ImportSequence => self.import_sequence(),
            Run::OutputPresetImport
            | Run::OutputPresetExport
            | Run::DisableOutput
            | Run::TestCard
            | Run::Snapshot
            | Run::Fullscreen(_)
            | Run::Windowed(_)
            | Run::Record => self.output_menu(run),
            Run::AdvancedOutput => self.open_advanced(),
            Run::Panel(_)
            | Run::NewMonitor(_)
            | Run::Layout(_)
            | Run::LayoutDelete(_)
            | Run::LayoutRename(_)
            | Run::LayoutSave
            | Run::LayoutReset => self.dock_menu(run),
            Run::SaveTemplate => self.save_template(),
            Run::ManageTemplates => self.manage_templates(),
            Run::Context(index) => {
                let context = self.state.borrow().context;
                self.context_row(context, index);
            }
            // The rows of the cue editor's timeline mean nothing on this screen.
            Run::New
            | Run::ImportFiles(_)
            | Run::Sheet(_)
            | Run::LtcWav
            | Run::PlayPause
            | Run::Stop
            | Run::FrameBack
            | Run::FrameForward
            | Run::SecondBack
            | Run::SecondForward
            | Run::ViewEdit
            | Run::ViewLive
            | Run::Panic
            | Run::SelectAll
            | Run::StepItem(_)
            | Run::StepTrack(_)
            | Run::Delete
            | Run::Split
            | Run::ToggleSnap
            | Run::SnapSource(_)
            | Run::Ripple(_)
            | Run::CycleRipple
            | Run::GridStep(_)
            | Run::ZoomIn
            | Run::ZoomOut
            | Run::ZoomFit
            | Run::Follow
            | Run::Rail(_)
            | Run::Normalise
            | Run::GoToTimeline(_)
            | Run::StepTimeline(_)
            | Run::AddTimeline
            | Run::RenameTimeline
            | Run::DeleteTimeline
            | Run::MoveTimeline(_)
            | Run::AddTrack(_)
            | Run::AddNote
            | Run::RenameTrack
            | Run::MuteTrack
            | Run::MoveTrack(_)
            | Run::DeleteTrack
            | Run::AddMarker
            | Run::AddRegion
            | Run::StepMarker(_)
            | Run::ToggleInspector
            | Run::Setlists
            | Run::CheckShow => {}
        }
    }
}
