//! The text of a clip of the timeline that shows words instead of a file. It is drawn as an animated text of the VJ
//! grid (see [`Generator::AnimatedText`]); where it is, its size over time, its turn and its fades are the curves
//! every video clip has.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::bulk_ops::{Lengths, slots};
use super::error::{ProjectError, Result};
use super::generator::{
    Generator, TextAlign, TextEntrance, TextMotion, TextOrder, TextPart, bad_name, tidy_text,
};
use super::model::{Project, Track, TrackKind, VideoClip};
use super::serde_util::is_zero;
use super::track_ops::{new_track, position, timeline_mut};

/// The most characters the text of a clip can have.
pub const MAX_CLIP_TEXT: usize = super::generator::MAX_ANIMATED_TEXT;
/// The least and the most of its size, as a fraction of the composition's height.
pub const CLIP_TEXT_SIZE: (f32, f32) = super::generator::TEXT_SIZE;
/// The least and the most its entrance and its exit take, in seconds.
pub const CLIP_TEXT_TRANSITION: (f32, f32) = super::generator::TEXT_TRANSITION;
/// How long a new text lasts, in seconds.
const NEW_SECONDS: u64 = 5;

/// What a text clip shows and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipText {
    pub text: String,
    pub font: String,
    pub style: String,
    /// The height of the font as a fraction of the composition's.
    pub size: f32,
    /// `#rrggbb`.
    pub colour: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub align: TextAlign,
    /// How it comes in at the start of the clip, and how it leaves at its end.
    #[serde(skip_serializing_if = "is_zero")]
    pub enter: TextEntrance,
    #[serde(skip_serializing_if = "is_zero")]
    pub exit: TextEntrance,
    /// How it moves meanwhile, on the beats of the timeline; a scroll crosses the composition once.
    #[serde(skip_serializing_if = "is_zero")]
    pub motion: TextMotion,
    /// The parts that are animated one by one.
    #[serde(skip_serializing_if = "is_zero")]
    pub by: TextPart,
    /// How long the entrance and the exit take, in seconds.
    pub transition: f32,
}

impl Default for ClipText {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: "Inter".into(),
            style: "Bold".into(),
            size: 0.12,
            colour: "#ffffff".into(),
            align: TextAlign::default(),
            enter: TextEntrance::default(),
            exit: TextEntrance::default(),
            motion: TextMotion::default(),
            by: TextPart::default(),
            transition: 1.0,
        }
    }
}

impl ClipText {
    /// Its first line that says something, which names a clip without a name.
    pub fn title(&self) -> &str {
        let mut lines = self.text.lines().map(str::trim);
        lines.find(|line| !line.is_empty()).unwrap_or_default()
    }

    /// The text with its numbers brought into range; one with no words, too many or a bad colour or font is refused.
    pub(crate) fn tidy(mut self) -> Result<Self> {
        let refused = |why: String| Err(ProjectError::Invalid(format!("a text clip {why}")));
        self.text = tidy_text(&self.text);
        if self.text.trim().is_empty() {
            return refused("needs some text".into());
        }
        if self.text.chars().count() > MAX_CLIP_TEXT {
            return refused(format!("has at most {MAX_CLIP_TEXT} characters"));
        }
        if bad_name(&self.font) || bad_name(&self.style) {
            return refused("needs the name of a font and of its style".into());
        }
        if !crate::vj::is_colour(&self.colour) {
            return refused("needs a colour like #rrggbb".into());
        }
        if self.motion == TextMotion::Rain {
            return refused("cannot rain, as it has an end".into());
        }
        if !self.size.is_finite() || !self.transition.is_finite() {
            return refused("needs a number as its size and its transition".into());
        }
        self.size = self.size.clamp(CLIP_TEXT_SIZE.0, CLIP_TEXT_SIZE.1);
        self.transition = self
            .transition
            .clamp(CLIP_TEXT_TRANSITION.0, CLIP_TEXT_TRANSITION.1);
        Ok(self)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.clone().tidy()? == *self {
            Ok(())
        } else {
            Err(ProjectError::Invalid(
                "a text clip has a setting out of range".into(),
            ))
        }
    }

