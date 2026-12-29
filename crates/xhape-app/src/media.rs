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
        self.media_find(project, |project| {
            xhape_project::media::relink(project, id, path)
        })
    }

    /// Looks for the offline media by file name in `folder` and under it.
    pub fn media_search_folder(&self, project: Project, folder: &Path) -> Result<Relinked> {
        log::info!("searching {} for media", folder.display());
        self.media_find(project, |project| {
            xhape_project::media::search_folder(project, folder).map(|(found, _)| found)
        })
    }

    /// Links the media that `find` finds for a copy of `project`, with the session released while it looks at the drives.
    fn media_find(
        &self,
        project: Project,
        find: impl FnOnce(&mut Project) -> Result<usize>,
    ) -> Result<Relinked> {
        let mut linked = project.clone();
        self.run(|s| s.update(project.clone()))?;
        let found =
            find(&mut linked).inspect_err(|err| log::warn!("media was not linked: {err}"))?;
        let missing = xhape_project::media::offline_ids(&linked).len();
        let state = self.run(|s| s.media_links(&linked))?;
        let mut relinked = Relinked {
            state,
            found,
            missing,
        };
        self.video_forget_thumbnails(&project, &relinked.state.project);
        self.video_media_changed();
        if let Some(project) = self.settle_fades() {
            relinked.state.project = project;
        }
        Ok(relinked)
    }

    /// Copies the project's linked media, and takes the embedded media out of the archive, into the
    /// folder `<project> Media` beside the project file, and links it there. Looking and copying run
    /// without the session locked, and reports its progress as [`Event::MediaCollectProgress`].
    pub fn media_collect(&self, project: Project) -> Result<Collected> {
        let before = project.clone();
        let collected = (|| {
            let plan = {
                let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
                s.update(project)?;
                s.media_collect_plan()?
            }()?;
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
