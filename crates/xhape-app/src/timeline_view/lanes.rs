//! The lanes of a timeline as the window draws them: each track's items sorted, and the few of them
//! that are in the viewport put into a fixed pool of slots.
//!
//! The window holds a pool of slots per lane and never more: an item is always in slot `index % pool`,
//! so a scroll only writes the slots of the items that enter or leave (and a zoom those in view). Items
//! are in content pixels, the scroll is one property of the window. A block narrower than [`LOD_PX`]
//! normally has no detail; when more items are in view than the pool holds, neighbours merge into one block.

use std::collections::HashMap;
use std::sync::Arc;

use xhape_project::{
    Bezier, ClipCurve, CurvePoint, EnvCurve, MidiMessage, Motion, Speed, Timeline, TrackKind,
    VoiceStatus,
};

use super::blocks::{self, Bend, CurveStrip, Geometry, Handle};
use super::scale::frame_x;
use super::tiles::{Peaks, Strip, TileReq, slice};

pub const RULER_H: f64 = 34.0;
pub const MARKER_RAIL_H: f64 = 22.0;
pub const CONTROL_RAIL_H: f64 = 28.0;
pub const AUDIO_LANE_H: f64 = 120.0;
pub const NOTES_LANE_H: f64 = 64.0;
/// A collapsed track of any kind: its name, and its clips without handles or curves.
pub const COLLAPSED_LANE_H: f64 = 36.0;
/// Room past the last item, so there is always somewhere to drop the next one.
const TAIL: f64 = 1.15;
const MIN_SECONDS: f64 = 120.0;
/// Length shown for a clip whose media has not been read yet.
const GUESS_SECONDS: f64 = 10.0;
/// Small blocks omit detail, except for individual voice takes which are often short.
pub const LOD_PX: f64 = 30.0;
/// What a clip's box leaves of its lane: 6 px above and below.
pub const CLIP_INSET: f64 = 12.0;
/// The least a clip is drawn wide.
const MIN_CLIP_PX: f64 = 24.0;
/// How far an event's tag reaches past its line, for finding the ones that touch the view.
const TAG_REACH_PX: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Audio,
    Video,
    Notes,
    Midi,
    Osc,
    Dmx,
    Voice,
}

impl Kind {
    /// Audio and video lanes are tall and carry a fader.
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Audio | Self::Video | Self::Voice)
    }

    /// The items are boxes as long as their media; the others are a line with a tag.
    pub fn is_clip(self) -> bool {
        matches!(self, Self::Audio | Self::Video)
    }
}

/// What the window knows of the media a clip plays: its length and picture, or that it is offline.
#[derive(Debug, Clone, Default)]
pub struct AudioMedia {
    pub seconds: Option<f64>,
    pub peaks: Option<Arc<Peaks>>,
    pub offline: bool,
}

#[derive(Debug, Clone, Default)]
pub struct VideoMedia {
    pub frames: u64,
    pub rate: (u32, u32),
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub strip: Option<Arc<Strip>>,
    pub offline: bool,
}

/// What the operator's view of an order says of it: its status and, when it has audio, where it plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceMedia {
    pub status: VoiceStatus,
    /// First frame and length in frames of the generated audio, none when there is none (or it starts before the origin).
    pub range: Option<(f64, f64)>,
    pub before_origin: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Media {
    pub audio: HashMap<String, AudioMedia>,
    pub video: HashMap<String, VideoMedia>,
    /// By the id of the order.
    pub voice: HashMap<String, VoiceMedia>,
}

/// One clip, note or event of a lane. Frames count from the timeline's origin.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    /// The id of the clip, note, event or order in the project.
    pub id: String,
    pub start: f64,
    /// The order's frame can be the end of its audio, independently of the visible start.
    pub voice_anchor: Option<u64>,
    pub len: f64,
    pub label: String,
    /// The second part of the label: a tempo, the picture size, an address.
    pub detail: String,
    pub asset: Option<String>,
    pub offset_frames: u64,
    /// How fast it plays its file: `offset_frames` and the points are in frames as they are played.
    pub speed: Speed,
    /// Voice trims have sample precision, even when shorter than one timeline frame.
    pub wave_start_seconds: f64,
    pub offline: bool,
    /// A note that lasts: drawn as a box as long as it lasts.
    pub timed: bool,
    /// The volume and the opacity drawn over a clip, by position in its file; only a video clip has opacity and motion.
    pub envelope: Vec<CurvePoint>,
    pub opacity: Vec<CurvePoint>,
    pub motion: Motion,
    /// A video clip whose sound is known: it shows under the picture.
    pub sound: bool,
    /// The state of a voice order: 1 no audio yet, 2 synced, 3 outdated; 0 for the rest.
    pub state: u8,
}

impl Item {
    /// The points of a curve drawn over the clip.
    pub fn points(&self, of: ClipCurve) -> &[CurvePoint] {
        match of {
            ClipCurve::Volume => &self.envelope,
            ClipCurve::Opacity => &self.opacity,
            ClipCurve::X => &self.motion.x,
            ClipCurve::Y => &self.motion.y,
            ClipCurve::Scale => &self.motion.scale,
            ClipCurve::Rotation => &self.motion.rotation,
        }
    }

    pub fn points_mut(&mut self, of: ClipCurve) -> &mut Vec<CurvePoint> {
        match of {
            ClipCurve::Volume => &mut self.envelope,
            ClipCurve::Opacity => &mut self.opacity,
            ClipCurve::X => &mut self.motion.x,
            ClipCurve::Y => &mut self.motion.y,
            ClipCurve::Scale => &mut self.motion.scale,
            ClipCurve::Rotation => &mut self.motion.rotation,
        }
    }

