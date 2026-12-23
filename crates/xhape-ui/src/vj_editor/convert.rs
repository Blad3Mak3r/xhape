//! The window that converts the videos of a VJ show to HAP. The clip panel offers it when a clip plays backwards or
//! fast over a video that decodes forward only; it lists those videos, writes a HAP copy beside the one chosen
//! (`App::video_convert_hap`) and puts the copy in every clip that showed the video (`App::project_replace_video`),
//! as one step of undo. The show cannot be edited meanwhile: the window is modal.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use xhape_app::video::ConvertProgress;

use super::VjEditor;
use crate::converter::{HEIGHTS, bytes_text, size_entries};
use crate::{ConvertData, ConvertRow};

/// What the window knows between two drawings.
#[derive(Default)]
pub(super) struct Window {
    open: bool,
    /// The video the clip panel was opened from.
    focus: Option<String>,
    running: Option<Running>,
    error: Option<String>,
    /// The videos converted since the window opened, which no longer need a copy.
    done: HashSet<String>,
    /// The size picked, an index of [`HEIGHTS`].
    size: usize,
}

struct Running {
    asset: String,
    name: String,
    percent: i32,
    cancelled: bool,
}

impl VjEditor {
    fn on_convert<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&ConvertData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<ConvertData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    pub(super) fn wire_convert(self: &Rc<Self>) {
        self.on_convert(|d, f| d.on_convert(f), |e, at| e.start_convert(at));
        self.on_convert(
            |d, f| d.on_size_picked(f),
            |e, at| {
                e.convert.borrow_mut().size = usize::try_from(at).unwrap_or(0);
                e.sync_convert();
            },
        );
        self.on_convert(
            |d, f| d.on_stopped(move || f(())),
            |e, ()| {
                if let Some(run) = e.convert.borrow_mut().running.as_mut() {
                    run.cancelled = true;
                    xhape_app::video::files::video_convert_cancel();
                }
            },
        );
        self.on_convert(
            |d, f| d.on_closed(move || f(())),
            |e, ()| {
                if e.convert.borrow().running.is_none() {
                    *e.convert.borrow_mut() = Window::default();
                    e.sync_convert();
                }
            },
        );
    }

    /// Opens the window, with `focus` marked as the video the clip panel came from.
    pub(super) fn open_convert(self: &Rc<Self>, focus: Option<String>) {
        *self.convert.borrow_mut() = Window {
            open: true,
            focus,
            ..Window::default()
        };
        self.sync_convert();
    }

    /// The videos still to convert, in the order of the show.
    fn convertible(&self) -> Vec<(String, String, String)> {
        let project = self.state.borrow().document.project().clone();
        let heavy = self.heavy_videos(&project);
        let probes = self.app.video_probes();
        let size = self.convert.borrow().size;
        let done = &self.convert.borrow().done;
        project
            .videos
            .iter()
            .filter(|video| heavy.contains(&video.id) && !done.contains(&video.id))
            .map(|video| {
                let height = HEIGHTS.get(size).copied().flatten();
                let detail = probes.probed(&video.id).map_or_else(String::new, |probe| {
                    let bytes = xhape_app::video::files::hap_bytes(
                        probe.width,
                        probe.height,
                        probe.frames,
                        height,
                    );
                    format!(
                        "{} {}×{} · {}",
                        probe.codec,
                        probe.width,
                        probe.height,
                        self.say1("convert.estimate", &bytes_text(bytes))
                    )
                });
                (video.id.clone(), video.name.clone(), detail)
            })
            .collect()
    }

    fn start_convert(self: &Rc<Self>, at: i32) {
        let Some((id, name, _)) = usize::try_from(at)
            .ok()
            .and_then(|at| self.convertible().into_iter().nth(at))
        else {
            return;
        };
        if self.convert.borrow().running.is_some() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let Some(asset) = project.videos.iter().find(|v| v.id == id).cloned() else {
            return;
        };
        let height = HEIGHTS.get(self.convert.borrow().size).copied().flatten();
        {
            let mut window = self.convert.borrow_mut();
            window.error = None;
            window.running = Some(Running {
                asset: id.clone(),
                name: name.clone(),
                percent: 0,
                cancelled: false,
            });
        }
        self.sync_convert();
        self.background(
            move |app| {
                let path = app
                    .video_convert_hap(&asset, height)
                    .map_err(|e| e.to_string())?;
                app.project_replace_video(project, &asset.id, &path)
                    .map_err(|e| e.to_string())
            },
            move |editor, done| {
                let cancelled = editor
                    .convert
                    .borrow_mut()
                    .running
                    .take()
                    .is_some_and(|run| run.cancelled);
                match done {
                    Ok(state) => {
                        editor.convert.borrow_mut().done.insert(id);
                        editor.media_changed(state);
                        editor.load_media();
                        editor
                            .data()
                            .set_message(editor.say1("status.convertedHap", &name).into());
                    }
                    Err(_) if cancelled => editor
                        .data()
                        .set_message(editor.say1("status.convertCancelled", &name).into()),
                    Err(err) => {
                        log::warn!("video {name} was not converted: {err}");
                        let shown = if err.starts_with("media.error.") {
                            editor.say(&err)
                        } else {
                            err
                        };
                        editor.convert.borrow_mut().error = Some(shown);
                    }
                }
                editor.sync_convert();
            },
        );
    }

