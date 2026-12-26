//! What the user can do to the tracks and clips and notes on them: names, position, fader, colour,
//! the shape of a clip's fades and the curves drawn over it. The window only says which operation and
//! with what; the trimming of names, the order of the points, their limits and the lookups live
//! here (the edits of tracks and items, in [`track_ops`](super::track_ops)), and
//! [`Session::item_edit`](super::Session::item_edit) refuses anything that would leave the project
//! invalid.

use serde::Deserialize;

use super::clip_text::{self, ClipText};
use super::error::{ProjectError, Result};
use super::model::{
    AudioAsset, AudioClip, ClipCurve, CurvePoint, EnvCurve, EnvPoint, MAX_CLIP_NAME,
    MAX_ENVELOPE_POINTS, Project, TrackKind, VideoClip,
};
use super::{clip_effects, track_ops};

/// The most characters a track's name can have.
pub const MAX_TRACK_NAME: usize = 64;

/// An operation on a clip, a note or a track of the active timeline (and on the project's audio
/// files and name). Positions of curve points are in thousandths of a frame from the start of
/// the clip's file (see [`EnvPoint::at`]); the others are in frames from the timeline origin.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ItemOp {
    /// A track needs a name: a blank one is refused.
    RenameTrack {
        id: String,
        name: String,
    },
    /// A blank name takes the clip's own name away, so it goes by its audio file's name again.
    RenameClip {
        id: String,
        name: String,
    },
    /// A point at `at` of the curve `of`, in its place in the order. Refused where there is one already, or when the
    /// curve is full.
    AddCurvePoint {
        id: String,
        of: ClipCurve,
        at: i64,
        value: f32,
    },
    /// Moves the point `index`, which stays between its neighbours.
    MoveCurvePoint {
        id: String,
        of: ClipCurve,
        index: usize,
        at: i64,
        value: f32,
    },
    RemoveCurvePoint {
        id: String,
        of: ClipCurve,
        index: usize,
    },
    /// Moves several points together, `by` thousandths of a frame and their values by `value` (see [`moved_points`]).
    MoveCurvePoints {
        id: String,
        of: ClipCurve,
        indexes: Vec<usize>,
        by: i64,
        value: f32,
    },
    RemoveCurvePoints {
        id: String,
        of: ClipCurve,
        indexes: Vec<usize>,
    },
    /// How the curve gets from the point `index` to the next one.
    SetPointCurve {
        id: String,
        of: ClipCurve,
        index: usize,
        curve: EnvCurve,
    },
    ClearCurve {
        id: String,
        of: ClipCurve,
    },
    /// One value for the whole clip, in place of the points of the curve.
    SetCurveValue {
        id: String,
        of: ClipCurve,
        value: f32,
    },
    /// Moves a clip or a note to `at`, to a whole frame and never before the origin.
    MoveItem {
        id: String,
        at: f64,
    },
    SetClipGain {
        id: String,
        gain_db: f32,
    },
    /// The gain of several clips at once.
    SetClipGains {
        gains: Vec<(String, f32)>,
    },
    /// Puts a copy of an audio or video clip at `at` of the same track. Answers with the id of the copy.
    DuplicateClip {
        id: String,
        at: u64,
    },
    SetNoteText {
        id: String,
        text: String,
    },
    /// How long a note lasts; none (or less than a frame) is "until the next note".
    SetNoteLength {
        id: String,
        length: Option<f64>,
    },
    /// An empty note at `at`. It goes on `track_id` when that is a notes track, else on the first
    /// one, creating a track named `track_name` when there is none. Answers with the note's id.
    AddNote {
        track_id: Option<String>,
        at: f64,
        track_name: String,
    },
    /// Imported audio files, each on a new track of its own with a clip at `at`. Answers with the
    /// id of the last clip.
    AddAudioClips {
        assets: Vec<AudioAsset>,
        at: f64,
    },
    /// Removes the track and its clips or notes, and the audio files nothing else plays.
    RemoveTrack {
        id: String,
    },
    /// Puts the track at index `to` of the track order (clamped).
    MoveTrack {
        id: String,
        to: i64,
    },
    ToggleMute {
        id: String,
    },
    /// Puts a track in solo, or takes it out. A notes track has no solo.
    ToggleSolo {
        id: String,
    },
    /// Locks what the track holds, or unlocks it.
    ToggleLock {
        id: String,
    },
    /// Folds the track to a thin row, or unfolds it; every track of the timeline when there is no id.
    CollapseTrack {
        id: Option<String>,
        on: bool,
    },
    /// The fader of an audio or video track; 0 dB is stored as no value.
    SetTrackGain {
        id: String,
        gain_db: f32,
    },
    /// `#rrggbb`, or none for the default colour.
    SetTrackColor {
        id: String,
        color: Option<String>,
    },
    /// The tempo of an audio file, within the range of a tempo; none forgets it.
    SetAssetBpm {
        id: String,
        bpm: Option<f64>,
    },
    RenameProject {
        name: String,
    },
    /// A clip that shows `text` at `at`, on `track_id` when it is a video track with room there, else on another of texts
    /// or on a new one named `track_name` over the videos. Answers with the id of the clip.
    AddText {
        track_id: Option<String>,
        at: f64,
        text: String,
        track_name: String,
    },
    SetClipText {
        id: String,
        text: ClipText,
    },
    /// The effect named `effect` after the others of a video or text clip. Answers with the id of the effect.
    AddClipEffect {
        id: String,
        effect: String,
    },
    RemoveClipEffect {
        id: String,
        effect: String,
    },
    /// Moves the effect `by` places down the stack; up when negative.
    MoveClipEffect {
        id: String,
        effect: String,
        by: i32,
    },
    /// Skips the effect, or uses it again.
    ToggleClipEffect {
        id: String,
        effect: String,
    },
    /// One setting of an effect, by its key.
    SetClipEffect {
        id: String,
        effect: String,
        param: String,
        value: serde_json::Value,
    },
}