    /// Bends the stretch of a curve from the point `from`, as it is drawn while a handle is dragged.
    pub fn bend(&mut self, of: ClipCurve, from: usize, bezier: Bezier) {
        if let Some(point) = self.points_mut(of).get_mut(from) {
            point.curve = EnvCurve::Bezier(bezier);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Lane {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub color: Option<[u8; 3]>,
    pub muted: bool,
    pub solo: bool,
    /// It does not play: it is muted, or another track is in solo.
    pub silent: bool,
    /// Its items cannot be edited.
    pub locked: bool,
    pub collapsed: bool,
    /// The curve drawn over the pictures of its clips, and its name when it is not the opacity.
    pub picture: (ClipCurve, String),
    pub gain_db: f32,
    pub y: f64,
    pub h: f64,
    pub items: Vec<Item>,
    /// The latest end among the items up to each one, so the first item that reaches a frame is found
    /// by a binary search even when a long one starts early.
    ends: Vec<f64>,
}

impl Lane {
    /// Whether its items are picked with others and moved: the orders of the voice operator are picked alone, and so
    /// are the items of a locked track, to look at them.
    pub fn movable(&self) -> bool {
        self.kind != Kind::Voice && !self.locked
    }

    /// Frame of the first item that can reach `frame` and one past the last that starts by `to`.
    pub fn span(&self, from: f64, to: f64) -> std::ops::Range<usize> {
        let lo = self.ends.partition_point(|end| *end < from);
        let hi = self.items.partition_point(|item| item.start <= to);
        lo..hi.max(lo)
    }

    /// The box of a clip of this lane, for what is drawn over it; none for the other items.
    pub fn geometry(&self, item: &Item, px: f64) -> Option<Geometry> {
        self.kind.is_clip().then(|| Geometry {
            width: (item.len * px).max(MIN_CLIP_PX),
            height: self.h - CLIP_INSET,
            px,
            offset: item.offset_frames as f64,
        })
    }

    /// The curves drawn over a clip of this lane, each with its points and the part of the box it takes; none for the
    /// other items or in a collapsed track.
    pub fn curves<'a>(&self, item: &'a Item, px: f64) -> Vec<(CurveStrip, &'a [CurvePoint])> {
        let Some(g) = self.geometry(item, px).filter(|_| !self.collapsed) else {
            return Vec::new();
        };
        let strip = |of, top, height| CurveStrip {
            of,
            top,
            g: Geometry { height, ..g },
        };
        if self.kind == Kind::Audio {
            return vec![(strip(ClipCurve::Volume, 0.0, g.height), &item.envelope[..])];
        }
        let sound = if item.sound {
            sound_height(self.h)
        } else {
            0.0
        };
        let picture = g.height - sound;
        let mut curves = vec![(
            strip(self.picture.0, 0.0, picture),
            item.points(self.picture.0),
        )];
        if item.sound {
            curves.push((strip(ClipCurve::Volume, picture, sound), &item.envelope[..]));
        }
        curves
    }

    /// The handles shown over the clip `item` while it is selected: those on both sides of the point `chosen` of a
    /// curve.
    pub fn bends(&self, item: &Item, px: f64, chosen: Option<(ClipCurve, usize)>) -> Vec<Bend> {
        let Some((of, at)) = chosen else {
            return Vec::new();
        };
        self.curves(item, px)
            .iter()
            .filter(|(strip, _)| strip.of == of)
            .flat_map(|(strip, points)| {
                (at.saturating_sub(1)..=at).filter_map(|from| {
                    let stretch = strip.stretch(points, from)?;
                    Some((of, from, stretch, strip.handles(points, from)?))
                })
            })
            .filter(|(_, _, stretch, _)| stretch.wide_enough())
            .collect()
    }

    /// The grip of the clip `item`, which is selected, under (`x`, `y`) pixels from the top left of its box, if any.
    pub fn grip(
        &self,
        item: &Item,
        px: f64,
        at: (f64, f64),
        chosen: Option<(ClipCurve, usize)>,
    ) -> Option<Handle> {
        if self.locked {
            return None;
        }
        let grip = blocks::handle_at(&self.curves(item, px), item.len, at);
        // On top of a point the handle is taken only when it is the nearer one.
        let taken = grip.map_or(f64::INFINITY, |(_, far)| far);
        blocks::bend_at(&self.bends(item, px, chosen), at)
            .filter(|(_, far)| *far < taken)
            .or(grip)
            .map(|(handle, _)| handle)
    }

    /// How many slots the window keeps for this lane.
    pub fn pool(&self) -> usize {
        self.items.len().next_power_of_two().clamp(4, 256)
    }
}

/// The lower part of a video clip that shows its sound, in a lane `lane_h` tall.
fn sound_height(lane_h: f64) -> f64 {
    ((lane_h - 14.0) * 0.4).round()
}

/// The words the lanes print, from the language of the window.
pub struct Words<'a> {
    pub say: &'a dyn Fn(&str) -> String,
}

#[derive(Debug, Clone)]
pub struct Lanes {
    /// Real frames a second and the count a second the timecode shows.
    pub fps: f64,
    pub nominal_fps: u64,
    pub start: u64,
    pub lanes: Vec<Lane>,
    /// The last frame any item reaches.
    pub end: f64,
    /// Height of all the lanes.
    pub rows_h: f64,
    /// Where each item is, by id: the lane and the index in its items.
    pub index: HashMap<String, (usize, usize)>,
}

/// How fast a clip plays, when it is not as recorded: "125 %".
fn speed_text(speed: Speed) -> String {
    if speed == Speed::default() {
        return String::new();
    }
    percent(speed)
}

/// A speed as it is read, to a hundredth of a percent.
pub fn percent(speed: Speed) -> String {
    format!("{} %", (speed.ratio() * 10_000.0).round() / 100.0)
}

/// The tempo a song has at the speed its clip plays it.
pub fn heard_bpm(bpm: f64, speed: Speed) -> f64 {
    (bpm * speed.ratio() * 100.0).round() / 100.0
}

pub fn hex(color: &str) -> Option<[u8; 3]> {
    let digits = color.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn midi_tag(message: &MidiMessage) -> &'static str {
    match message {
        MidiMessage::NoteOn { .. } => "event.tag.noteOn",
        MidiMessage::NoteOff { .. } => "event.tag.noteOff",
        MidiMessage::ControlChange { .. } => "event.tag.controlChange",
        MidiMessage::ProgramChange { .. } => "event.tag.programChange",
        MidiMessage::Msc { .. } => "event.tag.msc",
        MidiMessage::SysEx { .. } => "event.tag.sysEx",
    }
}

fn gain_text(db: f32) -> String {
    if db == 0.0 {
        String::new()
    } else {
        format!("{}{} dB", if db > 0.0 { "+" } else { "" }, db)
    }
}

impl Lanes {
    /// Draws the curve `of`, called `name`, over the pictures of the video clips.
    pub fn show(&mut self, of: ClipCurve, name: &str) {
        let name = if of == ClipCurve::Opacity { "" } else { name };
        for lane in &mut self.lanes {
            lane.picture = (of, name.to_owned());
        }
    }

