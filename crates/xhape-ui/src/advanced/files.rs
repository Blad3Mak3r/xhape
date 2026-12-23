//! The files of the Advanced Output window: the whole video output as a preset, and the slices of a
//! screen as an SVG drawing. The backend reads and writes them (`xhape_app::video`); this asks for the
//! file, asks before replacing, and says how it went.

use std::rc::Rc;

use xhape_app::vj_view::output;

use super::{AdvancedOutput, Host};

/// What the buttons of the window ask for.
#[derive(Clone, Copy)]
enum File {
    PresetSave,
    PresetLoad,
    SvgExport,
    SvgImport,
}

impl<E: Host> AdvancedOutput<E> {
    pub(super) fn install_files(self: &Rc<Self>) {
        self.on(
            |d, f| d.on_file_asked(f),
            |ao, which| {
                let file = match which {
                    0 => File::PresetSave,
                    1 => File::PresetLoad,
                    2 => File::SvgExport,
                    _ => File::SvgImport,
                };
                ao.ask_file(file);
            },
        );
    }

    fn ask_file(self: &Rc<Self>, file: File) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        match file {
            File::PresetSave | File::SvgExport => {}
            File::PresetLoad | File::SvgImport => {
                if !editor.accepts_project_input() {
                    return;
                }
            }
        }
        let screen = self.current_screen();
        let say = self.words().0;
        let project = editor.project().clone();
        let message = |key: &str| say(key);
        match file {
            File::PresetSave => {
                let format = message("setup.video.presetFormat");
                let done = message("setup.video.presetExported");
                editor.background(
                    move |_| {
                        let path = rfd::FileDialog::new()
                            .add_filter(format, &[output::PRESET_EXTENSION])
                            .set_file_name(output::preset_file_name(&project.name))
                            .save_file()?;
                        Some(
                            xhape_app::video::files::video_output_preset_export(&project, &path)
                                .map_err(|err| err.to_string())
                                .map(|()| done),
                        )
                    },
                    |editor, answer| Self::finish(editor, answer),
                );
            }
            File::PresetLoad => {
                let format = message("setup.video.presetFormat");
                let ask = message("setup.video.presetReplace");
                let apply = message("setup.video.presetApply");
                let cancel = message("dialog.cancel");
                let title = message("setup.video.presetImport");
                let done = message("setup.video.presetImported");
                editor.background(
                    move |app| {
                        let path = rfd::FileDialog::new()
                            .add_filter(format, &[output::PRESET_EXTENSION])
                            .pick_file()?;
                        confirmed(&title, &ask, &apply, &cancel)
                            .then(|| app.video_output_preset_import(project, &path))
                    },
                    move |editor, answer| Self::apply_file(editor, answer, done),
                );
            }
            File::SvgExport => {
                let Some(screen) = screen else { return };
                let format = message("vj.ao.svgFormat");
                let done = message("vj.ao.svgExported");
                editor.background(
                    move |_| {
                        let path = rfd::FileDialog::new()
                            .add_filter(format, &["svg"])
                            .set_file_name(format!("{}.svg", project.name))
                            .save_file()?;
                        Some(
                            xhape_app::video::slices_svg::video_slices_svg_export(
                                &project, &screen, &path,
                            )
                            .map_err(|err| err.to_string())
                            .map(|()| done),
                        )
                    },
                    |editor, answer| Self::finish(editor, answer),
                );
            }
            File::SvgImport => {
                let Some(screen) = screen else { return };
                let format = message("vj.ao.svgFormat");
                let ask = message("vj.ao.svgReplace");
                let apply = message("vj.ao.svgApply");
                let cancel = message("dialog.cancel");
                let title = message("vj.ao.svgImportTitle");
                let done = message("vj.ao.svgImported");
                editor.background(
                    move |app| {
                        let path = rfd::FileDialog::new()
                            .add_filter(format, &["svg"])
                            .pick_file()?;
                        confirmed(&title, &ask, &apply, &cancel)
                            .then(|| app.video_slices_svg_import(project, &screen, &path))
                    },
                    move |editor, answer| Self::apply_file(editor, answer, done),
                );
            }
        }
    }

    /// Shows how a file written went: the words of success, or why not.
    fn finish(editor: &Rc<E>, answer: Option<Result<String, String>>) {
        let Some(answer) = answer else { return };
        let ao = editor.slot().borrow().clone();
        let Some(ao) = ao else { return };
        ao.inner.borrow_mut().message = match answer {
            Ok(done) => done,
            Err(err) => {
                log::warn!("the file was not written: {err}");
                ao.told(&err)
            }
        };
        ao.draw();
    }

    /// Takes the show a file made as one edit, and says how it went.
    fn apply_file(
        editor: &Rc<E>,
        answer: Option<xhape_project::Result<xhape_project::ProjectState>>,
        done: String,
    ) {
        let Some(answer) = answer else { return };
        let ao = editor.slot().borrow().clone();
        let Some(ao) = ao else { return };
        let result = editor.apply_mapping(answer);
        ao.inner.borrow_mut().message = match result {
            Ok(()) => done,
            Err(err) => {
                log::warn!("the file was not applied: {err}");
                ao.told(&err)
            }
        };
        ao.draw();
    }
}

/// Asks whether to go on, with the words of the buttons.
fn confirmed(title: &str, ask: &str, apply: &str, cancel: &str) -> bool {
    matches!(
        rfd::MessageDialog::new()
            .set_title(title)
            .set_description(ask)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                apply.to_owned(),
                cancel.to_owned()
            ))
            .show(),
        rfd::MessageDialogResult::Custom(_) | rfd::MessageDialogResult::Ok
    )
}
