//! Files dragged in from the file explorer: they say what each file is and place the ones Xhape
//! takes (see [`xhape_project::media_kind`]), counting the rest.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use serde::Serialize;
use xhape_audio::SharedAudio;
use xhape_core::{Clock, ENGINE_RATE};
use xhape_project::{
    DropAt, Dropped, FrameRate, MediaKind, Project, ProjectError, ProjectState, Result, Staged,
    media_kind,
};

use xhape_project::media::reach;

use crate::cues::samples_of;
use crate::{App, SharedSession, vj_media_tempos};

/// What a drop answers: the project with the files placed and how many were left out.
#[derive(Serialize)]
pub struct DropPlaced {
    #[serde(flatten)]
    pub state: ProjectState,
    pub skipped: usize,
}

impl App {
    /// Places audio and video files on the active timeline from frame `at` (from its start), one
    /// after another: on the track `track` when it takes them, else on a new track of the right
    /// kind.
    pub fn project_drop_timeline(
        &self,
        project: Project,
        paths: &[PathBuf],
        track: Option<&str>,
        at: u64,
    ) -> Result<DropPlaced> {
        log::info!("{} files dropped on the timeline", paths.len());
        let rate = {
            let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
            s.update(project.clone())?;
            s.active_timeline_copy()
                .ok_or_else(|| ProjectError::Invalid("no timeline".into()))?
                .timecode
                .frame_rate
        };
        let mut staged = Vec::new();
        for path in paths {
            let file = match media_kind(path) {
                Some(kind @ (MediaKind::Audio | MediaKind::Video)) if reach(path).is_ok() => {
                    stage(&self.session, &self.audio, path, kind, rate)
                }
                _ => None,
            };
            match file {
                Some(file) => {
                    // Its length is asked below, where nothing waits for a file.
                    if let Dropped::Video(asset) = &file.media {
                        let _ = self.video_probes().read(&self.session, asset);
                    }
                    staged.push(file);
                }
                None => log::warn!("dropped file {} left out", path.display()),
            }
        }
        let skipped = paths.len() - staged.len();
        let state = self.crossfaded(project, |_| {
            self.run(|s| s.drop_on_timeline(staged, track, at))
        })?;
        Ok(DropPlaced { state, skipped })
    }

    /// Puts video files, images and sounds on the VJ grid layer `layer` as one drop at `at` (see
    /// [`xhape_project::VjOp::DropClips`]), with new columns for the files that find no cell. What
    /// is not media, or does not open, is counted as left out.
    pub fn project_drop_vj(
        &self,
        project: Project,
        paths: &[PathBuf],
        layer: &str,
        at: DropAt,
    ) -> Result<DropPlaced> {
        log::info!("{} files dropped on the grid", paths.len());
        let files = grid_media(paths);
        files.iter().try_for_each(|file| reach(file))?;
        self.run(|s| {
            let tempos = vj_media_tempos::load(&self.paths)?;
            s.update(project.clone())?;
            let state = s.drop_on_grid(&files, layer, at)?;
            let state = vj_media_tempos::restore(&tempos, &project, s, state)?;
            Ok(DropPlaced {
                state,
                skipped: paths.len() - files.len(),
            })
        })
    }

    /// Adds video files, images and sounds to the project's media without placing them anywhere, in one
    /// undo step. What is not media is counted as left out.
    pub fn project_add_vj_media(&self, project: Project, paths: &[PathBuf]) -> Result<DropPlaced> {
        log::info!("{} files added to the media", paths.len());
        let files = grid_media(paths);
        files.iter().try_for_each(|file| reach(file))?;
        self.run(|s| {
            let tempos = vj_media_tempos::load(&self.paths)?;
            s.update(project.clone())?;
            let state = s.add_vj_media(&files)?;
            let state = vj_media_tempos::restore(&tempos, &project, s, state)?;
            Ok(DropPlaced {
                state,
                skipped: paths.len() - files.len(),
            })
        })
    }
}

/// Registers a file and finds how long it lasts on a timeline at `rate`; `None` when it cannot be read.
fn stage(
    session: &SharedSession,
    audio: &SharedAudio,
    path: &Path,
    kind: MediaKind,
    rate: FrameRate,
) -> Option<Staged> {
    let frames = if kind == MediaKind::Video {
        let info = xhape_video::info(path).ok()?;
        xhape_video::timeline_frames(info.frames, info.rate, rate)
    } else {
        0
    };
    let media = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .stage_drop(path, kind)
        .ok()?;
    let frames = match &media {
        Dropped::Audio(asset) => {
            Clock::new(ENGINE_RATE, rate).samples_to_frames(samples_of(session, audio, asset)?)
        }
        Dropped::Video(_) => frames,
    };
    Some(Staged { media, frames })
}

/// The files of `paths` that are a video, an image or a sound by their extension. Whether FFmpeg opens one
/// is found out in the background, where an unreadable clip is marked as failed.
fn grid_media(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| media_kind(path).is_some())
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_media_keeps_unreadable_files_of_media_kinds() {
        let paths = [
            PathBuf::from("/nowhere/clip.mp4"),
            PathBuf::from("/nowhere/notes.txt"),
            PathBuf::from("/nowhere/logo.png"),
            PathBuf::from("/nowhere/song.mp3"),
        ];
        let kept = [paths[0].clone(), paths[2].clone(), paths[3].clone()];
        assert_eq!(grid_media(&paths), kept);
    }
}