    /// What draws it, in the middle of the composition.
    pub fn generator(&self) -> Generator {
        Generator::AnimatedText {
            text: self.text.clone(),
            enter: self.enter,
            motion: self.motion,
            exit: self.exit,
            by: self.by,
            order: TextOrder::Forward,
            transition: self.transition,
            stagger: 0.5,
            cycle: 4.0,
            amount: 1.0,
            font: self.font.clone(),
            style: self.style.clone(),
            size: self.size,
            colour: self.colour.clone(),
            opacity: 1.0,
            align: self.align,
            position_x: 0.5,
            position_y: 0.5,
            rotation: 0.0,
            tracking: 0.0,
            leading: 0.0,
            rain: Box::default(),
        }
    }
}

/// Whether nothing on the video track is between the frames `from` and `to`. A clip that plays all of its file ends
/// nobody knows where, so it is taken as going on.
fn has_room(track: &Track, from: u64, to: u64) -> bool {
    let mut kind = track.kind.clone();
    let endless = |id: &str| match &track.kind {
        TrackKind::Video { clips } => clips.iter().any(|c| c.id == id && c.length.is_none()),
        _ => false,
    };
    slots(&mut kind, &Lengths::default()).iter().all(|slot| {
        let open = slot.id.as_deref().is_some_and(|id| endless(id));
        *slot.at >= to || (!open && *slot.at + slot.len <= from)
    })
}

/// Puts a clip that shows `text` at `at`: on the track `track_id` when it is a video track with room, else on the first
/// one of texts alone that has it, else on a new track named `track_name` over every video track, so that it is seen
/// over them. Returns the id of the clip.
pub(crate) fn add(
    project: &mut Project,
    active: &str,
    track_id: Option<&str>,
    at: f64,
    text: String,
    track_name: &str,
) -> Result<String> {
    let start = position(at)?;
    let text = ClipText {
        text,
        ..ClipText::default()
    }
    .tidy()?;
    let timeline = timeline_mut(project, active)?;
    let length = u64::from(timeline.timecode.frame_rate.nominal_fps()) * NEW_SECONDS;
    let clip = VideoClip {
        id: Uuid::new_v4().to_string(),
        start,
        length: Some(length),
        text: Some(text),
        ..VideoClip::default()
    };
    let id = clip.id.clone();
    let fits = |track: &&Track| !track.locked && has_room(track, start, start + length);
    let mut tracks = timeline.tracks.iter().filter(fits);
    let chosen = tracks
        .clone()
        .find(|track| {
            Some(track.id.as_str()) == track_id && matches!(track.kind, TrackKind::Video { .. })
        })
        .or_else(|| {
            tracks.find(|track| match &track.kind {
                TrackKind::Video { clips } => clips.iter().all(|clip| clip.text.is_some()),
                _ => false,
            })
        })
        .map(|track| track.id.clone());
    let place = timeline
        .tracks
        .iter_mut()
        .find(|track| Some(&track.id) == chosen.as_ref());
    if let Some(TrackKind::Video { clips }) = place.map(|track| &mut track.kind) {
        clips.push(clip);
        return Ok(id);
    }
    let video = |track: &Track| matches!(track.kind, TrackKind::Video { .. });
    let top = timeline.tracks.iter().position(video);
    let name = track_name.trim();
    let name = name.chars().take(super::item_ops::MAX_TRACK_NAME).collect();
    let track = new_track(name, TrackKind::Video { clips: vec![clip] });
    timeline
        .tracks
        .insert(top.unwrap_or(timeline.tracks.len()), track);
    Ok(id)
}

