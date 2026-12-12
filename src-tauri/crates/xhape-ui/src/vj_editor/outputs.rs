//! The Output menu and the recording rows of the VJ window (plan item V6a): disabling the output, the test card, a
//! snapshot, the display the output covers, the presets of the video output as files, and starting a recording.
//! The backend does each of them (`App::video_output_*`, `vj_record_*`); this asks for the files, forwards the intent
//! and shows what it answered. What the menus say of the output is `xhape_app::vj_view::output`.

use std::path::PathBuf;
use std::rc::Rc;

use xhape_app::video::Control;
use xhape_app::vj_view::output;
use xhape_project::ProjectState;

use super::VjEditor;
use crate::editor::Run;

impl VjEditor {
    /// Asks, once, whether this FFmpeg writes HAP, which a recording is.
    pub(super) fn check_hap(self: &Rc<Self>) {
        self.background(
            |_| xhape_app::video::files::video_hap_available(),
            |editor, available| {
                editor.state.borrow_mut().hap = Some(available);
                editor.refresh_menus();
            },
        );
    }

    /// A row of the Output menu or the one that records.
    pub(super) fn output_menu(self: &Rc<Self>, run: Run) {
        match run {
            Run::DisableOutput => self.output_toggle(Control::Disable),
            Run::TestCard => self.output_toggle(Control::TestCard),
            Run::Snapshot => self.snapshot(),
            Run::Fullscreen(n) => self.fullscreen((n > 0).then_some(u32::from(n))),
            Run::OutputPresetImport => self.import_output_preset(),
            Run::OutputPresetExport => self.export_output_preset(),
            Run::Record => self.record(),
            _ => {}
        }
    }

    /// Disable output or the test card flips, and the menu follows what the backend answers.
    fn output_toggle(self: &Rc<Self>, control: Control) {
        let answer = self.app.video_output_toggle(control);
        self.state.borrow_mut().output = answer;
        self.refresh_menus();
    }

    /// Covers display `display` (from 1) with the output, or goes back to a window.
    fn fullscreen(self: &Rc<Self>, display: Option<u32>) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.video_output_fullscreen(project, display),
            |editor, answer| editor.apply_output_state(answer, None),
        );
    }

    /// The project the backend answered an output change with, as one step of undo, when the show is still the one.
    fn apply_output_state(
        self: &Rc<Self>,
        answer: xhape_project::Result<ProjectState>,
        said: Option<&str>,
    ) {
        match answer {
            Ok(state) => {
                let same = self.state.borrow().document.project().meta.id == state.project.meta.id;
                if !same {
                    return;
                }
                self.state
                    .borrow_mut()
                    .document
                    .apply(state.project, state.active);
                self.after_edit();
                if let Some(key) = said {
                    self.data().set_message(self.say(key).into());
                }
            }
            Err(err) => {
                log::warn!("the output was not changed: {err}");
                self.data().set_message(err.to_string().into());
            }
        }
    }

    /// Saves the composition as a PNG and, when the preferences say so, adds it to the media of the show.
    fn snapshot(self: &Rc<Self>) {
        self.background(
            |app| {
                let saved = app.video_output_snapshot()?;
                let media = app
                    .preferences_get()
                    .map(|prefs| prefs.snapshot_media)
                    .unwrap_or(false);
                Ok::<_, String>((saved, media))
            },
            |editor, answer| match answer {
                Ok((saved, media)) => {
                    editor.data().set_message(
                        editor
                            .say1("status.snapshotSaved", &output::file_name(&saved.path))
                            .into(),
                    );
                    if media {
                        editor.add_media(&[PathBuf::from(saved.path)]);
                    }
                }
                Err(err) => {
                    log::warn!("the snapshot was not saved: {err}");
                    editor.data().set_message(err.into());
                }
            },
        );
    }

    /// Replaces the video output of the show with a preset from a file, after asking.
    fn import_output_preset(self: &Rc<Self>) {
        let (format, replace, apply, cancel, title) = (
            self.say("setup.video.presetFormat"),
            self.say("setup.video.presetReplace"),
            self.say("setup.video.presetApply"),
            self.say("dialog.cancel"),
            self.say("setup.video.presetImport"),
        );
        self.background(
            move |_| {
                let path = rfd::FileDialog::new()
                    .add_filter(format, &[output::PRESET_EXTENSION])
                    .pick_file()?;
                let sure = rfd::MessageDialog::new()
                    .set_title(title)
                    .set_description(replace)
                    .set_buttons(rfd::MessageButtons::OkCancelCustom(apply, cancel))
                    .show();
                matches!(
                    sure,
                    rfd::MessageDialogResult::Custom(_) | rfd::MessageDialogResult::Ok
                )
                .then_some(path)
            },
            |editor, path| {
                let Some(path) = path else { return };
                let project = editor.state.borrow().document.project().clone();
                let answer = editor.app.video_output_preset_import(project, &path);
                editor.apply_output_state(answer, Some("setup.video.presetImported"));
            },
        );
    }

    /// Saves the video output of the show as a preset file.
    fn export_output_preset(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let format = self.say("setup.video.presetFormat");
        self.background(
            move |_| {
                let path = rfd::FileDialog::new()
                    .add_filter(format, &[output::PRESET_EXTENSION])
                    .set_file_name(output::preset_file_name(&project.name))
                    .save_file()?;
                Some(
                    xhape_app::video::files::video_output_preset_export(&project, &path)
                        .map_err(|err| err.to_string()),
                )
            },
            |editor, done| match done {
                Some(Ok(())) => editor
                    .data()
                    .set_message(editor.say("setup.video.presetExported").into()),
                Some(Err(err)) => {
                    log::warn!("the video output was not exported: {err}");
                    editor.data().set_message(err.into());
                }
                None => {}
            },
        );
    }

    /// Starts recording the composition, or stops (and saves) the one that runs.
    fn record(self: &Rc<Self>) {
        let recording = self
            .state
            .borrow()
            .record
            .as_ref()
            .is_some_and(|record| record.recording);
        if recording {
            if !std::mem::replace(&mut self.state.borrow_mut().stopping_record, true) {
                self.stop_recording();
            }
            return;
        }
        self.background(
            |app| app.vj_record_start(),
            |editor, started| match started {
                Ok(record) => {
                    editor.state.borrow_mut().record = Some(record);
                    editor.refresh();
                }
                Err(err) => {
                    log::warn!("the recording did not start: {err}");
                    editor.data().set_message(err.into());
                }
            },
        );
    }
}
