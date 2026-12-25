//! Copying items of a timeline and pasting them. What is copied keeps its distances and its tracks, and the media it
//! needs, so that a clip that was cut can come back after its track and its file left the project.

use std::collections::HashSet;
use std::mem::discriminant;

use uuid::Uuid;

use super::bulk_ops::{Lengths, retain, slots, timeline_mut};
use super::error::{ProjectError, Result};
use super::fades::{self, Edges};
use super::model::{AudioAsset, ClipCurve, CurvePoint, Project, Track, TrackKind, VideoAsset};

/// Items copied from a timeline. Pasted, each goes to the track it came from, or to one of the same kind and name; when
/// there is none, its track comes back with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Copied {
    /// The tracks with only what was copied of them, and the place each had.
    tracks: Vec<(usize, Track)>,
    /// Where the first item starts.
    first: u64,
    assets: Vec<AudioAsset>,
    videos: Vec<VideoAsset>,
}

fn is_empty(kind: &mut TrackKind) -> bool {
    slots(kind, &Lengths::default()).is_empty()
}

pub(crate) fn copy(project: &Project, active: &str, ids: &[String]) -> Option<Copied> {
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut tracks: Vec<(usize, Track)> = project
        .timeline(active)?
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| !matches!(track.kind, TrackKind::Operator { .. }))
        .map(|(place, track)| {
            let mut track = track.clone();
            retain(&mut track.kind, |id| ids.contains(id));
            (place, track)
        })
        .collect();
    tracks.retain_mut(|(_, track)| !is_empty(&mut track.kind));
    let first = tracks
        .iter_mut()
        .flat_map(|(_, track)| slots(&mut track.kind, &Lengths::default()))
        .map(|slot| *slot.at)
        .min()?;
    let used: HashSet<&str> = tracks
        .iter()
        .flat_map(|(_, track)| match &track.kind {
            TrackKind::Audio { clips } => clips.iter().map(|c| c.asset.as_str()).collect(),
            TrackKind::Video { clips } => clips.iter().map(|c| c.asset.as_str()).collect(),
            _ => Vec::new(),
        })
        .collect();
    let assets = project.assets.iter();
    let videos = project.videos.iter();
    Some(Copied {
        first,
        assets: assets
            .filter(|asset| used.contains(asset.id.as_str()))
            .cloned()
            .collect(),
        videos: videos
            .filter(|video| used.contains(video.id.as_str()))
            .cloned()
            .collect(),
        tracks,
    })
}

/// Moves the items of `from` to the end of `to`, a track of the same kind.
pub(crate) fn append(to: &mut TrackKind, from: TrackKind) {
    match (to, from) {
        (TrackKind::Audio { clips }, TrackKind::Audio { clips: more }) => clips.extend(more),
        (TrackKind::Video { clips }, TrackKind::Video { clips: more }) => clips.extend(more),
        (TrackKind::Notes { notes }, TrackKind::Notes { notes: more }) => notes.extend(more),
        (TrackKind::Midi { events, .. }, TrackKind::Midi { events: more, .. }) => {
            events.extend(more);
        }
        (TrackKind::Osc { events, .. }, TrackKind::Osc { events: more, .. }) => events.extend(more),
        (TrackKind::Dmx { scenes, .. }, TrackKind::Dmx { scenes: more, .. }) => scenes.extend(more),
        _ => {}
    }
}

pub(crate) fn paste(project: &mut Project, active: &str, copied: &Copied, at: u64) -> Result<()> {
    for asset in &copied.assets {
        if !project.assets.iter().any(|have| have.id == asset.id) {
            project.assets.push(asset.clone());
        }
    }
    for video in &copied.videos {
        if !project.videos.iter().any(|have| have.id == video.id) {
            project.videos.push(video.clone());
        }
    }
    let taken: HashSet<String> = project
        .timelines
        .iter()
        .flat_map(|timeline| &timeline.tracks)
        .map(|track| track.id.clone())
        .collect();
    let timeline = timeline_mut(project, active)?;
    for (place, track) in &copied.tracks {
        let mut track = track.clone();
        for slot in slots(&mut track.kind, &Lengths::default()) {
            *slot.at = at.checked_add(*slot.at - copied.first).ok_or_else(|| {
                ProjectError::Invalid("the items do not fit in the timeline".into())
            })?;
            if let Some(id) = slot.id {
                *id = Uuid::new_v4().to_string();
            }
        }
        let same = |other: &Track| discriminant(&other.kind) == discriminant(&track.kind);
        let tracks = &timeline.tracks;
        let home = tracks
            .iter()
            .position(|other| other.id == track.id && same(other))
            .or_else(|| {
                tracks
                    .iter()
                    .position(|other| other.name == track.name && same(other))
            });
        if let Some(home) = home {
            append(&mut timeline.tracks[home].kind, track.kind);
            continue;
        }
        if taken.contains(&track.id) {
            track.id = Uuid::new_v4().to_string();
        }
        let place = (*place).min(timeline.tracks.len());
        timeline.tracks.insert(place, track);
    }
    Ok(())
}

/// The curves copied from a clip, with the stretch of its file it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct CopiedCurves {
    curves: Vec<(ClipCurve, Vec<CurvePoint>)>,
    played: Edges,
}

/// The curves of the clip `id` that have points; none when it has none.
pub(crate) fn copy_curves(
    project: &Project,
    active: &str,
    id: &str,
    lengths: &Lengths,
) -> Option<CopiedCurves> {
    let mut timeline = project.timeline(active)?.clone();
    let mut played = (0, 0);
    let mut curves = Vec::new();
    fades::clip_curves(&mut timeline, id, lengths, |of, points, edges| {
        played = edges;
        if !points.is_empty() {
            curves.push((of, points.clone()));
        }
    });
    (!curves.is_empty()).then_some(CopiedCurves { curves, played })
}