    /// The lanes of `timeline`; `assets` name the media, `media` says what is known of it.
    pub fn build(
        timeline: &Timeline,
        audio_names: &HashMap<String, (String, Option<f64>)>,
        video_names: &HashMap<String, String>,
        media: &Media,
        words: &Words,
    ) -> Self {
        let rate = timeline.timecode.frame_rate;
        let (num, den) = rate.fraction();
        let fps = num as f64 / den as f64;
        let nominal_fps = u64::from(rate.nominal_fps());
        let guess = GUESS_SECONDS * nominal_fps as f64;
        let mut lanes = Vec::new();
        let (mut y, mut end) = (0.0, 0.0f64);
        for track in &timeline.tracks {
            let mut items = Vec::new();
            let kind = match &track.kind {
                TrackKind::Audio { clips } => {
                    for clip in clips {
                        let info = media.audio.get(&clip.asset);
                        let (name, bpm) = audio_names
                            .get(&clip.asset)
                            .cloned()
                            .unwrap_or((clip.asset.clone(), None));
                        let len = clip.length.map_or_else(
                            || {
                                info.and_then(|m| m.seconds).map_or(guess, |s| {
                                    clip.played_frames((s * fps).round() as u64) as f64
                                })
                            },
                            |l| l as f64,
                        );
                        let detail = [
                            bpm.map(|b| format!("{} BPM", heard_bpm(b, clip.speed)))
                                .unwrap_or_default(),
                            speed_text(clip.speed),
                            gain_text(clip.gain_db),
                        ]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("  ");
                        items.push(Item {
                            id: clip.id.clone(),
                            start: clip.start as f64,
                            voice_anchor: None,
                            len,
                            label: clip.name.clone().unwrap_or(name),
                            detail,
                            asset: Some(clip.asset.clone()),
                            offset_frames: clip.offset,
                            speed: clip.speed,
                            wave_start_seconds: clip.offset as f64 / fps * clip.speed.ratio(),
                            offline: info.is_some_and(|m| m.offline),
                            timed: false,
                            envelope: clip.envelope.iter().map(Into::into).collect(),
                            opacity: Vec::new(),
                            motion: Motion::default(),
                            sound: false,
                            state: 0,
                        });
                    }
                    Kind::Audio
                }
                TrackKind::Video { clips } => {
                    for clip in clips {
                        let info = media.video.get(&clip.asset);
                        let len = clip.length.map_or_else(
                            || {
                                info.filter(|v| v.rate.0 > 0).map_or(guess, |v| {
                                    let video_fps =
                                        f64::from(v.rate.0) / f64::from(v.rate.1.max(1));
                                    let all = v.frames as f64 / video_fps * fps;
                                    clip.played_frames((all - 1e-6).ceil() as u64) as f64
                                })
                            },
                            |l| l as f64,
                        );
                        let detail = info
                            .filter(|v| v.width > 0)
                            .map(|v| format!("{}×{} {}", v.width, v.height, v.codec))
                            .unwrap_or_default();
                        let effects = match clip.effects.len() {
                            0 => String::new(),
                            count => format!("fx {count}"),
                        };
                        let detail = [detail, speed_text(clip.speed), effects]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join("  ");
                        let name = match &clip.text {
                            Some(text) => text.title().to_owned(),
                            None => video_names
                                .get(&clip.asset)
                                .cloned()
                                .unwrap_or(clip.asset.clone()),
                        };
                        items.push(Item {
                            id: clip.id.clone(),
                            start: clip.start as f64,
                            len,
                            label: clip.name.clone().unwrap_or(name),
                            detail,
                            // A text has no file.
                            asset: clip.text.is_none().then(|| clip.asset.clone()),
                            offset_frames: clip.offset,
                            speed: clip.speed,
                            wave_start_seconds: clip.offset as f64 / fps * clip.speed.ratio(),
                            offline: info.is_some_and(|v| v.offline),
                            envelope: clip.envelope.iter().map(Into::into).collect(),
                            opacity: clip.opacity.clone(),
                            motion: clip.motion.clone(),
                            sound: media
                                .audio
                                .get(&crate::video::files::audio_key(&clip.asset))
                                .is_some_and(|m| m.peaks.is_some()),
                            ..Item::default()
                        });
                    }
                    Kind::Video
                }
                TrackKind::Notes { notes } => {
                    for note in notes {
                        // The box has room for one line; the panel shows them all.
                        let text = note
                            .text
                            .lines()
                            .find(|line| !line.trim().is_empty())
                            .unwrap_or("")
                            .to_owned();
                        items.push(Item {
                            id: note.id.clone(),
                            start: note.at as f64,
                            len: note.length.unwrap_or(0) as f64,
                            label: if text.trim().is_empty() {
                                (words.say)("note.empty")
                            } else {
                                text
                            },
                            detail: String::new(),
                            timed: note.length.is_some(),
                            ..Item::default()
                        });
                    }
                    Kind::Notes
                }
                TrackKind::Midi { events, .. } => {
                    for event in events {
                        items.push(point(
                            &event.id,
                            event.at,
                            (words.say)(midi_tag(&event.message)),
                            "",
                        ));
                    }
                    Kind::Midi
                }
                TrackKind::Osc { events, .. } => {
                    for event in events {
                        items.push(point(
                            &event.id,
                            event.at,
                            (words.say)("event.tag.osc"),
                            &event.address,
                        ));
                    }
                    Kind::Osc
                }
                TrackKind::Dmx { scenes, .. } => {
                    for scene in scenes {
                        let mut item = point(
                            &scene.id,
                            scene.at,
                            (words.say)("event.tag.dmx"),
                            &scene.name,
                        );
                        item.len = scene.fade as f64;
                        items.push(item);
                    }
                    Kind::Dmx
                }
                TrackKind::Operator { orders, .. } => {
                    for order in orders {
                        let view = media.voice.get(&order.id);
                        let status = view.map_or(VoiceStatus::Ungenerated, |v| v.status);
                        let mut item = point(
                            &order.id,
                            order.at,
                            if order.dialogue.trim().is_empty() {
                                (words.say)("voice.empty")
                            } else {
                                order.dialogue.clone()
                            },
                            "",
                        );
                        let (state, key) = match status {
                            VoiceStatus::Ungenerated => (1, "voice.status.ungenerated"),
                            VoiceStatus::Synced => (2, "voice.status.synced"),
                            VoiceStatus::Stale => (3, "voice.status.stale"),
                        };
                        item.state = state;
                        item.voice_anchor = Some(order.at);
                        item.detail = (words.say)(key);
                        if let Some(view) = view {
                            if view.before_origin {
                                item.detail = format!(
                                    "{} · {}",
                                    item.detail,
                                    (words.say)("voice.positionInvalid")
                                );
                            }
                            if let Some((start, length)) = view.range.filter(|r| r.1 > 0.0) {
                                (item.start, item.len, item.timed) = (start, length, true);
                                if let Some(take) = &order.generated {
                                    item.asset = Some(take.asset.clone());
                                    item.wave_start_seconds = order.trim_start as f64
                                        / f64::from(xhape_core::ENGINE_RATE);
                                    item.offline =
                                        media.audio.get(&take.asset).is_some_and(|m| m.offline);
                                }
                            }
                        }
                        items.push(item);
                    }
                    Kind::Voice
                }
            };
            items.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut latest = 0.0f64;
            let ends: Vec<f64> = items
                .iter()
                .map(|item| {
                    latest = latest.max(item.start + item.len);
                    latest
                })
                .collect();
            for item in &items {
                end = end.max(item.start + if item.len > 0.0 { item.len } else { 25.0 });
            }
            let h = if track.collapsed {
                COLLAPSED_LANE_H
            } else if kind.is_audio() {
                AUDIO_LANE_H
            } else {
                NOTES_LANE_H
            };
            lanes.push(Lane {
                id: track.id.clone(),
                name: track.name.clone(),
                kind,
                color: track.color.as_deref().and_then(hex),
                muted: track.muted,
                solo: track.solo,
                silent: !timeline.plays(track),
                locked: track.locked,
                collapsed: track.collapsed,
                picture: (ClipCurve::Opacity, String::new()),
                gain_db: track.gain_db.unwrap_or(0.0),
                y,
                h,
                items,
                ends,
            });
            y += h;
        }
        let index = lanes
            .iter()
            .enumerate()
            .flat_map(|(l, lane)| {
                lane.items
                    .iter()
                    .enumerate()
                    .map(move |(i, item)| (item.id.clone(), (l, i)))
            })
            .collect();
        Self {
            fps,
            nominal_fps,
            start: timeline.timecode.start,
            lanes,
            end,
            rows_h: y,
            index,
        }
    }