/// `name` without the spaces around it, cut to `max` characters (not UTF-16 units or bytes).
fn tidy(name: &str, max: usize) -> String {
    name.trim().chars().take(max).collect()
}

/// A value within the range of the curve `of`: a gain to a tenth of a dB, a turn to a tenth of a degree, an opacity to
/// a hundredth, a place or a size to a thousandth.
fn tidy_value(of: ClipCurve, value: f32) -> Result<f32> {
    if !value.is_finite() {
        return Err(ProjectError::Invalid("a point must be a number".into()));
    }
    let (low, high) = of.range();
    Ok(match of {
        ClipCurve::Volume | ClipCurve::Rotation => (value * 10.0).round() / 10.0,
        ClipCurve::Opacity => (value * 100.0).round() / 100.0,
        ClipCurve::X | ClipCurve::Y | ClipCurve::Scale => (value * 1000.0).round() / 1000.0,
    }
    .clamp(low, high))
}

/// `points` with those at `indexes` moved `by` ticks, keeping their distances and between the ones that stay, and their
/// values by `value`, each within the range of the curve.
pub fn moved_points(
    points: &[CurvePoint],
    of: ClipCurve,
    indexes: &[usize],
    by: i64,
    value: f32,
) -> Result<Vec<CurvePoint>> {
    let mut moved = points.to_vec();
    let at = |index: usize| i64::try_from(points[index].at).unwrap_or(i64::MAX);
    let (mut low, mut high) = (i64::MIN, i64::MAX);
    for &index in indexes {
        let point = point_mut(&mut moved, index)?;
        point.value = tidy_value(of, point.value + value)?;
        match index.checked_sub(1) {
            None => low = low.max(-at(index)),
            Some(before) if !indexes.contains(&before) => {
                low = low.max(at(before) + 1 - at(index));
            }
            Some(_) => {}
        }
        if index + 1 < points.len() && !indexes.contains(&(index + 1)) {
            high = high.min(at(index + 1) - 1 - at(index));
        }
    }
    let by = if low <= high { by.clamp(low, high) } else { 0 };
    for &index in indexes {
        moved[index].at = points[index].at.saturating_add_signed(by);
    }
    Ok(moved)
}

pub(crate) fn clip_mut<'a>(
    project: &'a mut Project,
    active: &str,
    id: &str,
) -> Result<&'a mut AudioClip> {
    project
        .timelines
        .iter_mut()
        .filter(|timeline| timeline.id == active)
        .flat_map(|timeline| &mut timeline.tracks)
        .filter_map(|track| match &mut track.kind {
            TrackKind::Audio { clips } => Some(clips),
            _ => None,
        })
        .flatten()
        .find(|clip| clip.id == id)
        .ok_or_else(|| ProjectError::Invalid(format!("there is no clip {id}")))
}

pub(crate) fn video_clip_mut<'a>(
    project: &'a mut Project,
    active: &str,
    id: &str,
) -> Result<&'a mut VideoClip> {
    project
        .timelines
        .iter_mut()
        .filter(|timeline| timeline.id == active)
        .flat_map(|timeline| &mut timeline.tracks)
        .filter_map(|track| match &mut track.kind {
            TrackKind::Video { clips } => Some(clips),
            _ => None,
        })
        .flatten()
        .find(|clip| clip.id == id)
        .ok_or_else(|| ProjectError::Invalid(format!("there is no clip {id}")))
}

