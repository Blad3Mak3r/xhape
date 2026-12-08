//! The lanes of a timeline as the window draws them: each track's items sorted, and the few of them
//! that are in the viewport put into a fixed pool of slots.
//!
//! The window holds a pool of slots per lane and never more: an item is always in slot `index % pool`,
//! so a scroll only writes the slots of the items that enter or leave (and a zoom those in view). Items
//! are in content pixels, the scroll is one property of the window. A block narrower than [`LOD_PX`]
//! is a plain colour; when more items are in view than the pool holds, neighbours merge into one block.

use std::collections::HashMap;
use std::sync::Arc;

use xhape_project::{MidiMessage, Timeline, TrackKind};

use super::scale::frame_x;
use super::tiles::{Peaks, Strip, TileReq, slice};

pub const RULER_H: f64 = 34.0;
pub const MARKER_RAIL_H: f64 = 22.0;
pub const CONTROL_RAIL_H: f64 = 28.0;
pub const AUDIO_LANE_H: f64 = 120.0;
pub const NOTES_LANE_H: f64 = 64.0;
/// Room past the last item, so there is always somewhere to drop the next one.
const TAIL: f64 = 1.15;
const MIN_SECONDS: f64 = 120.0;
/// Length shown for a clip whose media has not been read yet.
const GUESS_SECONDS: f64 = 10.0;
/// A block narrower than this is a plain colour: no label, no picture.
pub const LOD_PX: f64 = 30.0;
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

#[derive(Debug, Clone, Default)]
pub struct Media {
    pub audio: HashMap<String, AudioMedia>,
    pub video: HashMap<String, VideoMedia>,
}

/// One clip, note or event of a lane. Frames count from the timeline's origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// The id of the clip, note, event or order in the project.
    pub id: String,
    pub start: f64,
    pub len: f64,
    pub label: String,
    /// The second part of the label: a tempo, the picture size, an address.
    pub detail: String,
    pub asset: Option<String>,
    pub offset_frames: u64,
    pub offline: bool,
    /// A note that lasts: drawn as a box as long as it lasts.
    pub timed: bool,
}

#[derive(Debug, Clone)]
pub struct Lane {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub color: Option<[u8; 3]>,
    pub muted: bool,
    pub gain_db: f32,
    pub y: f64,
    pub h: f64,
    pub items: Vec<Item>,
    /// The latest end among the items up to each one, so the first item that reaches a frame is found
    /// by a binary search even when a long one starts early.
    ends: Vec<f64>,
}

impl Lane {
    /// Frame of the first item that can reach `frame` and one past the last that starts by `to`.
    pub(super) fn span(&self, from: f64, to: f64) -> std::ops::Range<usize> {
        let lo = self.ends.partition_point(|end| *end < from);
        let hi = self.items.partition_point(|item| item.start <= to);
        lo..hi.max(lo)
    }

    /// How many slots the window keeps for this lane.
    pub fn pool(&self) -> usize {
        self.items.len().next_power_of_two().clamp(4, 256)
    }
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
                                info.and_then(|m| m.seconds)
                                    .map_or(guess, |s| (s * fps).round())
                            },
                            |l| l as f64,
                        );
                        let detail = [
                            bpm.map(|b| format!("{b} BPM")).unwrap_or_default(),
                            gain_text(clip.gain_db),
                        ]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("  ");
                        items.push(Item {
                            id: clip.id.clone(),
                            start: clip.start as f64,
                            len,
                            label: clip.name.clone().unwrap_or(name),
                            detail,
                            asset: Some(clip.asset.clone()),
                            offset_frames: clip.offset,
                            offline: info.is_some_and(|m| m.offline),
                            timed: false,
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
                                    ((v.frames as f64 / video_fps * fps - 1e-6).ceil()
                                        - clip.offset as f64)
                                        .max(0.0)
                                })
                            },
                            |l| l as f64,
                        );
                        let detail = info
                            .filter(|v| v.width > 0)
                            .map(|v| format!("{}×{} {}", v.width, v.height, v.codec))
                            .unwrap_or_default();
                        let name = video_names
                            .get(&clip.asset)
                            .cloned()
                            .unwrap_or(clip.asset.clone());
                        items.push(Item {
                            id: clip.id.clone(),
                            start: clip.start as f64,
                            len,
                            label: clip.name.clone().unwrap_or(name),
                            detail,
                            asset: Some(clip.asset.clone()),
                            offset_frames: clip.offset,
                            offline: info.is_some_and(|v| v.offline),
                            timed: false,
                        });
                    }
                    Kind::Video
                }
                TrackKind::Notes { notes } => {
                    for note in notes {
                        let text = if note.length.is_some() {
                            note.text.clone()
                        } else {
                            note.text
                                .lines()
                                .find(|line| !line.trim().is_empty())
                                .unwrap_or("")
                                .to_owned()
                        };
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
                            asset: None,
                            offset_frames: 0,
                            offline: false,
                            timed: note.length.is_some(),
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
                        items.push(point(&order.id, order.at, order.dialogue.clone(), ""));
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
            let h = if kind.is_audio() {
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
        len: 0.0,
        label,
        detail: detail.to_owned(),
        asset: None,
        offset_frames: 0,
        offline: false,
        timed: false,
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
    /// Set by the window, which holds the selection.
    pub selected: bool,
    pub wave: Option<Layer>,
    pub thumbs: Option<Layer>,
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
            wide < LOD_PX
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
        slot.detail = item.detail.clone();
        if let (Some(asset), true) = (&item.asset, wide > 0.0) {
            let color = lane.color.unwrap_or([0xb4, 0xe9, 0x66]);
            let inner = lane.h - 14.0;
            let (x0, x1) = slice(x, wide, view.scroll_x, view.width);
            if x1 > x0 && !item.offline {
                let (x0f, x1f) = (x0, x1);
                match lane.kind {
                    Kind::Audio => {
                        if let Some(peaks) = media.audio.get(asset).and_then(|m| m.peaks.as_ref()) {
                            let _ = peaks;
                            slot.wave = Some(Layer {
                                req: TileReq::Wave {
                                    asset: asset.clone(),
                                    x0: x0f,
                                    x1: x1f,
                                    height: inner as u32,
                                    scale: view.scale,
                                    px_per_second: (view.px * self.fps).to_bits(),
                                    start_seconds: (item.offset_frames as f64 / self.fps).to_bits(),
                                    color: if lane.muted { dim(color) } else { color },
                                },
                                x: f64::from(x0f),
                                y: 0.0,
                            });
                        }
                    }
                    Kind::Video if media.video.get(asset).is_some_and(|v| v.strip.is_some()) => {
                        slot.thumbs = Some(Layer {
                            req: TileReq::Thumbs {
                                asset: asset.clone(),
                                x0: x0f,
                                x1: x1f,
                                height: inner as u32,
                                scale: view.scale,
                                px_per_frame: view.px.to_bits(),
                                offset_frames: (item.offset_frames as f64).to_bits(),
                                fps: self.fps.to_bits(),
                            },
                            x: f64::from(x0f),
                            y: 0.0,
                        });
                    }
                    _ => {}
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