    /// Writes the image sequence `picture` is one of as a HAP video, with the window showing how far it is and letting
    /// it be stopped, and adds the video to the media of the show.
    pub(super) fn convert_sequence(self: &Rc<Self>, picture: PathBuf) {
        if self.convert.borrow().running.is_some() {
            return;
        }
        let name = picture
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.open_convert(None);
        self.convert.borrow_mut().running = Some(Running {
            asset: picture.to_string_lossy().into_owned(),
            name: name.clone(),
            percent: 0,
            cancelled: false,
        });
        self.sync_convert();
        let rate = self.rate();
        self.background(
            move |app| {
                app.video_convert_sequence(&picture, rate)
                    .map_err(|err| err.to_string())
            },
            move |editor, done| {
                let cancelled = editor
                    .convert
                    .borrow_mut()
                    .running
                    .take()
                    .is_some_and(|run| run.cancelled);
                match done {
                    Ok(video) => {
                        editor.convert.borrow_mut().open = false;
                        editor.add_media(&[video]);
                    }
                    Err(_) if cancelled => {
                        editor.convert.borrow_mut().open = false;
                        editor
                            .data()
                            .set_message(editor.say1("status.convertCancelled", &name).into());
                    }
                    Err(err) => {
                        log::warn!("the image sequence of {name} was not imported: {err}");
                        let shown = if err.starts_with("media.error.") {
                            editor.say(&err)
                        } else {
                            err
                        };
                        editor.convert.borrow_mut().error = Some(shown);
                    }
                }
                editor.sync_convert();
            },
        );
    }

    /// How far the conversion has got.
    pub(crate) fn convert_progress(&self, progress: &ConvertProgress) {
        let percent = i32::try_from(progress.done * 100 / progress.total.max(1)).unwrap_or(100);
        let mut window = self.convert.borrow_mut();
        let Some(run) = window
            .running
            .as_mut()
            .filter(|run| run.asset == progress.asset)
        else {
            return;
        };
        run.percent = percent;
        drop(window);
        self.window.global::<ConvertData>().set_percent(percent);
    }

    /// Writes the window, or takes it away.
    pub(super) fn sync_convert(&self) {
        let data = self.window.global::<ConvertData>();
        if !self.convert.borrow().open {
            data.set_asking(false);
            return;
        }
        let focus = self.convert.borrow().focus.clone();
        let project = self.state.borrow().document.project().clone();
        let heavy = self.heavy_videos(&project);
        let ids: Vec<String> = project
            .videos
            .iter()
            .filter(|v| heavy.contains(&v.id) && !self.convert.borrow().done.contains(&v.id))
            .map(|v| v.id.clone())
            .collect();
        let rows: Vec<ConvertRow> = self
            .convertible()
            .into_iter()
            .zip(&ids)
            .map(|((id, name, detail), _)| ConvertRow {
                focus: focus.as_deref() == Some(id.as_str()),
                name: name.into(),
                detail: detail.into(),
            })
            .collect();
        data.set_title(self.say("vj.convert.title").into());
        data.set_body(self.say("vj.convert.body").into());
        data.set_none(self.say("vj.convert.none").into());
        data.set_size_label(self.say("convert.size").into());
        data.set_sizes(size_entries(self.say("convert.original")));
        data.set_size(i32::try_from(self.convert.borrow().size).unwrap_or(0));
        data.set_action(self.say("vj.convert.action").into());
        data.set_close(self.say("dialog.close").into());
        data.set_stop(self.say("dialog.cancel").into());
        data.set_rows(ModelRc::new(VecModel::from(rows)));
        let window = self.convert.borrow();
        match &window.running {
            Some(run) => {
                data.set_running(self.say1("vj.convert.running", &run.name).into());
                data.set_percent(run.percent);
            }
            None => data.set_running("".into()),
        }
        data.set_error(window.error.clone().unwrap_or_default().into());
        data.set_asking(true);
    }
}
