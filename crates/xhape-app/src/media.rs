//! The project's media: which files it links, which are offline, and how to find, relink or gather
//! them. The logic is in `xhape_project::media`; these only wire it to the session.

use std::path::Path;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use serde::Serialize;
use xhape_project::media::MediaList;
use xhape_project::{Project, ProjectState, Result};

use crate::{App, Event};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// A project changed by finding media, and how many it found.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Relinked {
    pub state: ProjectState,
    pub found: usize,
    /// Media still offline.
    pub missing: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collected {
    pub state: ProjectState,
    pub copied: usize,
    /// Offline media, which had nothing to copy.
    pub skipped: usize,
}

impl App {
    /// The project's media and which of it is offline. It looks at the files, so it is asked again
    /// when the project changes and when the window gets the focus back.
    pub fn media_list(&self, project: &Project) -> MediaList {
        xhape_project::media::list(project)
    }

    /// Links the media `id` to the file at `path`, and the other offline media found by name
    /// beside it. What was learned of the media while it was offline is forgotten.
    pub fn media_relink(&self, project: Project, id: &str, path: &Path) -> Result<Relinked> {
        log::info!("relinking media to {}", path.display());
        let before = project.clone();
        let mut relinked = self.run(|s| {
            s.update(project)?;
            let (state, found) = s.media_relink(id, path)?;
            let missing = xhape_project::media::offline_ids(&state.project).len();
            Ok(Relinked {
                state,
                found,
                missing,
            })
        })?;
        self.video_forget_thumbnails(&before, &relinked.state.project);
        self.video_media_changed();
        if let Some(project) = self.settle_fades() {
            relinked.state.project = project;
        }
        Ok(relinked)
    }

    /// Looks for the offline media by file name in `folder` and under it.
    pub fn media_search_folder(&self, project: Project, folder: &Path) -> Result<Relinked> {
        log::info!("searching {} for media", folder.display());
        let before = project.clone();
        let mut relinked = self.run(|s| {
            s.update(project)?;
            let (state, found, missing) = s.media_search(folder)?;
            Ok(Relinked {
                state,
                found,
                missing,
            })
        })?;
        self.video_forget_thumbnails(&before, &relinked.state.project);
        self.video_media_changed();
        if let Some(project) = self.settle_fades() {
            relinked.state.project = project;
        }
        Ok(relinked)
    }

    /// Copies the project's linked media, and takes the embedded media out of the archive, into the
    /// folder `<project> Media` beside the project file, and links it there. The copy runs without
    /// the session locked, and reports its progress as [`Event::MediaCollectProgress`].
    pub fn media_collect(&self, project: Project) -> Result<Collected> {
        let before = project.clone();
        let collected = (|| {
            let plan = {
                let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
                s.update(project)?;
                s.media_collect_plan()?
            };
            log::info!(
                "collecting {} media files into {}",
                plan.jobs.len(),
                plan.folder.display()
            );
            let total_bytes = plan.total_bytes();
            let mut last = Instant::now();
            let placed = plan.run(|done_bytes| {
                if last.elapsed() >= Duration::from_millis(100) || done_bytes >= total_bytes {
                    last = Instant::now();
                    self.events
                        .emit(Event::MediaCollectProgress(CollectProgress {
                            done_bytes,
                            total_bytes,
                        }));
                }
            })?;
            let state = self
                .session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .media_collect_apply(&placed)?;
            Ok(Collected {
                state,
                copied: placed.len(),
                skipped: plan.skipped,
            })
        })();
        match &collected {
            Ok(done) => self.video_forget_thumbnails(&before, &done.state.project),
            Err(err) => log::warn!("media was not collected: {err}"),
        }
        self.video_media_changed();
        collected
    }
}