/// Gives the clips `ids` the copied curves, from the start of each. A fade out goes to the end of the clip. A curve the
/// clip does not have (the opacity of a song) is left out, and one that was not copied stays.
pub(crate) fn paste_curves(
    project: &mut Project,
    active: &str,
    ids: &[String],
    copied: &CopiedCurves,
    lengths: &Lengths,
) -> Result<()> {
    let timeline = timeline_mut(project, active)?;
    for id in ids {
        fades::clip_curves(timeline, id, lengths, |of, points, played| {
            if let Some((_, curve)) = copied.curves.iter().find(|(curve, _)| *curve == of) {
                *points = fades::fitted(curve, of, copied.played, played);
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bulk_ops::{ItemsOp, Ripple};
    use crate::model::Timeline;
    use crate::model::tests::{video_clip, video_project};
    use crate::session::Session;

    fn session() -> Session {
        let mut session = Session::default();
        session.update(video_project()).unwrap();
        session
    }

    /// Where the clips of the track `id` start.
    fn starts(project: &Project, id: &str) -> Vec<u64> {
        let mut track = project.timelines[0]
            .tracks
            .iter()
            .find(|track| track.id == id)
            .unwrap()
            .clone();
        slots(&mut track.kind, &Lengths::default())
            .iter()
            .map(|slot| *slot.at)
            .collect()
    }

    #[test]
    fn paste_should_keep_the_tracks_and_the_distances_and_give_new_ids() {
        let mut session = session();
        let before = session.document().unwrap().project;
        let (song, video) = (starts(&before, "t1")[0], starts(&before, "tv")[0]);
        let copied = session
            .copy_items(&["c1".into(), "cv".into()])
            .unwrap()
            .unwrap();
        let after = session.paste_items(&copied, 5000).unwrap().project;
        let first = song.min(video);
        assert_eq!(starts(&after, "t1").last(), Some(&(5000 + song - first)));
        assert_eq!(starts(&after, "tv"), [video, 5000 + video - first]);
        assert_eq!(
            after.timelines[0].tracks.len(),
            before.timelines[0].tracks.len()
        );
    }

    #[test]
    fn what_was_cut_should_come_back_with_its_track_and_its_file() {
        let mut session = session();
        let before = session.document().unwrap().project;
        let copied = session.copy_items(&["cv".into()]).unwrap().unwrap();
        let cut = ItemsOp::Remove {
            ids: vec!["cv".into()],
            ripple: Ripple::Off,
        };
        let mut gone = session
            .items_edit(cut, &Lengths::default())
            .unwrap()
            .project;
        gone.videos.clear();
        session.update(gone).unwrap();
        let first = session.paste_items(&copied, 30).unwrap().project;
        assert_eq!(first.videos, before.videos);
        assert_eq!(starts(&first, "tv"), [30]);
        // Again: on the track that came back.
        let again = session.paste_items(&copied, 400).unwrap().project;
        assert_eq!(starts(&again, "tv"), [30, 400]);
    }

    #[test]
    fn paste_on_another_timeline_should_bring_the_track_once() {
        let mut project = video_project();
        let mut other = Timeline::new("Other", project.timelines[0].timecode.frame_rate);
        other.id = "l2".into();
        project.timelines.push(other);
        let copied = copy(&project, "l1", &["cv".into()]).unwrap();
        for at in [0, 200] {
            paste(&mut project, "l2", &copied, at).unwrap();
        }
        project.validate().unwrap();
        let [track] = &project.timelines[1].tracks[..] else {
            panic!("one track");
        };
        assert_ne!(track.id, "tv");
    }

    #[test]
    fn curves_should_go_to_another_clip_with_the_fade_out_at_its_end() {
        let mut project = video_project();
        let video = video_clip(&mut project);
        let point = |frame: u64, value| CurvePoint {
            at: frame * 1000,
            value,
            curve: Default::default(),
        };
        // It plays its file from 5 to 105.
        video.opacity = vec![
            point(5, 0.2),
            point(15, 1.0),
            point(95, 1.0),
            point(105, 0.0),
        ];
        let mut other = video.clone();
        (other.id, other.offset, other.length) = ("cv2".into(), 0, Some(60));
        other.opacity.clear();
        other.envelope = vec![point(3, -6.0).into()];
        let kept = other.envelope.clone();
        let TrackKind::Video { clips } = &mut project.timelines[0].tracks.last_mut().unwrap().kind
        else {
            panic!("videos");
        };
        clips.push(other);
        let none = Lengths::default();
        assert_eq!(copy_curves(&project, "l1", "cv2-nope", &none), None);
        let copied = copy_curves(&project, "l1", "cv", &none).unwrap();
        let ids = ["cv2".to_owned(), "c1".to_owned()];
        paste_curves(&mut project, "l1", &ids, &copied, &none).unwrap();
        let TrackKind::Video { clips } = &project.timelines[0].tracks.last().unwrap().kind else {
            panic!("videos");
        };
        let places: Vec<_> = clips[1]
            .opacity
            .iter()
            .map(|p| (p.at / 1000, p.value))
            .collect();
        assert_eq!(places, [(0, 0.2), (10, 1.0), (50, 1.0), (60, 0.0)]);
        assert_eq!(clips[1].envelope, kept);
    }

    #[test]
    fn copy_should_answer_nothing_when_nothing_is_picked() {
        assert!(session().copy_items(&["nope".into()]).unwrap().is_none());
    }
}