/// Changes the points of the curve `of` of the clip `id`, audio or video; an audio clip has only a volume.
fn edit_curve(
    project: &mut Project,
    active: &str,
    id: &str,
    of: ClipCurve,
    edit: impl FnOnce(&mut Vec<CurvePoint>) -> Result<()>,
) -> Result<()> {
    let envelope = if clip_mut(project, active, id).is_ok() && of == ClipCurve::Volume {
        &mut clip_mut(project, active, id)?.envelope
    } else {
        let clip = video_clip_mut(project, active, id)?;
        // Not `picture_mut` alone: what it lends would be held to the end of the function.
        if let Some(points) = clip.picture_mut(of) {
            return edit(points);
        }
        &mut video_clip_mut(project, active, id)?.envelope
    };
    let mut points = envelope.iter().map(CurvePoint::from).collect();
    edit(&mut points)?;
    *envelope = points.into_iter().map(EnvPoint::from).collect();
    Ok(())
}

fn point_mut(points: &mut [CurvePoint], index: usize) -> Result<&mut CurvePoint> {
    let count = points.len();
    points.get_mut(index).ok_or_else(|| {
        ProjectError::Invalid(format!("the curve has no point {index} (it has {count})"))
    })
}

fn remove_points(
    project: &mut Project,
    active: &str,
    id: &str,
    of: ClipCurve,
    indexes: &[usize],
) -> Result<()> {
    edit_curve(project, active, id, of, |points| {
        for &index in indexes {
            point_mut(points, index)?;
        }
        let mut index = 0;
        points.retain(|_| {
            index += 1;
            !indexes.contains(&(index - 1))
        });
        // The silent end of a fade alone would silence the whole clip.
        if let [last] = &points[..]
            && of.fades()
            && last.value <= of.range().0
        {
            points.clear();
        }
        Ok(())
    })
}