    /// Width of the lanes in pixels: the content and a tail, never less than two minutes.
    pub fn content_width(&self, px: f64, view_width: f64) -> f64 {
        let frames = (self.end * TAIL).max(MIN_SECONDS * self.nominal_fps as f64);
        (frames * px).ceil().max(view_width)
    }
}

fn point(id: &str, at: u64, label: String, detail: &str) -> Item {
    Item {
        id: id.to_owned(),
        start: at as f64,
        label,
        detail: detail.to_owned(),
        ..Item::default()
    }
}

/// What of the lanes is on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Pixels a frame is wide.
    pub px: f64,
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// Size of the lanes' viewport.
    pub width: f64,
    pub height: f64,
    /// Device pixels a logical one, for the tiles.
    pub scale: u32,
}

/// A picture over a block, in the block's own pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub req: TileReq,
    pub x: f64,
    pub y: f64,
}

/// What a slot of the pool shows. `shown` false is an empty slot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slot {
    pub shown: bool,
    /// The item the slot shows; empty for a merged block.
    pub id: String,
    pub kind: Kind,
    /// Items merged into one plain block, for a lane too busy to draw each.
    pub dense: bool,
    /// Plain colour only: the block is too narrow for words.
    pub lod: bool,
    pub x: f64,
    /// 0 is as wide as the label.
    pub w: f64,
    pub label: String,
    pub detail: String,
    pub offline: bool,
    pub timed: bool,
    /// Set by the window, which holds the selection and knows where the pointer is.
    pub selected: bool,
    pub hot: bool,
    pub wave: Option<Layer>,
    pub thumbs: Option<Layer>,
    /// What is drawn over a clip, in the pixels of its box: the lines and the points of its curves, and the middle of
    /// the grips that make a fade.
    pub curves: Vec<Vec<(f64, f64)>>,
    /// What is under those lines, darkened: over the picture and over the waveform.
    pub picture_shade: Vec<(f64, f64)>,
    pub sound_shade: Vec<(f64, f64)>,
    pub points: Vec<(f64, f64)>,
    /// The point that was pressed last, which the keys act on. Set by the window, like `selected`.
    pub chosen: Vec<(f64, f64)>,
    /// The flat lines of the curves with no points yet, shown while the clip is selected.
    pub idle: Vec<Vec<(f64, f64)>>,
    /// The bands of an offline clip, in the pixels of its box.
    pub stripes: Vec<[(f64, f64); 2]>,
    pub fades: Vec<(f64, f64)>,
    /// The handles that bend its lines, each with the end it leaves from. Set by the window, like `selected`.
    pub bends: Vec<[[(f64, f64); 2]; 2]>,
    /// How far the fade bar of a DMX scene reaches from its line, in pixels.
    pub bar: f64,
    /// The state of a voice order (see [`Item::state`]).
    pub state: u8,
}

