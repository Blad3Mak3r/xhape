use std::time::Duration;

use xhape_core::FrameRate;
use xhape_project::vj_effects::active_effects;
use xhape_project::{ClipCurve, TempoMap, Timeline, TrackKind, VideoClip, VideoFit};

use crate::mapping::{Rate, source_frame, timeline_frames};

/// What the transport asks the video to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// Stopped: the outputs show black.
    Black,
    /// Playing or paused at this frame, counted from the timeline origin.
    At(u64),
}

/// One picture to draw: a frame of a video, for one track.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub track: String,
    pub clip: String,
    /// Id of an entry in `Project::videos`; empty for a generator.
    pub asset: String,
    /// The video frame to show; for a generator, the milliseconds since it was launched.
    pub frame: u64,
    /// How particles have flowed; none for anything else.
    pub flow: Option<Flow>,
    /// What makes the picture when it is not a video.
    pub generator: Option<xhape_project::generator::Generator>,
    /// How the clip is sized into the composition.
    pub fit: xhape_project::VideoFit,
    /// How much of it shows over what is below, 0 to 1: less while the clip fades in or out.
    pub opacity: f32,
    /// How it mixes with what is below; a timeline's clips cover it.
    pub blend: xhape_project::vj::Blend,
    /// A mixer graph that mixes it in place of `blend`; none on a timeline.
    pub mixer: Option<xhape_project::vj::LayerMixer>,
    pub clip_transform: xhape_project::vj::Transform,
    pub layer_transform: xhape_project::vj::Transform,
    pub crop: [f32; 4],
    /// The effects drawn on the picture, the first applied first: the clip's, then its layer's,
    /// without the bypassed ones; on a timeline, the clip's.
    pub effects: Vec<xhape_project::vj::Effect>,
    /// Boundary between the clip and layer effects when either stack uses dry/wet.
    pub effect_mix: Option<(usize, [f32; 2])>,
    /// How long ago the clip was launched, which animated effects run on; on a timeline, how far into its file it is.
    pub elapsed: std::time::Duration,
    /// How long the clip lasts, which an animated text leaves at the end of.
    pub length: std::time::Duration,
    /// The beats the grid's clock has counted, or the timeline up to here, which a generator's text moves on.
    pub beats: f64,
    /// The id of the group of the grid whose picture this is part of; none on a timeline.
    pub group: Option<String>,
}

/// How the Particles of a clip have flowed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flow {
    /// How many seconds they have gone at the clip's speed, less those they went backwards.
    pub gone: f64,
    /// Which way they go now: 1 forwards, -1 backwards, 0 while they are held.
    pub sign: f64,
}

/// How a group of the grid is drawn: its layers' pictures are mixed together first, and the mix is
/// drawn over what is below like a picture of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupLook {
    pub id: String,
    /// Its place among the groups of the grid, 0 for the mix of a transition.
    pub at: usize,
    /// The group it is mixed in, like one of its layers; none is the composition.
    pub parent: Option<String>,
    /// The group's master times its opacity, 0 to 1.
    pub opacity: f32,
    pub blend: xhape_project::vj::Blend,
    /// A mixer graph that mixes the group in place of `blend`.
    pub mixer: Option<xhape_project::vj::LayerMixer>,
    /// For the mix of a transition on a layer: the mixer graph that mixes the clip leaving with
    /// the one arriving, and how far the transition is.
    pub transition: Option<TransitionMix>,
    /// The group's effects, without the bypassed ones, the first applied first.
    pub effects: Vec<xhape_project::vj::Effect>,
    pub effects_wet: f32,
}

/// A mixer graph mixing the two clips of a transition, with the layer's values of its controls.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionMix {
    pub mixer: xhape_project::vj::LayerMixer,
    /// 0 to 1: what the graph's Transition node gives.
    pub progress: f32,
}

/// The rate and length of a video, which the mapping needs; `None` when it could not be read.
pub type Probe<'a> = &'a dyn Fn(&str) -> Option<(Rate, u64)>;