/// Applies `op` to the active timeline `active` of `project`. Returns the id of what it created.
pub fn apply(project: &mut Project, active: &str, op: ItemOp) -> Result<Option<String>> {
    let mut created = None;
    match op {
        ItemOp::RenameTrack { id, name } => {
            let name = tidy(&name, MAX_TRACK_NAME);
            if name.is_empty() {
                return Err(ProjectError::Invalid("a track needs a name".into()));
            }
            let track = project
                .timelines
                .iter_mut()
                .filter(|timeline| timeline.id == active)
                .flat_map(|timeline| &mut timeline.tracks)
                .find(|track| track.id == id)
                .ok_or_else(|| ProjectError::Invalid(format!("there is no track {id}")))?;
            track.name = name;
        }
        ItemOp::RenameClip { id, name } => {
            let name = tidy(&name, MAX_CLIP_NAME);
            let own = match video_clip_mut(project, active, &id) {
                Ok(clip) => &mut clip.name,
                Err(_) => &mut clip_mut(project, active, &id)?.name,
            };
            *own = (!name.is_empty()).then_some(name);
        }
        ItemOp::AddCurvePoint { id, of, at, value } => {
            let (at, value) = (at.max(0) as u64, tidy_value(of, value)?);
            edit_curve(project, active, &id, of, |points| {
                if points.len() >= MAX_ENVELOPE_POINTS {
                    return Err(ProjectError::Invalid(format!(
                        "a curve has at most {MAX_ENVELOPE_POINTS} points"
                    )));
                }
                let place = points.partition_point(|point| point.at < at);
                if points.get(place).is_some_and(|point| point.at == at) {
                    return Err(ProjectError::Invalid(
                        "there is a point there already".into(),
                    ));
                }
                let curve = EnvCurve::Linear;
                points.insert(place, CurvePoint { at, value, curve });
                Ok(())
            })?;
        }
        ItemOp::MoveCurvePoint {
            id,
            of,
            index,
            at,
            value,
        } => {
            let value = tidy_value(of, value)?;
            edit_curve(project, active, &id, of, |points| {
                point_mut(points, index)?;
                // Between its neighbours, one thousandth of a frame from each; with no room it stays.
                let low = index.checked_sub(1).map_or(0, |i| points[i].at + 1);
                let high = points.get(index + 1).map_or(u64::MAX, |next| next.at - 1);
                let point = &mut points[index];
                if low <= high {
                    point.at = (at.max(0) as u64).clamp(low, high);
                }
                point.value = value;
                Ok(())
            })?;
        }
        ItemOp::RemoveCurvePoint { id, of, index } => {
            remove_points(project, active, &id, of, &[index])?;
        }
        ItemOp::MoveCurvePoints {
            id,
            of,
            indexes,
            by,
            value,
        } => edit_curve(project, active, &id, of, |points| {
            *points = moved_points(points, of, &indexes, by, value)?;
            Ok(())
        })?,
        ItemOp::RemoveCurvePoints { id, of, indexes } => {
            remove_points(project, active, &id, of, &indexes)?;
        }
        ItemOp::SetPointCurve {
            id,
            of,
            index,
            curve,
        } => edit_curve(project, active, &id, of, |points| {
            point_mut(points, index)?.curve = curve;
            Ok(())
        })?,
        ItemOp::ClearCurve { id, of } => edit_curve(project, active, &id, of, |points| {
            points.clear();
            Ok(())
        })?,
        ItemOp::SetCurveValue { id, of, value } => {
            let value = tidy_value(of, value)?;
            edit_curve(project, active, &id, of, |points| {
                points.clear();
                if value != of.untouched() {
                    points.push(CurvePoint {
                        at: 0,
                        value,
                        curve: EnvCurve::Linear,
                    });
                }
                Ok(())
            })?;
        }
        ItemOp::MoveItem { id, at } => track_ops::move_item(project, active, &id, at)?,
        ItemOp::SetClipGain { id, gain_db } => {
            track_ops::set_clip_gain(project, active, &id, gain_db)?;
        }
        ItemOp::SetClipGains { gains } => {
            for (id, gain_db) in gains {
                track_ops::set_clip_gain(project, active, &id, gain_db)?;
            }
        }
        ItemOp::DuplicateClip { id, at } => {
            created = Some(track_ops::duplicate_clip(project, active, &id, at)?);
        }
        ItemOp::SetNoteText { id, text } => track_ops::set_note_text(project, active, &id, text)?,
        ItemOp::SetNoteLength { id, length } => {
            track_ops::set_note_length(project, active, &id, length)?;
        }
        ItemOp::AddNote {
            track_id,
            at,
            track_name,
        } => {
            created = Some(track_ops::add_note(
                project,
                active,
                track_id.as_deref(),
                at,
                &track_name,
            )?);
        }
        ItemOp::AddAudioClips { assets, at } => {
            created = Some(track_ops::add_audio_clips(project, active, assets, at)?);
        }
        ItemOp::RemoveTrack { id } => track_ops::remove_track(project, active, &id)?,
        ItemOp::MoveTrack { id, to } => track_ops::move_track(project, active, &id, to)?,
        ItemOp::CollapseTrack { id: Some(id), on } => {
            track_ops::track_mut(project, active, &id)?.collapsed = on;
        }
        ItemOp::CollapseTrack { id: None, on } => project
            .timelines
            .iter_mut()
            .filter(|timeline| timeline.id == active)
            .flat_map(|timeline| &mut timeline.tracks)
            .for_each(|track| track.collapsed = on),
        ItemOp::ToggleMute { id } => track_ops::toggle_mute(project, active, &id)?,
        ItemOp::ToggleSolo { id } => {
            let track = track_ops::track_mut(project, active, &id)?;
            if matches!(track.kind, TrackKind::Notes { .. }) {
                return Err(ProjectError::Invalid("a notes track has no solo".into()));
            }
            track.solo = !track.solo;
        }
        ItemOp::ToggleLock { id } => {
            let track = track_ops::track_mut(project, active, &id)?;
            track.locked = !track.locked;
        }
        ItemOp::SetTrackGain { id, gain_db } => {
            track_ops::set_track_gain(project, active, &id, gain_db)?;
        }
        ItemOp::SetTrackColor { id, color } => {
            track_ops::set_track_color(project, active, &id, color)?;
        }
        ItemOp::SetAssetBpm { id, bpm } => track_ops::set_asset_bpm(project, &id, bpm)?,
        ItemOp::RenameProject { name } => project.name = name,
        ItemOp::AddText {
            track_id,
            at,
            text,
            track_name,
        } => {
            let track = track_id.as_deref();
            created = Some(clip_text::add(
                project,
                active,
                track,
                at,
                text,
                &track_name,
            )?);
        }
        ItemOp::SetClipText { id, text } => {
            clip_text::set(video_clip_mut(project, active, &id)?, text)?;
        }
        ItemOp::AddClipEffect { id, effect } => {
            let clip = video_clip_mut(project, active, &id)?;
            created = Some(clip_effects::add(clip, &effect)?);
        }
        ItemOp::RemoveClipEffect { id, effect } => {
            clip_effects::remove(video_clip_mut(project, active, &id)?, &effect)?;
        }
        ItemOp::MoveClipEffect { id, effect, by } => {
            clip_effects::shift(video_clip_mut(project, active, &id)?, &effect, by)?;
        }
        ItemOp::ToggleClipEffect { id, effect } => {
            clip_effects::toggle(video_clip_mut(project, active, &id)?, &effect)?;
        }
        ItemOp::SetClipEffect {
            id,
            effect,
            param,
            value,
        } => {
            let clip = video_clip_mut(project, active, &id)?;
            clip_effects::set(clip, &effect, &param, value)?;
        }
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::sample_project;
    use crate::model::{ENVELOPE_MAX_DB, ENVELOPE_MIN_DB};
    use crate::session::Session;

    fn session() -> Session {
        let mut session = Session::default();
        session.update(sample_project()).unwrap();
        session
    }

    fn edit(session: &mut Session, op: ItemOp) -> Result<Project> {
        session.item_edit(op).map(|edited| edited.state.project)
    }

    fn clip(project: &Project) -> &AudioClip {
        let TrackKind::Audio { clips } = &project.timelines[0].tracks[0].kind else {
            panic!("the first track is audio");
        };
        &clips[0]
    }

    fn add(session: &mut Session, at: i64, gain_db: f32) -> Result<Project> {
        edit(
            session,
            ItemOp::AddCurvePoint {
                id: "c1".into(),
                of: ClipCurve::Volume,
                at,
                value: gain_db,
            },
        )
    }

    fn points(project: &Project) -> Vec<(u64, f32)> {
        clip(project)
            .envelope
            .iter()
            .map(|point| (point.at, point.gain_db))
            .collect()
    }

    #[test]
    fn rename_track_should_trim_cut_and_refuse_a_blank_name() {
        let mut session = session();
        let rename = |name: &str| ItemOp::RenameTrack {
            id: "t1".into(),
            name: name.into(),
        };
        let project = edit(&mut session, rename("  Click  ")).unwrap();
        assert_eq!(project.timelines[0].tracks[0].name, "Click");
        let project = edit(&mut session, rename(&"🎵".repeat(80))).unwrap();
        assert_eq!(
            project.timelines[0].tracks[0].name.chars().count(),
            MAX_TRACK_NAME
        );
        let kept = project.timelines[0].tracks[0].name.clone();
        assert!(edit(&mut session, rename("   ")).is_err());
        assert_eq!(
            session.document().unwrap().project.timelines[0].tracks[0].name,
            kept
        );
    }

    #[test]
    fn rename_track_should_refuse_a_track_that_is_not_there() {
        let mut session = session();
        let op = ItemOp::RenameTrack {
            id: "nope".into(),
            name: "x".into(),
        };
        assert!(edit(&mut session, op).is_err());
    }

    #[test]
    fn rename_clip_should_name_it_and_a_blank_name_should_take_the_name_away() {
        let mut session = session();
        let rename = |name: &str| ItemOp::RenameClip {
            id: "c1".into(),
            name: name.into(),
        };
        let project = edit(&mut session, rename(" Intro ")).unwrap();
        assert_eq!(clip(&project).name.as_deref(), Some("Intro"));
        let project = edit(&mut session, rename("  ")).unwrap();
        assert_eq!(clip(&project).name, None);
        let project = edit(&mut session, rename(&"x".repeat(200))).unwrap();
        assert_eq!(
            clip(&project).name.as_deref().map(str::len),
            Some(MAX_CLIP_NAME)
        );
    }

    #[test]
    fn rename_clip_should_name_a_video_clip_too() {
        let mut session = Session::default();
        session
            .update(crate::model::tests::video_project())
            .unwrap();
        let op = ItemOp::RenameClip {
            id: "cv".into(),
            name: "Wall".into(),
        };
        let mut project = edit(&mut session, op).unwrap();
        let clip = crate::model::tests::video_clip(&mut project);
        assert_eq!(clip.name.as_deref(), Some("Wall"));
    }

    #[test]
    fn removing_a_point_should_not_leave_the_silent_end_of_a_fade_alone() {
        let mut session = session();
        add(&mut session, 0, -60.0).unwrap();
        add(&mut session, 5000, 0.0).unwrap();
        let of = ClipCurve::Volume;
        let remove = |index| ItemOp::RemoveCurvePoint {
            id: "c1".into(),
            of,
            index,
        };
        assert!(points(&edit(&mut session, remove(1)).unwrap()).is_empty());
    }

    #[test]
    fn add_point_should_keep_the_points_in_order_and_round_the_gain() {
        let mut session = session();
        add(&mut session, 2000, -6.0).unwrap();
        add(&mut session, 0, 0.0).unwrap();
        let project = add(&mut session, 1000, -3.04).unwrap();
        assert_eq!(points(&project), [(0, 0.0), (1000, -3.0), (2000, -6.0)]);
    }

    #[test]
    fn add_point_should_clamp_the_gain_and_the_place() {
        let mut session = session();
        add(&mut session, -500, 90.0).unwrap();
        let project = add(&mut session, 10, -400.0).unwrap();
        assert_eq!(
            points(&project),
            [(0, ENVELOPE_MAX_DB), (10, ENVELOPE_MIN_DB)]
        );
    }

    #[test]
    fn add_point_should_refuse_a_taken_place_a_full_envelope_and_a_gain_that_is_not_a_number() {
        let mut session = session();
        add(&mut session, 1000, 0.0).unwrap();
        assert!(add(&mut session, 1000, -3.0).is_err());
        assert!(add(&mut session, 5, f32::NAN).is_err());
        for at in 0..(MAX_ENVELOPE_POINTS as i64 - 1) {
            add(&mut session, 2000 + at, 0.0).unwrap();
        }
        assert!(add(&mut session, 9_000_000, 0.0).is_err());
        assert_eq!(
            clip(&session.document().unwrap().project).envelope.len(),
            MAX_ENVELOPE_POINTS
        );
    }

    #[test]
    fn move_point_should_stay_between_its_neighbours_and_in_range() {
        let mut session = session();
        for (at, db) in [(0, 0.0), (1000, -6.0), (2000, 0.0)] {
            add(&mut session, at, db).unwrap();
        }
        let mv = |session: &mut Session, index, at, gain_db| {
            edit(
                session,
                ItemOp::MoveCurvePoint {
                    id: "c1".into(),
                    of: ClipCurve::Volume,
                    index,
                    at,
                    value: gain_db,
                },
            )
        };
        assert_eq!(
            points(&mv(&mut session, 1, 1500, -12.0).unwrap()),
            [(0, 0.0), (1500, -12.0), (2000, 0.0)]
        );
        assert_eq!(
            points(&mv(&mut session, 1, 5000, -12.0).unwrap())[1].0,
            1999
        );
        assert_eq!(points(&mv(&mut session, 1, -5000, -12.0).unwrap())[1].0, 1);
        assert_eq!(points(&mv(&mut session, 0, -100, 0.0).unwrap())[0].0, 0);
        assert_eq!(
            points(&mv(&mut session, 1, 1000, -400.0).unwrap())[1].1,
            ENVELOPE_MIN_DB
        );
        assert_eq!(
            points(&mv(&mut session, 1, 1000, 400.0).unwrap())[1].1,
            ENVELOPE_MAX_DB
        );
        assert!(mv(&mut session, 9, 0, 0.0).is_err());
    }

    #[test]
    fn several_points_should_move_together_and_stop_at_the_ones_that_stay() {
        let mut session = session();
        for (at, db) in [(0, 0.0), (1000, -6.0), (2000, -60.0), (5000, 0.0)] {
            add(&mut session, at, db).unwrap();
        }
        let mv = |session: &mut Session, by, value| {
            let op = ItemOp::MoveCurvePoints {
                id: "c1".into(),
                of: ClipCurve::Volume,
                indexes: vec![1, 2],
                by,
                value,
            };
            points(&edit(session, op).unwrap())
        };
        let moved = [(0, 0.0), (1500, -3.0), (2500, -57.0), (5000, 0.0)];
        assert_eq!(mv(&mut session, 500, 3.0), moved);
        assert_eq!(
            mv(&mut session, 90_000, 0.0)[1..3],
            [(3999, -3.0), (4999, -57.0)]
        );
        assert_eq!(
            mv(&mut session, -90_000, -9.0)[1..3],
            [(1, -12.0), (1001, -60.0)]
        );
    }

    #[test]
    fn several_points_should_go_at_once_or_not_at_all() {
        let mut session = session();
        for at in [0, 1000, 2000] {
            add(&mut session, at, 0.0).unwrap();
        }
        let remove = |indexes| ItemOp::RemoveCurvePoints {
            id: "c1".into(),
            of: ClipCurve::Volume,
            indexes,
        };
        assert!(edit(&mut session, remove(vec![0, 7])).is_err());
        let project = edit(&mut session, remove(vec![2, 0])).unwrap();
        assert_eq!(points(&project), [(1000, 0.0)]);
    }

    #[test]
    fn move_point_should_stay_put_when_its_neighbours_leave_no_room() {
        let mut session = session();
        for at in [10, 11, 12] {
            add(&mut session, at, 0.0).unwrap();
        }
        let project = edit(
            &mut session,
            ItemOp::MoveCurvePoint {
                id: "c1".into(),
                of: ClipCurve::Volume,
                index: 1,
                at: 500,
                value: -3.0,
            },
        )
        .unwrap();
        assert_eq!(points(&project)[1], (11, -3.0));
    }

    #[test]
    fn remove_point_and_set_curve_and_clear_should_edit_the_envelope() {
        let mut session = session();
        add(&mut session, 0, 0.0).unwrap();
        add(&mut session, 1000, -6.0).unwrap();
        let project = edit(
            &mut session,
            ItemOp::SetPointCurve {
                id: "c1".into(),
                of: ClipCurve::Volume,
                index: 0,
                curve: EnvCurve::Smooth,
            },
        )
        .unwrap();
        assert_eq!(clip(&project).envelope[0].curve, EnvCurve::Smooth);
        let remove = |index| ItemOp::RemoveCurvePoint {
            id: "c1".into(),
            of: ClipCurve::Volume,
            index,
        };
        let project = edit(&mut session, remove(0)).unwrap();
        assert_eq!(points(&project), [(1000, -6.0)]);
        assert!(edit(&mut session, remove(3)).is_err());
        let project = edit(
            &mut session,
            ItemOp::ClearCurve {
                id: "c1".into(),
                of: ClipCurve::Volume,
            },
        )
        .unwrap();
        assert!(clip(&project).envelope.is_empty());
    }

    #[test]
    fn a_video_clip_should_take_points_on_both_curves_and_an_audio_clip_only_volume() {
        let mut session = Session::default();
        session
            .update(crate::model::tests::video_project())
            .unwrap();
        let add = |session: &mut Session, id: &str, of, value| {
            edit(
                session,
                ItemOp::AddCurvePoint {
                    id: id.into(),
                    of,
                    at: 1000,
                    value,
                },
            )
        };
        add(&mut session, "cv", ClipCurve::Volume, -6.0).unwrap();
        let mut project = add(&mut session, "cv", ClipCurve::Opacity, 1.7).unwrap();
        let clip = crate::model::tests::video_clip(&mut project);
        assert_eq!(clip.envelope[0].gain_db, -6.0);
        assert_eq!(clip.opacity[0].value, 1.0, "held inside its range");
        assert!(add(&mut session, "c1", ClipCurve::Opacity, 0.5).is_err());
    }

    #[test]
    fn the_place_of_a_picture_should_be_one_value_or_a_curve_and_keep_to_its_range() {
        let mut session = Session::default();
        session
            .update(crate::model::tests::video_project())
            .unwrap();
        let mut set = |of, value| {
            let id = "cv".into();
            let mut project = edit(&mut session, ItemOp::SetCurveValue { id, of, value }).unwrap();
            crate::model::tests::video_clip(&mut project).clone()
        };
        assert_eq!(set(ClipCurve::X, 0.25).motion.x[0].value, 0.25);
        assert_eq!(set(ClipCurve::Scale, 9.0).motion.scale[0].value, 3.0);
        let clip = set(ClipCurve::Rotation, -45.04);
        assert_eq!(ClipCurve::Rotation.at(&clip.motion.rotation, 5e6), -45.0);
        assert_eq!(
            ClipCurve::X.at(&clip.motion.x, 0.0),
            0.25,
            "the others stay"
        );
        let json = serde_json::to_value(&clip).unwrap();
        assert!(json["motion"].get("y").is_none());
        assert_eq!(serde_json::from_value::<VideoClip>(json).unwrap(), clip);
        assert!(set(ClipCurve::X, 0.0).motion.x.is_empty());
    }

    #[test]
    fn the_gain_of_several_clips_should_be_one_edit() {
        let mut session = Session::default();
        session
            .update(crate::model::tests::video_project())
            .unwrap();
        let gains = vec![("cv".to_owned(), -3.0), ("c1".to_owned(), 2.5)];
        let mut project = edit(&mut session, ItemOp::SetClipGains { gains }).unwrap();
        assert_eq!(crate::model::tests::video_clip(&mut project).gain_db, -3.0);
        let active = project.timelines[0].id.clone();
        assert_eq!(clip_mut(&mut project, &active, "c1").unwrap().gain_db, 2.5);
    }

    #[test]
    fn collapsing_should_fold_one_track_or_all_and_be_left_out_of_the_file_when_unfolded() {
        let mut session = session();
        let fold = |session: &mut Session, id: Option<&str>, on| {
            let id = id.map(str::to_owned);
            let project = edit(session, ItemOp::CollapseTrack { id, on }).unwrap();
            let tracks = &project.timelines[0].tracks;
            assert!(
                serde_json::to_value(tracks).unwrap()[1]
                    .get("collapsed")
                    .is_some()
                    == tracks[1].collapsed
            );
            tracks
                .iter()
                .map(|track| track.collapsed)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            fold(&mut session, Some("t1"), true),
            [true, false, false, false]
        );
        assert_eq!(fold(&mut session, None, true), [true; 4]);
        assert_eq!(fold(&mut session, None, false), [false; 4]);
        let nowhere = ItemOp::CollapseTrack {
            id: Some("nope".into()),
            on: true,
        };
        assert!(edit(&mut session, nowhere).is_err());
    }

    #[test]
    fn a_locked_track_should_refuse_every_edit_of_what_it_holds() {
        let mut session = session();
        let lock = || ItemOp::ToggleLock { id: "t1".into() };
        let locked = edit(&mut session, lock()).unwrap();
        let ids = vec!["c1".to_owned()];
        let ripple = crate::Ripple::Off;
        let mv = |delta| crate::ItemsOp::Move {
            ids: ids.clone(),
            delta,
            ripple,
            onto: None,
        };
        let none = crate::Lengths::default();
        assert!(session.items_edit(mv(5), &none).is_err());
        assert!(edit(&mut session, ItemOp::RemoveTrack { id: "t1".into() }).is_err());
        assert_eq!(session.document().unwrap().project, locked);
        // How it is shown and heard is not what it holds.
        edit(&mut session, ItemOp::ToggleMute { id: "t1".into() }).unwrap();
        edit(&mut session, lock()).unwrap();
        session.items_edit(mv(5), &none).unwrap();
    }

    #[test]
    fn with_a_track_in_solo_only_it_and_the_notes_should_play() {
        let mut session = session();
        let solo = |id: &str| ItemOp::ToggleSolo { id: id.into() };
        let project = edit(&mut session, solo("t1")).unwrap();
        let timeline = &project.timelines[0];
        assert!(timeline.tracks.len() > 2);
        assert!(
            timeline
                .playing()
                .all(|track| { track.id == "t1" || matches!(track.kind, TrackKind::Notes { .. }) })
        );
        assert_eq!(timeline.playing().next().unwrap().id, "t1");
        let muted = edit(&mut session, ItemOp::ToggleMute { id: "t1".into() }).unwrap();
        assert!(muted.timelines[0].playing().all(|track| track.id != "t1"));
        assert!(edit(&mut session, solo("t2")).is_err());
    }

    #[test]
    fn a_refused_edit_should_leave_the_document_as_it_was() {
        let mut session = session();
        add(&mut session, 1000, 0.0).unwrap();
        let before = session.document().unwrap().project;
        assert!(add(&mut session, 1000, -3.0).is_err());
        assert_eq!(session.document().unwrap().project, before);
    }

    #[test]
    fn ops_should_read_from_the_camel_case_the_window_sends() {
        let op: ItemOp = serde_json::from_str(
            r#"{"op":"moveCurvePoint","id":"c1","of":"volume","index":2,"at":1500,"value":-6.5}"#,
        )
        .unwrap();
        assert_eq!(
            op,
            ItemOp::MoveCurvePoint {
                id: "c1".into(),
                of: ClipCurve::Volume,
                index: 2,
                at: 1500,
                value: -6.5
            }
        );
        // A value the window leaves out is none, and a null is none too.
        let note: ItemOp =
            serde_json::from_str(r#"{"op":"addNote","at":12,"trackName":"Notes"}"#).unwrap();
        assert_eq!(
            note,
            ItemOp::AddNote {
                track_id: None,
                at: 12.0,
                track_name: "Notes".into()
            }
        );
        let color: ItemOp =
            serde_json::from_str(r#"{"op":"setTrackColor","id":"t1","color":null}"#).unwrap();
        assert_eq!(
            color,
            ItemOp::SetTrackColor {
                id: "t1".into(),
                color: None
            }
        );
    }
}
