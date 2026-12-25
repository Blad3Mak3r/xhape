//! What was copied from a timeline, clips or the curves of one, and pasting it. It lives here, not in the clipboard of the
//! system, and serves the show it was copied from, on timelines with the same frame rate: everything in it counts frames.

use std::sync::{MutexGuard, PoisonError};

use xhape_project::{Copied, CopiedCurves, FrameRate, Project, ProjectError, ProjectState, Result};

use crate::App;

/// Where something was copied: the show that is open and the frame rate of the timeline.
type From = (String, FrameRate);

#[derive(Debug, Default)]
pub(crate) struct Clipboard {
    items: Option<(From, Copied)>,
    curves: Option<(From, CopiedCurves)>,
}

/// What there is to paste in the timeline that is active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pasteable {
    pub items: bool,
    pub curves: bool,
}

fn nothing() -> ProjectError {
    ProjectError::Invalid("there is nothing copied that fits this timeline".into())
}

impl App {
    fn clipboard(&self) -> MutexGuard<'_, Clipboard> {
        self.clipboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The show and the frame rate of the timeline that is active.
    fn here(&self) -> Option<From> {
        let session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let rate = session.active_timecode()?.frame_rate;
        Some((session.document_id()?.to_owned(), rate))
    }

    pub fn timeline_pasteable(&self) -> Pasteable {
        let here = self.here();
        let clipboard = self.clipboard();
        let from = |place: Option<&From>| place.is_some() && place == here.as_ref();
        Pasteable {
            items: from(clipboard.items.as_ref().map(|(from, _)| from)),
            curves: from(clipboard.curves.as_ref().map(|(from, _)| from)),
        }
    }

    /// Copies the items `ids` of the active timeline of `project`. False when there is nothing to copy, which keeps what was
    /// copied before.
    pub fn timeline_copy(&self, project: Project, ids: &[String]) -> Result<bool> {
        let copied = self.run(|s| {
            s.update(project)?;
            s.copy_items(ids)
        })?;
        let (Some(copied), Some(here)) = (copied, self.here()) else {
            return Ok(false);
        };
        self.clipboard().items = Some((here, copied));
        Ok(true)
    }

    /// Copies the curves of the clip `id`, as [`Self::timeline_copy`].
    pub fn timeline_copy_curves(&self, project: Project, id: &str) -> Result<bool> {
        self.run(|s| s.update(project))?;
        let lengths = self.clip_lengths()?;
        let copied = self.run(|s| s.copy_curves(id, &lengths))?;
        let (Some(copied), Some(here)) = (copied, self.here()) else {
            return Ok(false);
        };
        self.clipboard().curves = Some((here, copied));
        Ok(true)
    }

    pub(super) fn paste_items(&self, project: Project, at: u64) -> Result<ProjectState> {
        self.run(|s| s.update(project))?;
        let here = self.here();
        let copied = self.clipboard().items.clone();
        let (_, copied) = copied
            .filter(|(from, _)| here.as_ref() == Some(from))
            .ok_or_else(nothing)?;
        self.run(|s| s.paste_items(&copied, at))
    }

    pub(super) fn paste_curves(&self, project: Project, ids: &[String]) -> Result<ProjectState> {
        self.run(|s| s.update(project))?;
        let here = self.here();
        let copied = self.clipboard().curves.clone();
        let (_, copied) = copied
            .filter(|(from, _)| here.as_ref() == Some(from))
            .ok_or_else(nothing)?;
        let lengths = self.clip_lengths()?;
        self.run(|s| s.paste_curves(ids, &copied, &lengths))
    }
}