impl Lanes {
    /// Fills `out` (the pool of `lane`, `lane.pool()` long) with what is in `view`; every slot is
    /// written, empty ones as `Slot::default()`.
    pub fn fill(&self, lane: &Lane, view: &View, media: &Media, out: &mut Vec<Slot>) {
        let pool = lane.pool();
        out.clear();
        out.resize(pool, Slot::default());
        let reach = if lane.kind.is_clip() {
            2.0
        } else {
            TAG_REACH_PX
        };
        let from = (view.scroll_x - reach) / view.px;
        let to = (view.scroll_x + view.width + 2.0) / view.px;
        let lo = lane.ends.partition_point(|end| *end < from);
        let hi = lane.items.partition_point(|item| item.start <= to);
        let seen: Vec<usize> = (lo..hi)
            .filter(|&i| lane.items[i].start + lane.items[i].len >= from)
            .collect();
        if seen.is_empty() {
            return;
        }
        // Each item in the slot of its index, unless two want the same one.
        if seen.len() <= pool {
            let mut clash = false;
            for &index in &seen {
                let at = index % pool;
                if out[at].shown {
                    clash = true;
                    break;
                }
                out[at] = self.slot(lane, index, view, media);
            }
            if !clash {
                return;
            }
            out.fill(Slot::default());
        }
        // Too many to draw one each: neighbours that touch become one block, with a wider gap until the
        // blocks fit.
        let spans: Vec<(f64, f64)> = seen
            .iter()
            .map(|&i| {
                let item = &lane.items[i];
                let x = frame_x(item.start, view.px);
                (x, x + (item.len * view.px).max(MIN_CLIP_PX))
            })
            .collect();
        let mut gap = 1.0;
        let blocks = loop {
            let mut blocks: Vec<(f64, f64)> = Vec::new();
            for &(a, b) in &spans {
                match blocks.last_mut() {
                    Some(last) if a - last.1 <= gap => last.1 = last.1.max(b),
                    _ => blocks.push((a, b)),
                }
            }
            if blocks.len() <= pool {
                break blocks;
            }
            gap *= 2.0;
        };
        for (n, (a, b)) in blocks.into_iter().enumerate() {
            out[n] = Slot {
                shown: true,
                kind: lane.kind,
                dense: true,
                lod: true,
                x: a,
                w: (b - a).max(1.0),
                ..Slot::default()
            };
        }
    }

    fn slot(&self, lane: &Lane, index: usize, view: &View, media: &Media) -> Slot {
        let item = &lane.items[index];
        let x = frame_x(item.start, view.px);
        let wide = if lane.kind.is_clip() || item.timed {
            (item.len * view.px).max(MIN_CLIP_PX)
        } else {
            0.0
        };
        // A tag with a neighbour closer than its words is only a line.
        let lod = if wide > 0.0 {
            wide < LOD_PX && lane.kind != Kind::Voice
        } else {
            lane.items
                .get(index + 1)
                .is_some_and(|next| (next.start - item.start) * view.px < LOD_PX)
        };
        let mut slot = Slot {
            shown: true,
            id: item.id.clone(),
            kind: lane.kind,
            dense: false,
            lod,
            x,
            w: wide,
            timed: item.timed,
            offline: item.offline,
            ..Slot::default()
        };
        if lod {
            return slot;
        }
        slot.label = item.label.clone();
        slot.detail = if lane.kind == Kind::Video && !lane.picture.1.is_empty() {
            lane.picture.1.clone()
        } else {
            item.detail.clone()
        };
        slot.state = item.state;
        if lane.kind == Kind::Dmx {
            slot.bar = item.len * view.px;
        }
        if let Some(g) = lane.geometry(item, view.px) {
            if item.offline {
                let (x0, x1) = slice(x, g.width, view.scroll_x, view.width);
                slot.stripes = blocks::stripes(f64::from(x0), f64::from(x1), g.height);
            }
            for (strip, points) in lane.curves(item, view.px) {
                if !lane.locked {
                    let grips = strip.fade_grips(points, item.len).into_iter();
                    slot.fades.extend(grips.map(|(_, at)| at));
                }
                if points.is_empty() {
                    slot.idle.push(blocks::idle_line(&strip));
                    continue;
                }
                let line = blocks::env_line(points, &strip);
                let shade = blocks::env_shade(&line, &strip);
                match strip.of {
                    ClipCurve::Volume => slot.sound_shade = shade,
                    _ => slot.picture_shade = shade,
                }
                slot.curves.push(line);
                if !lane.locked {
                    let squares = blocks::env_squares(points, &strip).into_iter();
                    slot.points.extend(squares.map(|(_, x, y)| (x, y)));
                }
            }
        }
        if let (Some(asset), true) = (&item.asset, wide > 0.0) {
            let color = lane.color.unwrap_or([0xb4, 0xe9, 0x66]);
            let inner = lane.h - 14.0;
            // The minimum hit width of a short order must not reveal trimmed audio.
            let span = if lane.kind == Kind::Voice {
                item.len * view.px
            } else {
                wide
            };
            let (x0, x1) = slice(x, span, view.scroll_x, view.width);
            if x1 > x0 && !item.offline {
                let video = lane.kind == Kind::Video;
                let sound = video.then(|| crate::video::files::audio_key(asset));
                let key = sound.as_ref().unwrap_or(asset);
                let mut picture_height = inner;
                // A collapsed video track has only room for the picture.
                let hidden = video && lane.collapsed;
                if !hidden && media.audio.get(key).is_some_and(|m| m.peaks.is_some()) {
                    // CUE reserves the lower 40% for embedded sound, as in VideoBlock.tsx.
                    let height = if video { sound_height(lane.h) } else { inner };
                    picture_height -= height;
                    slot.wave = Some(Layer {
                        req: TileReq::Wave {
                            asset: key.clone(),
                            x0,
                            x1,
                            height: height as u32,
                            scale: view.scale,
                            px_per_second: (view.px * self.fps / item.speed.ratio()).to_bits(),
                            start_seconds: item.wave_start_seconds.to_bits(),
                            color: if lane.silent { dim(color) } else { color },
                        },
                        x: f64::from(x0),
                        y: picture_height,
                    });
                }
                if video && media.video.get(asset).is_some_and(|v| v.strip.is_some()) {
                    slot.thumbs = Some(Layer {
                        req: TileReq::Thumbs {
                            asset: asset.clone(),
                            x0,
                            x1,
                            height: picture_height as u32,
                            scale: view.scale,
                            px_per_frame: (view.px / item.speed.ratio()).to_bits(),
                            offset_frames: (item.offset_frames as f64 * item.speed.ratio())
                                .to_bits(),
                            fps: self.fps.to_bits(),
                        },
                        x: f64::from(x0),
                        y: 0.0,
                    });
                }
            }
        }
        slot
    }