/// The time from the origin at the frame `position` of `timeline`.
fn seconds_at(rate: FrameRate, position: u64) -> f64 {
    let (num, den) = rate.fraction();
    position as f64 * den as f64 / num as f64
}

/// The beats `timeline` has counted at the frame `position`, which effects and texts follow.
pub fn beats_at(timeline: &Timeline, position: u64) -> f64 {
    let seconds = seconds_at(timeline.timecode.frame_rate, position);
    TempoMap::of(timeline).quarters_at(seconds)
}

/// What the video tracks of `timeline` show for `cue`, the topmost first: tracks higher in the
/// timeline cover the ones below. A muted track shows nothing. Where clips of one track overlap,
/// the one that starts later is on top, as when a clip is dropped over another; the clip under it on
/// the track shows through while it fades, which cross-fades the two, and through a text or the effects.
pub fn layers(timeline: &Timeline, cue: Cue, probe: Probe<'_>) -> Vec<Layer> {
    let Cue::At(position) = cue else {
        return Vec::new();
    };
    let rate: FrameRate = timeline.timecode.frame_rate;
    let beats = beats_at(timeline, position);
    let time = |frames: u64| Duration::from_secs_f64(seconds_at(rate, frames));
    timeline
        .playing()
        .flat_map(|track| {
            let TrackKind::Video { clips } = &track.kind else {
                return Vec::new();
            };
            // Reversed, so that of two clips starting together the later in the list stays on top.
            let mut showing: Vec<(u64, Layer)> = clips
                .iter()
                .rev()
                .filter_map(|clip| {
                    let into = position.checked_sub(clip.start)?;
                    let (frame, length) = if clip.text.is_some() {
                        let length = clip.played_frames(0);
                        // Its time is the one since it came in.
                        (
                            (into < length).then(|| time(into).as_millis() as u64)?,
                            length,
                        )
                    } else {
                        let (video, frames) = probe(&clip.asset)?;
                        (
                            source_frame(clip, position, rate, video, frames)?,
                            clip.played_frames(timeline_frames(frames, video, rate)),
                        )
                    };
                    Some((
                        clip.start,
                        Layer {
                            track: track.id.clone(),
                            clip: clip.id.clone(),
                            asset: clip.asset.clone(),
                            frame,
                            flow: None,
                            generator: clip.text.as_ref().map(|text| text.generator()),
                            // The picture of a text is as large as the composition.
                            fit: if clip.text.is_some() {
                                VideoFit::Stretch
                            } else {
                                clip.fit
                            },
                            opacity: opacity(clip, position, length),
                            blend: Default::default(),
                            mixer: None,
                            clip_transform: transform(clip, position),
                            layer_transform: Default::default(),
                            crop: [0.0; 4],
                            effects: active_effects(&clip.effects).cloned().collect(),
                            effect_mix: None,
                            elapsed: time(clip.offset + into),
                            length: time(length),
                            beats,
                            group: None,
                        },
                    ))
                })
                .collect();
            showing.sort_by_key(|(start, _)| std::cmp::Reverse(*start));
            // The latest clip, and the ones under it down to the first that hides the rest.
            let hides = |layer: &Layer| {
                layer.opacity >= 1.0 && layer.generator.is_none() && layer.effects.is_empty()
            };
            let last = showing.iter().position(|(_, layer)| hides(layer));
            showing.truncate(last.map_or(showing.len(), |last| last + 1));
            showing
                .into_iter()
                .map(|(_, layer)| layer)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Where `position` is in the curves of `clip`.
fn tick(clip: &VideoClip, position: u64) -> f64 {
    let into = position.saturating_sub(clip.start);
    ((clip.offset + into) * xhape_project::ENVELOPE_TICKS_PER_FRAME) as f64
}

/// Where the picture of `clip` is at `position`, over the place its fit gives it.
fn transform(clip: &VideoClip, position: u64) -> xhape_project::vj::Transform {
    let at = |of: ClipCurve| of.at(clip.picture(of), tick(clip, position));
    xhape_project::vj::Transform {
        scale: at(ClipCurve::Scale),
        // Up is up on the curve; the composition counts down from its top.
        position: [at(ClipCurve::X), -at(ClipCurve::Y)],
        rotation: at(ClipCurve::Rotation),
        ..Default::default()
    }
}

/// How much of `clip`, which lasts `length` frames of the timeline, shows at `position`: it rises
/// from 0 on its first frame over its fade in and falls to 0 on its last frame over its fade out, each along its curve,
/// times the opacity drawn over it.
pub fn opacity(clip: &VideoClip, position: u64, length: u64) -> f32 {
    let into = position.saturating_sub(clip.start);
    let ramp = |frames: u64, fade: u64, curve: xhape_project::FadeCurve| {
        if fade == 0 {
            1.0
        } else {
            curve.shape((frames as f32 / fade as f32).min(1.0))
        }
    };
    ramp(into, clip.fade_in, clip.fade_in_curve)
        * ramp(
            length.saturating_sub(into + 1),
            clip.fade_out,
            clip.fade_out_curve,
        )
        * ClipCurve::Opacity.at(&clip.opacity, tick(clip, position))
}

/// The clips of `timeline` that start within `ahead` frames after `position`, with the first frame
/// each will show: opening their files early means that frame is ready when they start.
pub fn upcoming(timeline: &Timeline, position: u64, ahead: u64, probe: Probe<'_>) -> Vec<Layer> {
    let rate = timeline.timecode.frame_rate;
    timeline
        .playing()
        .flat_map(|track| match &track.kind {
            TrackKind::Video { clips } => clips.iter().map(|clip| (track, clip)).collect(),
            _ => Vec::new(),
        })
        .filter(|(_, clip)| {
            clip.text.is_none() && clip.start > position && clip.start - position <= ahead
        })
        .filter_map(|(track, clip)| {
            let (video, frames) = probe(&clip.asset)?;
            Some(Layer {
                track: track.id.clone(),
                clip: clip.id.clone(),
                asset: clip.asset.clone(),
                frame: source_frame(clip, clip.start, rate, video, frames)?,
                flow: None,
                generator: None,
                fit: clip.fit,
                opacity: 0.0,
                blend: Default::default(),
                mixer: None,
                clip_transform: Default::default(),
                layer_transform: Default::default(),
                crop: [0.0; 4],
                effects: Vec::new(),
                effect_mix: None,
                elapsed: Default::default(),
                length: Default::default(),
                beats: 0.0,
                group: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use xhape_project::{Track, VideoClip};

    use super::*;

    fn clip(id: &str, start: u64, length: Option<u64>) -> VideoClip {
        VideoClip {
            id: id.into(),
            asset: "v".into(),
            start,
            name: None,
            offset: 0,
            length,
            fit: Default::default(),
            fade_in: 0,
            fade_out: 0,
            fade_in_curve: Default::default(),
            fade_out_curve: Default::default(),
            envelope: Vec::new(),
            opacity: Vec::new(),
            ..Default::default()
        }
    }

    fn track(id: &str, muted: bool, clips: Vec<VideoClip>) -> Track {
        Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: id.into(),
            name: id.into(),
            muted,
            gain_db: None,
            color: None,
            kind: TrackKind::Video { clips },
        }
    }

    fn timeline(tracks: Vec<Track>) -> Timeline {
        let mut timeline = Timeline::new("Show", FrameRate::Fps25);
        timeline.tracks = tracks;
        timeline
    }

    /// Every video is a 25 fps file of 100 frames.
    fn probe(_: &str) -> Option<(Rate, u64)> {
        Some((Rate::new(25, 1), 100))
    }

    fn ids(layers: &[Layer]) -> Vec<(&str, u64)> {
        layers.iter().map(|l| (l.clip.as_str(), l.frame)).collect()
    }

    #[test]
    fn a_picture_should_follow_the_curves_of_its_place_size_and_turn() {
        let point = |frame: u64, value| xhape_project::CurvePoint {
            at: frame * 1000,
            value,
            curve: Default::default(),
        };
        let mut moving = clip("c", 10, None);
        moving.offset = 20;
        // Counted from the start of the file: these are 0 and 10 frames into the clip.
        moving.motion.x = vec![point(20, 0.0), point(30, 0.5)];
        moving.motion.y = vec![point(0, 0.25)];
        moving.motion.rotation = vec![point(0, 90.0)];
        let timeline = timeline(vec![track("t", false, vec![moving])]);
        let shown = layers(&timeline, Cue::At(15), &probe);
        let place = shown[0].clip_transform;
        assert_eq!(place.position, [0.25, -0.25], "up is up");
        assert_eq!((place.scale, place.rotation), (1.0, 90.0));
    }

    fn text(id: &str, start: u64, length: u64) -> VideoClip {
        VideoClip {
            asset: String::new(),
            text: Some(xhape_project::ClipText {
                text: "Hello".into(),
                ..Default::default()
            }),
            ..clip(id, start, Some(length))
        }
    }

    #[test]
    fn a_text_should_be_made_over_what_is_under_it_with_its_own_time() {
        let mut title = text("title", 10, 50);
        title.offset = 100;
        let mut timeline = timeline(vec![track("t", false, vec![clip("video", 0, None), title])]);
        timeline.tempo.bpm = 60.0;
        let shown = layers(&timeline, Cue::At(35), &probe);
        assert_eq!(ids(&shown), [("title", 1000), ("video", 35)]);
        assert!(shown[0].generator.is_some() && shown[1].generator.is_none());
        assert_eq!(shown[0].length, Duration::from_secs(2));
        assert_eq!(shown[0].beats, 1.4);
        assert_eq!(
            ids(&layers(&timeline, Cue::At(60), &probe)),
            [("video", 60)]
        );
        assert!(upcoming(&timeline, 0, 30, &probe).is_empty());
    }

    #[test]
    fn effects_should_go_on_through_a_cut_and_leave_out_the_skipped_ones() {
        let effect = |id: &str, bypass| {
            let json = serde_json::json!({ "id": id, "bypass": bypass, "effect": "invert", "amount": 1.0 });
            serde_json::from_value::<xhape_project::vj::Effect>(json).unwrap()
        };
        let mut half = clip("half", 25, Some(50));
        half.offset = 25;
        half.effects = vec![effect("a", false), effect("b", true)];
        let timeline = timeline(vec![track("t", false, vec![clip("under", 0, None), half])]);
        let shown = layers(&timeline, Cue::At(50), &probe);
        assert_eq!(ids(&shown), [("half", 50), ("under", 50)]);
        assert_eq!(shown[0].effects, [effect("a", false)]);
        assert_eq!(shown[0].elapsed, Duration::from_secs(2));
    }

    #[test]
    fn stopped_should_show_black() {
        let timeline = timeline(vec![track("t", false, vec![clip("a", 0, None)])]);
        assert!(layers(&timeline, Cue::Black, &probe).is_empty());
    }

    #[test]
    fn higher_tracks_should_cover_lower_ones_and_muted_tracks_show_nothing() {
        let timeline = timeline(vec![
            track("top", false, vec![clip("a", 10, None)]),
            track("muted", true, vec![clip("b", 0, None)]),
            track("bottom", false, vec![clip("c", 0, None)]),
        ]);
        assert_eq!(ids(&layers(&timeline, Cue::At(5), &probe)), [("c", 5)]);
        assert_eq!(
            ids(&layers(&timeline, Cue::At(15), &probe)),
            [("a", 5), ("c", 15)]
        );
    }

    #[test]
    fn the_later_clip_should_win_where_clips_of_a_track_overlap() {
        let timeline = timeline(vec![track(
            "t",
            false,
            vec![clip("late", 20, None), clip("early", 0, None)],
        )]);
        assert_eq!(
            ids(&layers(&timeline, Cue::At(19), &probe)),
            [("early", 19)]
        );
        assert_eq!(ids(&layers(&timeline, Cue::At(20), &probe)), [("late", 0)]);
    }

    #[test]
    fn a_fade_should_rise_from_nothing_and_fall_back_to_nothing() {
        let mut faded = clip("c", 10, Some(20));
        (faded.fade_in, faded.fade_out) = (4, 10);
        let at = |position| opacity(&faded, position, 20);
        assert_eq!(
            [at(10), at(11), at(12), at(14), at(18)],
            [0.0, 0.25, 0.5, 1.0, 1.0]
        );
        // The last frame (29) is black, five frames before it half way.
        assert_eq!([at(29), at(24), at(19)], [0.0, 0.5, 1.0]);
    }

    #[test]
    fn a_fade_should_follow_its_curve() {
        let mut faded = clip("c", 10, Some(20));
        faded.fade_in = 10;
        faded.fade_in_curve = xhape_project::FadeCurve::Exponential;
        // Half way up the fade the exponential curve is a quarter of the way, not a half.
        assert_eq!(opacity(&faded, 15, 20), 0.25);
    }

    #[test]
    fn the_opacity_drawn_over_a_clip_should_multiply_its_fade_and_follow_the_video() {
        let point = |at, value| xhape_project::CurvePoint {
            at,
            value,
            curve: Default::default(),
        };
        let mut drawn = clip("c", 10, Some(20));
        drawn.offset = 5;
        drawn.opacity = vec![point(5_000, 1.0), point(15_000, 0.0)];
        // The points count from the start of the video, which the clip enters at its fifth frame.
        assert_eq!(opacity(&drawn, 10, 20), 1.0);
        assert_eq!(opacity(&drawn, 15, 20), 0.5);
        assert_eq!(opacity(&drawn, 25, 20), 0.0);
        drawn.fade_in = 10;
        assert_eq!(opacity(&drawn, 15, 20), 0.25);
    }

    #[test]
    fn a_fading_clip_should_show_the_clip_under_it_on_its_track() {
        let mut late = clip("late", 10, Some(20));
        late.fade_in = 10;
        let timeline = timeline(vec![track("v", false, vec![clip("early", 0, None), late])]);
        let shown = layers(&timeline, Cue::At(15), &probe);
        assert_eq!(ids(&shown), [("late", 5), ("early", 15)]);
        assert_eq!((shown[0].opacity, shown[1].opacity), (0.5, 1.0));
        // Faded in, it covers the other alone.
        assert_eq!(ids(&layers(&timeline, Cue::At(20), &probe)), [("late", 10)]);
    }

    #[test]
    fn a_clip_should_disappear_after_its_length_or_the_end_of_its_video() {
        let timeline = timeline(vec![
            track("t1", false, vec![clip("short", 0, Some(10))]),
            track("t2", false, vec![clip("whole", 0, None)]),
        ]);
        assert_eq!(
            ids(&layers(&timeline, Cue::At(10), &probe)),
            [("whole", 10)]
        );
        assert!(layers(&timeline, Cue::At(100), &probe).is_empty());
    }

    #[test]
    fn a_video_that_cannot_be_probed_should_show_nothing() {
        let timeline = timeline(vec![track("t", false, vec![clip("a", 0, None)])]);
        assert!(layers(&timeline, Cue::At(0), &|_| None).is_empty());
    }

    #[test]
    fn upcoming_should_list_clips_starting_within_the_window_with_their_first_frame() {
        let mut later = clip("later", 50, None);
        later.offset = 7;
        let timeline = timeline(vec![track(
            "t",
            false,
            vec![clip("now", 0, None), clip("soon", 30, None), later],
        )]);
        assert_eq!(ids(&upcoming(&timeline, 10, 30, &probe)), [("soon", 0)]);
        assert_eq!(
            ids(&upcoming(&timeline, 20, 30, &probe)),
            [("soon", 0), ("later", 7)]
        );
    }
}
