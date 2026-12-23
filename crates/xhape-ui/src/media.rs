//! The two editors share a media list and the same project operations.
use crate::{MediaData, MediaRow};
use slint::ModelRc;
use xhape_app::App;
use xhape_project::{
    Project, ProjectState,
    media::{MediaList, MediaState},
};

pub fn run(
    app: &App,
    project: Project,
    op: &str,
    id: &str,
) -> Result<(MediaList, Option<ProjectState>), String> {
    let picker = rfd::FileDialog::new();
    if op != "list" {
        app.project_ensure_editable().map_err(|e| e.to_string())?;
    }
    let changed = match op {
        "collect" => Some(app.media_collect(project.clone()).map(|r| r.state)),
        "search" => picker.pick_folder().map(|path| {
            app.media_search_folder(project.clone(), &path)
                .map(|r| r.state)
        }),
        "relink" => picker.pick_file().map(|path| {
            app.media_relink(project.clone(), id, &path)
                .map(|r| r.state)
        }),
        _ => None,
    }
    .transpose()
    .map_err(|e| e.to_string())?;
    let list = app.media_list(changed.as_ref().map_or(&project, |s| &s.project));
    Ok((list, changed))
}

pub fn draw(panel: MediaData<'_>, list: MediaList) {
    let rows = list
        .items
        .into_iter()
        .map(|m| MediaRow {
            id: m.id.into(),
            name: m.name.into(),
            path: m.path.unwrap_or_default().into(),
            offline: m.state == MediaState::Offline,
            embedded: m.state == MediaState::Embedded,
        })
        .collect::<Vec<_>>();
    panel.set_rows(ModelRc::from(rows.as_slice()));
}

pub fn progress(panel: MediaData<'_>, percent: i32) {
    if panel.get_busy() {
        panel.set_percent(percent);
    }
}

// Each editor owns its background work queue and undo history.
macro_rules! wire {
    ($owner:expr) => {{
        let weak = Rc::downgrade($owner);
        $owner
            .window
            .global::<crate::MediaData>()
            .on_request(move |op, id| {
                let Some(editor) = weak.upgrade() else { return };
                let panel = editor.window.global::<crate::MediaData>();
                if panel.get_busy() {
                    return;
                }
                panel.set_visible(true);
                panel.set_busy(true);
                panel.set_error(Default::default());
                let project = editor.state.borrow().document.project().clone();
                let original = project.clone();
                editor.background(
                    move |app| crate::media::run(app, project, &op, &id),
                    move |editor, result| {
                        let panel = editor.window.global::<crate::MediaData>();
                        panel.set_busy(false);
                        panel.set_percent(-1);
                        match result {
                            Ok((list, changed)) => {
                                if editor.state.borrow().document.project() != &original {
                                    panel.invoke_request("list".into(), Default::default());
                                    return;
                                }
                                if let Some(state) = changed {
                                    editor.media_changed(state);
                                }
                                crate::media::draw(panel, list);
                            }
                            Err(err) => panel.set_error(editor.told(&err).into()),
                        }
                    },
                );
            });
    }};
}
pub(crate) use wire;