/// Changes what a text clip shows.
pub(crate) fn set(clip: &mut VideoClip, text: ClipText) -> Result<()> {
    if clip.text.is_none() {
        return Err(ProjectError::Invalid(format!(
            "clip {} shows a file, not a text",
            clip.id
        )));
    }
    clip.text = Some(text.tidy()?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_ops::ItemOp;
    use crate::model::tests::{sample_project, video_project};
    use crate::session::Session;

    fn session(project: Project) -> Session {
        let mut session = Session::default();
        session.update(project).unwrap();
        session
    }

    /// Adds a text on the track, and gives the track it went to, its place and the clip.
    fn add(session: &mut Session, track: Option<&str>, at: f64) -> (Project, usize, VideoClip) {
        let edited = session
            .item_edit(ItemOp::AddText {
                track_id: track.map(Into::into),
                at,
                text: "Hello".into(),
                track_name: "Texts".into(),
            })
            .unwrap();
        let (id, project) = (edited.id.unwrap(), edited.state.project);
        let found = project.timelines[0]
            .tracks
            .iter()
            .enumerate()
            .find_map(|(index, track)| match &track.kind {
                TrackKind::Video { clips } => {
                    let clip = clips.iter().find(|clip| clip.id == id)?;
                    Some((index, clip.clone()))
                }
                _ => None,
            })
            .unwrap();
        (project, found.0, found.1)
    }

    #[test]
    fn a_text_should_go_over_the_videos_when_their_track_has_no_room() {
        // The video of the show is at the frames 30 to 130 of the last track.
        let mut session = session(video_project());
        let last = video_project().timelines[0].tracks.len() - 1;
        let (project, track, clip) = add(&mut session, Some("tv"), 40.0);
        assert_eq!(track, last, "in the place of the video track");
        assert_eq!(project.timelines[0].tracks[track].name, "Texts");
        assert_eq!(project.timelines[0].tracks[track + 1].id, "tv");
        assert_eq!((clip.start, clip.length), (40, Some(150)));
        // The next one goes beside it, and one with room on the track it was asked for stays there.
        assert_eq!(add(&mut session, None, 500.0).1, track);
        assert_eq!(add(&mut session, Some("tv"), 500.0).1, track + 1);
    }

    #[test]
    fn a_text_should_make_its_track_in_a_show_without_video() {
        let (project, track, clip) = add(&mut session(sample_project()), None, 0.0);
        assert_eq!(track, project.timelines[0].tracks.len() - 1);
        assert_eq!(clip.text.unwrap().title(), "Hello");
        assert!(clip.asset.is_empty());
    }

    #[test]
    fn a_text_should_be_kept_in_range_and_never_blank() {
        let mut session = session(sample_project());
        let (_, _, clip) = add(&mut session, None, 0.0);
        let mut set = |text: ClipText| {
            session.item_edit(ItemOp::SetClipText {
                id: clip.id.clone(),
                text,
            })
        };
        let text = clip.text.clone().unwrap();
        let blank = ClipText {
            text: " \n".into(),
            ..text.clone()
        };
        assert!(set(blank).is_err());
        let colour = ClipText {
            colour: "red".into(),
            ..text.clone()
        };
        assert!(set(colour).is_err());
        let large = ClipText {
            size: 90.0,
            ..text.clone()
        };
        let project = set(large).unwrap().state.project;
        let json = serde_json::to_string(&project).unwrap();
        assert!(json.contains(r#""size":2.0"#), "{json}");
    }

    #[test]
    fn a_text_clip_should_round_trip_without_an_asset() {
        let clip = add(&mut session(sample_project()), None, 0.0).2;
        let json = serde_json::to_value(&clip).unwrap();
        assert!(json.get("asset").is_none(), "{json}");
        assert_eq!(json["text"]["text"], "Hello");
        assert_eq!(serde_json::from_value::<VideoClip>(json).unwrap(), clip);
    }
}
