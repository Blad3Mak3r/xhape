//! The cues of a timeline and the lengths they need: the cue list is derived from the project (see
//! [`xhape_engine::cues`]) and the length of each clip comes from its decoded audio, so these can
//! decode and belong on a thread that may block.

use std::sync::PoisonError;

use xhape_audio::{ENGINE_RATE, SharedAudio};
use xhape_engine::cues::CueList;
use xhape_project::{AudioAsset, Project, ProjectError, Timeline};

use crate::audio::load;
use crate::{App, SharedSession};

/// The samples (at the engine rate) of an asset's audio, found the cheapest way: the audio already
/// decoded, else the length stored with its waveform, and only then by decoding it, which for a song
/// takes seconds.
pub fn samples_of(session: &SharedSession, audio: &SharedAudio, asset: &AudioAsset) -> Option<u64> {
    known_samples(session, audio, asset).or_else(|| {
        let decoded = load(session, audio, asset).ok()?;
        u64::try_from(decoded.frames()).ok()
    })
}

/// The samples of an asset's audio when they are known without decoding it.
pub(crate) fn known_samples(
    session: &SharedSession,
    audio: &SharedAudio,
    asset: &AudioAsset,
) -> Option<u64> {
    if let Some(decoded) = audio.get(&asset.id) {
        return u64::try_from(decoded.frames()).ok();
    }
    let stored = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .preview(asset);
    stored
        .ok()
        .flatten()
        .map(|preview| samples_of_seconds(preview.duration_seconds))
}

fn samples_of_seconds(seconds: f64) -> u64 {
    // Never negative or NaN: a stored length is only a number from a file.
    (seconds.max(0.0) * f64::from(ENGINE_RATE)).round() as u64
}

impl App {
    /// The samples of an asset's audio at the engine rate; `None` when it cannot be read.
    pub fn samples_of(&self, asset: &AudioAsset) -> Option<u64> {
        samples_of(&self.session, &self.audio, asset)
    }

    /// The cues of `timeline`, one of the timelines of `project`. A clip whose audio cannot be read
    /// is a cue without length, never an error.
    pub fn cue_list(&self, project: &Project, timeline: &Timeline) -> CueList {
        CueList::build_with_video(
            project,
            timeline,
            |asset| self.samples_of(asset),
            |video| {
                self.video_probes.timeline_frames(
                    &self.session,
                    video,
                    timeline.timecode.frame_rate,
                )
            },
        )
    }

    /// The timeline of `project` that the backend has active.
    pub fn active_timeline<'a>(&self, project: &'a Project) -> Result<&'a Timeline, ProjectError> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_timeline(project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_of_seconds_should_convert_a_length_at_the_engine_rate() {
        assert_eq!(samples_of_seconds(2.0), 2 * u64::from(ENGINE_RATE));
    }

    #[test]
    fn samples_of_seconds_should_round_to_the_nearest_sample() {
        assert_eq!(samples_of_seconds(1.0 / 48_000.0 * 2.4), 2);
    }

    #[test]
    fn samples_of_seconds_should_not_go_negative_or_nan() {
        assert_eq!(samples_of_seconds(-3.0), 0);
        assert_eq!(samples_of_seconds(f64::NAN), 0);
    }
}