    /// The zoom and the scroll that bring every item into view, with a margin each side and at least a
    /// second, as the React app's "zoom to fit" does with nothing selected.
    pub fn fit(&self, view_width: f64) -> Option<(f64, f64)> {
        let (mut from, mut to) = (f64::MAX, 0.0f64);
        for lane in &self.lanes {
            for item in &lane.items {
                from = from.min(item.start);
                to = to.max(item.start + item.len);
            }
        }
        if from > to || view_width <= 0.0 {
            return None;
        }
        let frames = (to - from).max(25.0);
        let margin = view_width * 0.05;
        let px = super::scale::clamp_zoom((view_width - 2.0 * margin) / frames);
        Some((px, (frame_x(from, px) - margin).max(0.0)))
    }
}

/// A colour at 65% over the screen ground, the dim of a track (`--trace-dim`).
pub fn dim(color: [u8; 3]) -> [u8; 3] {
    const SCREEN: [f64; 3] = [3.0, 19.0, 21.0];
    let mix = |c: u8, s: f64| (f64::from(c) * 0.65 + s * 0.35).round() as u8;
    [
        mix(color[0], SCREEN[0]),
        mix(color[1], SCREEN[1]),
        mix(color[2], SCREEN[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::{AudioClip, FrameRate, Project, Track};

    fn project(clips: usize) -> Timeline {
        let mut project = Project::new("Show", FrameRate::Fps25);
        let timeline = &mut project.timelines[0];
        let clips = (0..clips)
            .map(|i| {
                let mut clip = AudioClip::new(format!("c{i}"), "a", (i * 10) as u64);
                clip.length = Some(8);
                clip
            })
            .collect();
        timeline.tracks.push(Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: "t".into(),
            name: "Track".into(),
            muted: false,
            gain_db: None,
            color: None,
            kind: TrackKind::Audio { clips },
        });
        timeline.clone()
    }

    fn lanes(clips: usize) -> Lanes {
        let say = |key: &str| key.to_owned();
        Lanes::build(
            &project(clips),
            &HashMap::new(),
            &HashMap::new(),
            &Media::default(),
            &Words { say: &say },
        )
    }

    fn view(px: f64, scroll_x: f64) -> View {
        View {
            px,
            scroll_x,
            scroll_y: 0.0,
            width: 1000.0,
            height: 500.0,
            scale: 1,
        }
    }

    #[test]
    fn a_clip_should_carry_its_envelope_and_grips_in_the_pixels_of_its_box() {
        let mut timeline = project(1);
        if let TrackKind::Audio { clips } = &mut timeline.tracks[0].kind {
            clips[0].length = Some(100);
            clips[0].envelope = vec![
                xhape_project::EnvPoint {
                    at: 10_000,
                    gain_db: 0.0,
                    curve: Default::default(),
                },
                xhape_project::EnvPoint {
                    at: 60_000,
                    gain_db: -12.0,
                    curve: Default::default(),
                },
            ];
        }
        let say = |key: &str| key.to_owned();
        let lanes = Lanes::build(
            &timeline,
            &HashMap::new(),
            &HashMap::new(),
            &Media::default(),
            &Words { say: &say },
        );
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(2.0, 0.0),
            &Media::default(),
            &mut out,
        );
        let slot = out.iter().find(|s| s.shown).unwrap();
        assert_eq!(slot.points.len(), 2);
        assert_eq!(slot.curves[0].first().map(|p| p.0), Some(0.0));
        assert_eq!(slot.curves[0].last().map(|p| p.0), Some(200.0));
        // The shade goes on from the end of the line, along the bottom of the box, to its start.
        let bottom = lanes.lanes[0].h - 12.0;
        let line = slot.curves[0].len();
        assert_eq!(slot.sound_shade[..line], slot.curves[0]);
        assert_eq!(slot.sound_shade[line..], [(200.0, bottom), (0.0, bottom)]);
        // The grips that make a fade are at the ends of the line, which are at 0 and -12 dB.
        assert_eq!(
            slot.fades.iter().map(|at| at.0).collect::<Vec<_>>(),
            [10.0, 190.0]
        );
        assert!(slot.fades[0].1 < slot.fades[1].1);
        // Too narrow for a handle: a plain colour and nothing over it.
        lanes.fill(
            &lanes.lanes[0],
            &view(0.1, 0.0),
            &Media::default(),
            &mut out,
        );
        let slot = out.iter().find(|s| s.shown).unwrap();
        assert!(slot.lod && slot.curves.is_empty() && slot.fades.is_empty());
    }

    #[test]
    fn a_video_clip_should_have_its_volume_curve_only_once_its_sound_is_known() {
        let lane = |sound, of| {
            let item = Item {
                len: 100.0,
                sound,
                ..Item::default()
            };
            let lane = Lane {
                id: "t".into(),
                name: String::new(),
                kind: Kind::Video,
                color: None,
                muted: false,
                picture: (of, String::new()),
                collapsed: false,
                solo: false,
                silent: false,
                locked: false,
                gain_db: 0.0,
                y: 0.0,
                h: AUDIO_LANE_H,
                items: Vec::new(),
                ends: Vec::new(),
            };
            lane.curves(&item, 2.0)
                .iter()
                .map(|(strip, _)| (strip.of, strip.top, strip.g.height))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            lane(false, ClipCurve::Opacity),
            [(ClipCurve::Opacity, 0.0, 108.0)]
        );
        assert_eq!(
            lane(true, ClipCurve::Opacity),
            [
                (ClipCurve::Opacity, 0.0, 66.0),
                (ClipCurve::Volume, 66.0, 42.0)
            ]
        );
        assert_eq!(lane(false, ClipCurve::Scale)[0].0, ClipCurve::Scale);
    }

    #[test]
    fn a_collapsed_track_should_be_thin_and_leave_its_clips_without_handles() {
        let mut timeline = project(1);
        timeline.tracks.push(timeline.tracks[0].clone());
        timeline.tracks[0].collapsed = true;
        let say = |key: &str| key.to_owned();
        let (names, media) = (HashMap::new(), Media::default());
        let lanes = Lanes::build(
            &timeline,
            &names,
            &HashMap::new(),
            &media,
            &Words { say: &say },
        );
        assert_eq!(lanes.lanes[0].h, COLLAPSED_LANE_H);
        assert_eq!(lanes.lanes[1].y, COLLAPSED_LANE_H);
        let mut out = Vec::new();
        lanes.fill(&lanes.lanes[0], &view(2.0, 0.0), &media, &mut out);
        let slot = out.iter().find(|s| s.shown).unwrap();
        assert!(slot.fades.is_empty() && slot.idle.is_empty());
        let lane = &lanes.lanes[0];
        assert!(lane.grip(&lane.items[0], 2.0, (2.0, 2.0), None).is_none());
    }

    #[test]
    fn an_offline_clip_should_get_bands_and_no_picture() {
        let timeline = project(1);
        let mut media = Media::default();
        media.audio.insert(
            "a".into(),
            AudioMedia {
                offline: true,
                ..AudioMedia::default()
            },
        );
        let say = |key: &str| key.to_owned();
        let lanes = Lanes::build(
            &timeline,
            &HashMap::new(),
            &HashMap::new(),
            &media,
            &Words { say: &say },
        );
        assert!(lanes.lanes[0].items[0].offline);
        let mut out = Vec::new();
        lanes.fill(&lanes.lanes[0], &view(8.0, 0.0), &media, &mut out);
        let slot = out.iter().find(|s| s.shown).unwrap();
        assert!(slot.offline && slot.wave.is_none() && !slot.stripes.is_empty());
    }

    #[test]
    fn a_voice_order_with_audio_should_be_a_box_and_one_without_a_tag() {
        use xhape_project::Project;
        let mut project = Project::new("Show", FrameRate::Fps25);
        let timeline = &mut project.timelines[0];
        let order = xhape_project::VoiceOrder {
            mode: Default::default(),
            synthesis_text: None,
            trim_start: 0,
            trim_end: 0,
            id: "o".into(),
            at: 100,
            dialogue: String::new(),
            alignment: Default::default(),
            generated: None,
        };
        timeline.tracks.push(Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: "v".into(),
            name: "Voice".into(),
            muted: false,
            gain_db: None,
            color: None,
            kind: TrackKind::Operator {
                voice: None,
                orders: vec![order],
            },
        });
        let say = |key: &str| key.to_owned();
        let build = |media: &Media| {
            Lanes::build(
                &project.timelines[0],
                &HashMap::new(),
                &HashMap::new(),
                media,
                &Words { say: &say },
            )
        };
        let bare = build(&Media::default());
        let item = &bare.lanes[0].items[0];
        assert_eq!(
            (item.start, item.len, item.timed, item.state),
            (100.0, 0.0, false, 1)
        );
        assert_eq!(item.label, "voice.empty");
        assert_eq!(item.detail, "voice.status.ungenerated");
        let mut media = Media::default();
        media.voice.insert(
            "o".into(),
            VoiceMedia {
                status: VoiceStatus::Stale,
                range: Some((90.0, 40.0)),
                before_origin: false,
            },
        );
        let item = &build(&media).lanes[0].items[0];
        assert_eq!(
            (item.start, item.len, item.timed, item.state),
            (90.0, 40.0, true, 3)
        );
    }

    #[test]
    fn operator_waves_follow_the_attached_take_and_sample_trims_for_every_origin() {
        use xhape_project::operator::{Alignment, RecordingOrigin, VoiceMode};
        use xhape_project::{GeneratedVoice, VoiceOrder};

        let mut timeline = project(0);
        let rate = u64::from(xhape_core::ENGINE_RATE);
        let peaks = Arc::new(Peaks {
            per_second: 100,
            values: [-100, 100].repeat(200),
        });
        let mut media = Media::default();
        for origin in [
            RecordingOrigin::Generated,
            RecordingOrigin::Imported,
            RecordingOrigin::Recorded,
        ] {
            let asset = format!("{origin:?}");
            let order = VoiceOrder {
                id: "order".into(),
                dialogue: "Go".into(),
                at: 100,
                alignment: Alignment::End,
                mode: if origin == RecordingOrigin::Generated {
                    VoiceMode::Generated
                } else {
                    VoiceMode::Manual
                },
                synthesis_text: None,
                trim_start: rate / 100,
                trim_end: rate * 99 / 100,
                generated: Some(GeneratedVoice {
                    origin,
                    asset: asset.clone(),
                    dialogue: "Go".into(),
                    samples: rate * 2,
                    voice: "speaker".into(),
                    model: String::new(),
                    synthesis_text: None,
                }),
            };
            timeline.tracks[0].kind = TrackKind::Operator {
                voice: None,
                orders: vec![order],
            };
            media.voice.insert(
                "order".into(),
                VoiceMedia {
                    status: VoiceStatus::Stale,
                    range: Some((75., 25.)),
                    before_origin: false,
                },
            );
            media.audio.insert(
                asset.clone(),
                AudioMedia {
                    peaks: Some(peaks.clone()),
                    ..AudioMedia::default()
                },
            );
            let lanes = Lanes::build(
                &timeline,
                &HashMap::new(),
                &HashMap::new(),
                &media,
                &Words {
                    say: &str::to_owned,
                },
            );
            // Dragging the visible start to zero moves the end anchor to frame 25.
            assert_eq!(
                lanes.move_request(vec!["order".into()], -75, xhape_project::Ripple::Off, None),
                super::super::edit::Request::Operator(xhape_project::OperatorOp::MoveOrder {
                    id: "order".into(),
                    at: 25,
                })
            );
            for px in [0.4, 4.] {
                let slot = lanes.slot(&lanes.lanes[0], 0, &view(px, 0.), &media);
                let layer = slot.wave.unwrap();
                assert_eq!(layer.req.asset(), asset);
                let TileReq::Wave {
                    start_seconds,
                    px_per_second,
                    ..
                } = &layer.req
                else {
                    panic!()
                };
                assert_eq!(f64::from_bits(*start_seconds), 0.01);
                assert_eq!(f64::from_bits(*px_per_second), 25. * px);
                assert_eq!(layer.req.size().0, (25. * px) as u32);
                assert!(
                    super::super::tiles::draw_wave(&peaks, &layer.req)
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[3] > 0)
                );
            }
            media.audio.remove(&asset);
            assert!(
                lanes
                    .slot(&lanes.lanes[0], 0, &view(4., 0.), &media)
                    .wave
                    .is_none()
            );
        }
    }

    #[test]
    fn a_dmx_scene_should_show_the_bar_of_its_fade() {
        let mut timeline = project(0);
        timeline.tracks.clear();
        timeline.tracks.push(Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: "d".into(),
            name: "DMX".into(),
            muted: false,
            gain_db: None,
            color: None,
            kind: TrackKind::Dmx {
                destination: None,
                scenes: vec![xhape_project::DmxScene {
                    id: "s".into(),
                    at: 10,
                    name: "Wash".into(),
                    fade: 50,
                    release_others: false,
                    channels: Vec::new(),
                }],
            },
        });
        let say = |key: &str| key.to_owned();
        let lanes = Lanes::build(
            &timeline,
            &HashMap::new(),
            &HashMap::new(),
            &Media::default(),
            &Words { say: &say },
        );
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(2.0, 0.0),
            &Media::default(),
            &mut out,
        );
        let slot = out.iter().find(|s| s.shown).unwrap();
        assert_eq!(
            (slot.kind, slot.bar, slot.detail.as_str()),
            (Kind::Dmx, 100.0, "Wash")
        );
    }

    #[test]
    fn only_the_clips_in_view_should_be_in_the_pool() {
        let lanes = lanes(2_000);
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(8.0, 5_000.0),
            &Media::default(),
            &mut out,
        );
        let shown: Vec<_> = out.iter().filter(|s| s.shown).collect();
        assert!(!shown.is_empty() && shown.len() < 20, "{}", shown.len());
        assert!(
            shown
                .iter()
                .all(|s| !s.dense && s.x + s.w >= 5_000.0 - 2.0 && s.x <= 6_002.0)
        );
    }

    #[test]
    fn a_clip_should_keep_its_slot_when_the_view_scrolls() {
        let lanes = lanes(2_000);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        lanes.fill(
            &lanes.lanes[0],
            &view(8.0, 5_000.0),
            &Media::default(),
            &mut a,
        );
        lanes.fill(
            &lanes.lanes[0],
            &view(8.0, 5_080.0),
            &Media::default(),
            &mut b,
        );
        let same = a.iter().zip(&b).filter(|(x, y)| x.shown && x == y).count();
        assert!(same >= 10, "most clips stay where they were: {same}");
    }

    #[test]
    fn a_lane_too_busy_for_its_pool_should_merge_neighbours() {
        let lanes = lanes(2_000);
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(0.04, 0.0),
            &Media::default(),
            &mut out,
        );
        let shown = out.iter().filter(|s| s.shown).count();
        assert!(shown > 0 && shown <= lanes.lanes[0].pool());
        assert!(
            out.iter()
                .filter(|s| s.shown)
                .all(|s| s.dense && s.label.is_empty())
        );
    }

    #[test]
    fn a_narrow_clip_should_be_a_plain_block() {
        let lanes = lanes(50);
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(0.5, 0.0),
            &Media::default(),
            &mut out,
        );
        assert!(
            out.iter()
                .filter(|s| s.shown)
                .all(|s| s.lod && s.label.is_empty())
        );
        lanes.fill(
            &lanes.lanes[0],
            &view(8.0, 0.0),
            &Media::default(),
            &mut out,
        );
        assert!(out.iter().filter(|s| s.shown).all(|s| !s.lod));
    }

    #[test]
    fn fit_should_leave_a_margin_each_side() {
        let lanes = lanes(10);
        let (px, scroll) = lanes.fit(1000.0).unwrap();
        // The clips span 0 to 98 frames.
        assert!((px * 98.0 - 900.0).abs() < 1.0);
        assert_eq!(scroll, 0.0);
    }

    #[test]
    fn a_long_early_clip_should_be_found_though_it_starts_before_the_view() {
        let mut timeline = project(0);
        if let TrackKind::Audio { clips } = &mut timeline.tracks[0].kind {
            let mut long = AudioClip::new("long", "a", 0);
            long.length = Some(10_000);
            clips.push(long);
            let mut short = AudioClip::new("short", "a", 20);
            short.length = Some(5);
            clips.push(short);
        }
        let say = |key: &str| key.to_owned();
        let lanes = Lanes::build(
            &timeline,
            &HashMap::new(),
            &HashMap::new(),
            &Media::default(),
            &Words { say: &say },
        );
        let mut out = Vec::new();
        lanes.fill(
            &lanes.lanes[0],
            &view(1.0, 5_000.0),
            &Media::default(),
            &mut out,
        );
        assert_eq!(out.iter().filter(|s| s.shown).count(), 1);
    }
}
