//! What the tests that need a whole app share: one with a VJ show open, on a folder of its own. Its background
//! threads are not started, so nothing plays, listens or joins a network unless the test asks.

use std::path::PathBuf;
use std::sync::Arc;

use tempfile::TempDir;
use xhape_project::vj::DropAt;
use xhape_project::{FrameRate, Project, ProjectMode, VjOp};

use crate::{App, Paths};

/// An app with a new VJ show, and the folder it lives in, which goes when it is dropped.
pub(crate) fn vj_app() -> (TempDir, Arc<App>) {
    let dir = TempDir::new().unwrap();
    let app = Arc::new(App::new(Paths {
        data: dir.path().join("data"),
        logs: dir.path().join("logs"),
        cache: dir.path().join("cache"),
    }));
    app.project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
        .unwrap();
    (dir, app)
}

/// The project the app holds now.
pub(crate) fn project(app: &App) -> Project {
    app.project_document().unwrap().unwrap().project
}

pub(crate) fn edit(app: &App, op: VjOp) {
    app.vj_edit(None, op).unwrap();
}

/// Drops the video `name` of the fixtures on the first layer, and answers the id of its clip.
pub(crate) fn drop_video(app: &App, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../xhape-video/tests/fixtures")
        .join(name);
    let before = project(app);
    let layer = before.vj.layers[0].id.clone();
    app.project_drop_vj(before, &[path], &layer, DropAt::End)
        .unwrap();
    let clips = &project(app).vj.layers[0].clips;
    clips.last().unwrap().id.clone()
}
