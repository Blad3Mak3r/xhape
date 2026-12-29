//! Editing the timeline with the pointer: what a press hits, which items a box or a shift-click picks, and
//! where a drag lands (the magnet). The maths of `src/timeline/snap.ts`, `src/state/snap.ts` and
//! `src/state/selection.ts`; the window only forwards the pointer and draws what this answers.
//! What an edit does to the project is `App::items_edit` and `App::clip_edit`, not here.

use std::collections::HashSet;

use xhape_project::{
    BeatSegment, ClipCurve, ClipOp, CueOp, CueTrackKind, EnvCurve, ItemOp, ItemsOp, MarksOp, Onto,
    OperatorOp, Project, ProjectState, Result, Ripple, ShowEdit, Speed, TimelineControl,
    VideoClipOp, show::ShowControlKind,
};

use super::lanes::Lanes;
use super::marks::{Mark, MarkKind};
use super::scale::{bar_steps, frame_x, pick_ticks};
use xhape_project::ProjectError;
use xhape_project::routing::{AudioAssignment, AudioRoutingOp};

use crate::App;

/// How close, in pixels, a position must be to a line for the magnet to take it.
pub const SNAP_PX: f64 = 8.0;
/// Pixels at each edge of a clip that trim it.
pub const EDGE_PX: f64 = 6.0;
/// The least a clip is hit wide, as it is drawn.
const MIN_CLIP_PX: f64 = 24.0;
const TAG_MIN_PX: f64 = 24.0;
const TAG_MAX_PX: f64 = 260.0;
/// Pixels a character of a tag is wide, for finding where a tag ends.
const TAG_CHAR_PX: f64 = 6.5;
/// A tag with a neighbour closer than this is only a line.
const TAG_LOD_PX: f64 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Body,
    /// The left edge of a clip: trims its start.
    Start,
    /// The right edge of a clip: trims its end.
    End,
}

/// What is under a point of the lanes.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub lane: usize,
    /// The item and the part of it, `None` on the empty part of the lane.
    pub item: Option<(String, Part)>,
}

impl Lanes {
    /// Move voice orders by their original anchor, including when the audio starts between frames.
    pub fn move_request(
        &self,
        ids: Vec<String>,
        delta: i64,
        ripple: Ripple,
        onto: Option<Onto>,
    ) -> Request {
        if let [id] = ids.as_slice()
            && let Some(&(lane, index)) = self.index.get(id)
            && let Some(anchor) = self.lanes[lane].items[index].voice_anchor
        {
            return Request::Operator(OperatorOp::MoveOrder {
                id: id.clone(),
                at: anchor.saturating_add_signed(delta),
            });
        }
        Request::Move {
            ids,
            delta,
            ripple,
            onto,
        }
    }

    /// Where the items `ids` go when the one `held` is dragged to `y` pixels from the top of the lanes, and the lanes
    /// they leave and reach (the last plus one for a new track). `None` where they stay on their tracks: over their own
    /// or over one that is locked or of another kind, or under all of them when the track would be left empty for a new one.
    pub fn onto(&self, ids: &[String], held: &str, y: f64) -> Option<(Onto, Vec<(usize, usize)>)> {
        let from = self.index.get(held)?.0;
        let kind = self.lanes[from].kind;
        if !self.lanes[from].movable() || y < 0.0 {
            return None;
        }
        let mut picked: Vec<usize> = ids
            .iter()
            .filter_map(|id| Some(self.index.get(id)?.0))
            .collect();
        picked.sort_unstable();
        let alone = picked.iter().filter(|lane| **lane == from).count();
        picked.dedup();
        let id = |lane: usize| self.lanes[lane].id.clone();
        let Some(to) = self.lane_at(y) else {
            let new = alone < self.lanes[from].items.len();
            let onto = Onto {
                from: id(from),
                to: None,
            };
            return new.then(|| (onto, vec![(from, self.lanes.len())]));
        };
        if to == from || self.lanes[to].kind != kind || self.lanes[to].locked {
            return None;
        }
        let alike: Vec<usize> = (0..self.lanes.len())
            .filter(|lane| self.lanes[*lane].kind == kind && !self.lanes[*lane].locked)
            .collect();
        let landing = xhape_project::landing(&alike, &picked, from, to);
        let onto = Onto {
            from: id(from),
            to: Some(id(to)),
        };
        // A group that is already at the first or the last track does not move.
        landing
            .iter()
            .any(|(from, to)| from != to)
            .then_some((onto, landing))
    }

    /// The lane at `y` pixels from the top of the lanes.
    pub fn lane_at(&self, y: f64) -> Option<usize> {
        if y < 0.0 {
            return None;
        }
        self.lanes.iter().position(|lane| y < lane.y + lane.h)
    }

    /// Where an item is drawn, in content pixels: its left and width. A tag is as wide as its words.
    pub fn extent_px(&self, lane: usize, index: usize, px: f64) -> (f64, f64) {
        let lane = &self.lanes[lane];
        let item = &lane.items[index];
        let x = frame_x(item.start, px);
        let w = if lane.kind.is_clip() || item.timed {
            (item.len * px).max(MIN_CLIP_PX)
        } else if lane
            .items
            .get(index + 1)
            .is_some_and(|next| (next.start - item.start) * px < TAG_LOD_PX)
        {
            1.0
        } else {
            let chars = item.label.chars().count() + item.detail.chars().count();
            (chars as f64 * TAG_CHAR_PX + 24.0).clamp(TAG_MIN_PX, TAG_MAX_PX)
        };
        (x, w)
    }

    /// What is at the content point (`x` pixels from the origin, `y` from the top of the lanes). The last
    /// item to start in reach wins, as it is the one drawn on top.
    pub fn hit(&self, px: f64, x: f64, y: f64) -> Option<Hit> {
        let at = self.lane_at(y)?;
        let lane = &self.lanes[at];
        let frame = x / px;
        let reach = TAG_MAX_PX / px;
        for index in lane.span(frame - reach, frame).rev() {
            let (left, width) = self.extent_px(at, index, px);
            if x < left || x > left + width.max(1.0) + 1.0 {
                continue;
            }
            let clip = lane.kind.is_clip();
            // Edges only on a clip wide enough to keep a body between them.
            let part = if clip && width >= 3.0 * EDGE_PX {
                if x <= left + EDGE_PX {
                    Part::Start
                } else if x >= left + width - EDGE_PX {
                    Part::End
                } else {
                    Part::Body
                }
            } else {
                Part::Body
            };
            return Some(Hit {
                lane: at,
                item: Some((lane.items[index].id.clone(), part)),
            });
        }
        Some(Hit {
            lane: at,
            item: None,
        })
    }

    /// The item before (`forward` false) or after the item `id` on its lane.
    pub fn beside(&self, id: &str, forward: bool) -> Option<&str> {
        let &(lane, index) = self.index.get(id)?;
        let index = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        Some(self.lanes[lane].items.get(index)?.id.as_str())
    }

    /// The nearest item of a lane from `frame` on, or (`forward` false) the last that starts before it. With none on
    /// that side it is the last or the first of the lane.
    pub fn nearest(&self, lane: usize, frame: f64, forward: bool) -> Option<&str> {
        let items = &self.lanes.get(lane)?.items;
        let from = items.partition_point(|item| item.start < frame);
        let index = if forward {
            from.min(items.len().checked_sub(1)?)
        } else {
            from.saturating_sub(1)
        };
        Some(items.get(index)?.id.as_str())
    }

    /// The ids of every pickable item, in lane order.
    pub fn all_ids(&self) -> Vec<String> {
        self.lanes
            .iter()
            .filter(|lane| lane.movable())
            .flat_map(|lane| lane.items.iter().map(|item| item.id.clone()))
            .collect()
    }

    /// The pickable items that touch frames `from` to `to`, on the lanes that the content rows `top` to `bottom`
    /// cross. A point counts when it is inside, a clip when any of it is.
    pub fn in_box(&self, from: f64, to: f64, top: f64, bottom: f64) -> Vec<String> {
        let mut found = Vec::new();
        for lane in &self.lanes {
            if !lane.movable() || lane.y + lane.h <= top || lane.y >= bottom {
                continue;
            }
            for index in lane.span(from, to) {
                let item = &lane.items[index];
                if item.start <= to && item.start + item.len >= from {
                    found.push(item.id.clone());
                }
            }
        }
        found
    }

    /// Every item of the lane of `target` between `anchor` and it by start, ends included, the target last.
    pub fn range(&self, anchor: &str, target: &str) -> Option<Vec<String>> {
        let (lane, a) = *self.index.get(anchor)?;
        let (other, t) = *self.index.get(target)?;
        if lane != other || !self.lanes[lane].movable() {
            return None;
        }
        let items = &self.lanes[lane].items;
        let (from, to) = (
            items[a].start.min(items[t].start),
            items[a].start.max(items[t].start),
        );
        let mut ids: Vec<String> = items
            .iter()
            .filter(|item| item.start >= from && item.start <= to && item.id != target)
            .map(|item| item.id.clone())
            .collect();
        ids.push(target.to_owned());
        Some(ids)
    }

    /// The earliest start among `ids`: how far the group can go back.
    pub fn group_start(&self, ids: &[String]) -> f64 {
        ids.iter()
            .filter_map(|id| self.index.get(id))
            .map(|&(l, i)| self.lanes[l].items[i].start)
            .fold(f64::INFINITY, f64::min)
    }
}

/// The picked ids after a ctrl-click on `id`: in when it was out, out when it was in.
pub fn toggled(picked: &[String], id: &str) -> Vec<String> {
    if picked.iter().any(|p| p == id) {
        picked.iter().filter(|p| *p != id).cloned().collect()
    } else {
        picked.iter().cloned().chain([id.to_owned()]).collect()
    }
}

/// `base` with `hit` added, the box's items last; what a box adds to the selection it started from.
pub fn with_box(base: &[String], hit: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = base
        .iter()
        .filter(|id| !hit.contains(id))
        .cloned()
        .collect();
    kept.extend(hit);
    kept
}

// ---- The magnet ----

/// What a position can be pulled onto besides the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Items,
    Origin,
    Playhead,
    Markers,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub frame: f64,
    pub source: Source,
}

/// Which sources the magnet uses; the user chooses them in the Snap options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sources {
    pub grid: bool,
    pub items: bool,
    pub playhead: bool,
    pub markers: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            grid: true,
            items: true,
            playhead: true,
            markers: true,
        }
    }
}

/// The frames of the markers and the edges of the regions.
pub fn mark_frames(marks: &[Mark]) -> Vec<f64> {
    marks
        .iter()
        .flat_map(|m| match m.kind {
            MarkKind::Marker => vec![m.start],
            MarkKind::Region => vec![m.start, m.end],
            _ => Vec::new(),
        })
        .collect()
}

/// Every target, ordered by frame; two on one frame keep the first one's source. `exclude` is what is
/// being moved, which must not snap onto itself.
pub fn targets(
    lanes: &Lanes,
    exclude: &HashSet<&str>,
    playhead: Option<f64>,
    marks: &[f64],
    sources: Sources,
) -> Vec<Target> {
    let mut found = Vec::new();
    if sources.items {
        found.push(Target {
            frame: 0.0,
            source: Source::Origin,
        });
    }
    if let Some(frame) = playhead.filter(|f| sources.playhead && *f >= 0.0) {
        found.push(Target {
            frame: frame.round(),
            source: Source::Playhead,
        });
    }
    if sources.items {
        for item in lanes.lanes.iter().flat_map(|lane| &lane.items) {
            if exclude.contains(item.id.as_str()) {
                continue;
            }
            found.push(Target {
                frame: item.start,
                source: Source::Items,
            });
            if item.len > 0.0 {
                found.push(Target {
                    frame: item.start + item.len,
                    source: Source::Items,
                });
            }
        }
    }
    if sources.markers {
        found.extend(marks.iter().map(|&frame| Target {
            frame,
            source: Source::Markers,
        }));
    }
    found.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    found.dedup_by(|b, a| a.frame == b.frame);
    found
}

/// Frames between the lines of the grid the ruler draws at this zoom, for the time view.
pub fn grid_spacing(px: f64, nominal_fps: u64) -> f64 {
    let ticks = pick_ticks(px, nominal_fps);
    ticks.minor.unwrap_or(ticks.major) as f64
}

/// How fine the grid of the magnet is, as the Snap options list it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridStep {
    /// The lines the ruler draws now: beats and bars in the bars view, timecode ticks in the time view.
    #[default]
    Auto,
    Beat,
    Bar,
    Frame,
    Second,
}

impl GridStep {
    pub const ALL: [GridStep; 5] = [Self::Auto, Self::Beat, Self::Bar, Self::Frame, Self::Second];

    /// The key of its name in `src/i18n` (`snap.step.*`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "snap.step.auto",
            Self::Beat => "snap.step.beat",
            Self::Bar => "snap.step.bar",
            Self::Frame => "snap.step.frame",
            Self::Second => "snap.step.second",
        }
    }
}

/// The lines the magnet pulls onto besides its targets.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Grid {
    #[default]
    Off,
    /// Lines a fixed number of frames apart.
    Every(f64),
    /// Beats or bars of the tempo map, which are not a fixed step apart when the tempo changes.
    Beats {
        segments: Vec<BeatSegment>,
        step: GridStep,
    },
}

impl Grid {
    /// The grid for a step at this zoom. `fps` is the real frames a second, `nominal_fps` the whole ones the
    /// ruler counts. No segments (no tempo) leave the beats out.
    pub fn of(
        step: GridStep,
        bars: bool,
        segments: &[BeatSegment],
        px: f64,
        fps: f64,
        nominal_fps: u64,
    ) -> Self {
        let beats = |step| {
            if segments.is_empty() {
                Self::Off
            } else {
                Self::Beats {
                    segments: segments.to_vec(),
                    step,
                }
            }
        };
        match step {
            GridStep::Beat | GridStep::Bar => beats(step),
            GridStep::Auto if bars => beats(GridStep::Auto),
            GridStep::Auto => Self::Every(grid_spacing(px, nominal_fps)),
            GridStep::Frame => Self::Every(1.0),
            GridStep::Second => Self::Every(fps),
        }
    }

    /// The line closest to `frame`: for beats, a multiple of the step from where the tempo segment of the frame
    /// starts, or where the next one starts when that is closer.
    pub fn nearest(&self, frame: f64, px: f64) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Every(g) => (*g > 0.0).then(|| (frame / g).round() * g),
            Self::Beats { segments, step } => {
                let at = segments
                    .iter()
                    .rposition(|s| s.start_frame <= frame)
                    .unwrap_or(0);
                let segment = segments.get(at)?;
                let end = segments.get(at + 1).map(|s| s.start_frame);
                let per_bar = u64::from(segment.beats_per_bar).max(1);
                let beats = match step {
                    GridStep::Bar => per_bar,
                    GridStep::Auto => {
                        let (major, minor) = bar_steps(px, segment.beat_frames, per_bar);
                        minor.unwrap_or(major)
                    }
                    _ => 1,
                };
                let spacing = segment.beat_frames * beats as f64;
                let line = segment.start_frame
                    + ((frame - segment.start_frame) / spacing).round() * spacing;
                Some(match end {
                    Some(end) if line >= end || end - frame < (line - frame).abs() => end,
                    _ => line,
                })
            }
        }
    }
}

/// Where a position landed: `onto` is `None` when nothing was in reach and `frame` is as it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapped {
    pub frame: f64,
    pub onto: Option<Option<Source>>,
}

impl Snapped {
    /// Whether it landed on something (a target or the grid).
    pub fn landed(&self) -> bool {
        self.onto.is_some()
    }
}

fn nearest(frame: f64, targets: &[Target]) -> Option<(Target, f64)> {
    let at = targets.partition_point(|t| t.frame < frame);
    let after = targets.get(at).copied();
    let before = at.checked_sub(1).and_then(|i| targets.get(i)).copied();
    match (before, after) {
        (None, None) => None,
        (Some(b), None) => Some((b, frame - b.frame)),
        (None, Some(a)) => Some((a, a.frame - frame)),
        (Some(b), Some(a)) => Some(if frame - b.frame <= a.frame - frame {
            (b, frame - b.frame)
        } else {
            (a, a.frame - frame)
        }),
    }
}

/// `frame` moved onto whatever is closest within [`SNAP_PX`]: a target, or a line of the grid (`grid` frames
/// apart). On a tie a target wins, because it is something the user can see and the grid is everywhere.
pub fn snap_point(frame: f64, targets: &[Target], grid: &Grid, px: f64) -> Snapped {
    let reach = SNAP_PX / px;
    let item = nearest(frame, targets).filter(|(_, d)| *d <= reach);
    let line = grid
        .nearest(frame, px)
        .filter(|l| (l - frame).abs() <= reach)
        .map(f64::round);
    match (item, line) {
        (Some((t, d)), l) if l.is_none_or(|l| d <= (l - frame).abs()) => Snapped {
            frame: t.frame,
            onto: Some(Some(t.source)),
        },
        (_, Some(l)) => Snapped {
            frame: l,
            onto: Some(None),
        },
        _ => Snapped { frame, onto: None },
    }
}

/// A block that starts at `start` and lasts `len` frames, moved so that its start or its end lands on a target
/// or a grid line, whichever of the two is nearer. The second value is the frame that landed, where the guide goes.
pub fn snap_move(
    start: f64,
    len: f64,
    targets: &[Target],
    grid: &Grid,
    px: f64,
) -> (f64, Option<f64>) {
    let head = snap_point(start, targets, grid, px);
    let tail = if len > 0.0 {
        snap_point(start + len, targets, grid, px)
    } else {
        Snapped {
            frame: start + len,
            onto: None,
        }
    };
    let head_shift = if head.landed() {
        (head.frame - start).abs()
    } else {
        f64::INFINITY
    };
    let tail_shift = if tail.landed() {
        (tail.frame - (start + len)).abs()
    } else {
        f64::INFINITY
    };
    if head_shift.is_infinite() && tail_shift.is_infinite() {
        (start, None)
    } else if head_shift <= tail_shift {
        (head.frame, Some(head.frame))
    } else {
        (tail.frame - len, Some(tail.frame))
    }
}

/// The magnet as the window has it set: on or off, and Alt turns it the other way for a gesture.
#[derive(Debug, Clone, PartialEq)]
pub struct Magnet {
    pub on: bool,
    pub sources: Sources,
    /// The grid's lines.
    pub grid: Grid,
    pub px: f64,
}

impl Magnet {
    fn active(&self, alt: bool) -> bool {
        self.on != alt
    }

    /// A single position (a trim edge), and the guide when it landed.
    pub fn point(&self, frame: f64, targets: &[Target], alt: bool) -> (f64, Option<f64>) {
        if !self.active(alt) {
            return (frame, None);
        }
        let grid = if self.sources.grid {
            &self.grid
        } else {
            &Grid::Off
        };
        let snapped = snap_point(frame, targets, grid, self.px);
        (snapped.frame, snapped.landed().then_some(snapped.frame))
    }

    /// A block's start.
    pub fn block(&self, start: f64, len: f64, targets: &[Target], alt: bool) -> (f64, Option<f64>) {
        if !self.active(alt) {
            return (start, None);
        }
        let grid = if self.sources.grid {
            &self.grid
        } else {
            &Grid::Off
        };
        snap_move(start, len, targets, grid, self.px)
    }
}

/// A drag of the items `ids` that began on the one that starts at `start` and lasts `len`.
#[derive(Debug, Clone)]
pub struct Drag {
    pub ids: Vec<String>,
    pub start: f64,
    pub len: f64,
    /// The earliest start among the group: how far it can go back.
    pub floor: f64,
    pub targets: Vec<Target>,
}

impl Drag {
    /// How many frames the group moves for a pointer that is `dx` pixels from where it was pressed, and the
    /// guide to show. The group stops where its first item reaches the start of the timeline.
    pub fn delta(&self, dx: f64, magnet: &Magnet, alt: bool) -> (i64, Option<f64>) {
        let frames = (dx / magnet.px).round();
        let (to, guide) = magnet.block(self.start + frames, self.len, &self.targets, alt);
        let by = (to - self.start).max(-self.floor);
        (by as i64, guide)
    }
}

/// The tempo typed in the BPM field: a decimal point or comma, within what a tempo can be.
pub fn parse_bpm(text: &str) -> Option<f64> {
    let bpm: f64 = text.trim().replace(',', ".").parse().ok()?;
    (xhape_project::MIN_BPM..=xhape_project::MAX_BPM)
        .contains(&bpm)
        .then_some(bpm)
}

/// The beat units a signature can have, as the fields list them.
pub const BEAT_UNITS: [u8; 5] = [1, 2, 4, 8, 16];

// ---- What an edit asks of the project ----

/// An edit of the active timeline that the pointer or a key asked for. `App::timeline_edit` makes it and answers
/// with the project as it is now, which the window puts into its history as one step.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Moves the items by `delta` frames, with ripple if asked, and to another track if asked.
    Move {
        ids: Vec<String>,
        delta: i64,
        ripple: Ripple,
        onto: Option<Onto>,
    },
    Remove {
        ids: Vec<String>,
        ripple: Ripple,
    },
    /// Moves the start or the end edge of a clip to `frame`.
    Trim {
        id: String,
        video: bool,
        end: bool,
        frame: u64,
    },
    /// Plays a clip slower or faster, so that its start, or its `end`, comes to `frame`.
    Stretch {
        id: String,
        video: bool,
        end: bool,
        frame: u64,
    },
    /// Plays a clip at this speed.
    Speed {
        id: String,
        video: bool,
        speed: Speed,
    },
    /// Fades a curve of a clip in from its start to `frame`, or out from there to its end.
    Fade {
        id: String,
        video: bool,
        of: ClipCurve,
        out: bool,
        frame: u64,
    },
    /// A point on a curve of a clip: `at` in thousandths of a frame of its file, `value` a gain in dB or an opacity.
    EnvelopeAdd {
        id: String,
        of: ClipCurve,
        at: i64,
        value: f32,
    },
    EnvelopeMove {
        id: String,
        of: ClipCurve,
        index: usize,
        at: i64,
        value: f32,
    },
    EnvelopeRemove {
        id: String,
        of: ClipCurve,
        index: usize,
    },
    EnvelopeCurve {
        id: String,
        of: ClipCurve,
        index: usize,
        curve: EnvCurve,
    },
    /// Cuts a clip in two at `frame`.
    Split {
        id: String,
        video: bool,
        frame: u64,
    },
    ToggleMute {
        track: String,
    },
    /// Folds a track to a thin row or unfolds it; every track when `track` is none.
    Collapse {
        track: Option<String>,
        on: bool,
    },
    /// An empty note at `at` on a notes track, or on the first one (made if there is none) when `track` is none.
    AddNote {
        track: Option<String>,
        at: u64,
        track_name: String,
    },
    /// A clip that shows `text` at `at`, on a video track or on another one (see `ItemOp::AddText`).
    AddText {
        track: Option<String>,
        at: u64,
        text: String,
        track_name: String,
    },
    /// An empty track of a kind, named `name`.
    AddTrack {
        kind: NewTrack,
        name: String,
    },
    /// A MIDI, OSC or DMX event at `at` frames from the origin, on `track` (the first track of the kind, made if
    /// there is none, when it is none).
    AddEvent {
        kind: CueTrackKind,
        track: Option<String>,
        at: u64,
        name: String,
    },
    /// A voice order on a voice track.
    AddOrder {
        track: String,
        at: u64,
    },
    RemoveTrack {
        id: String,
    },
    MoveTrack {
        id: String,
        to: usize,
    },
    RenameTrack {
        id: String,
        name: String,
    },
    RenameClip {
        id: String,
        name: String,
    },
    /// What was copied (see [`App::timeline_copy`]), with its first item at the frame `at`.
    Paste {
        at: u64,
    },
    /// Makes the clips `ids` equally loud, or all of the timeline when there are none (see `App::normalise`).
    Normalise {
        ids: Vec<String>,
    },
    /// The curves that were copied, on the clips `ids`.
    PasteCurves {
        ids: Vec<String>,
    },
    RenameTimeline {
        id: String,
        name: String,
    },
    RemoveTimeline {
        id: String,
    },
    MoveTimeline {
        id: String,
        to: usize,
    },
    DuplicateOrder {
        id: String,
    },
    RemoveOrder {
        id: String,
    },
    TrackGain {
        track: String,
        db: f32,
    },
    /// An edit of a clip, a note or a track that has no request of its own (the SELECTION panel's).
    Item(ItemOp),
    /// An edit of an event or of the port or destination of a cue track.
    Cue(CueOp),
    /// An edit of a DMX scene or of the destination of a DMX track.
    Dmx(xhape_project::DmxOp),
    /// An edit of a voice order.
    Operator(OperatorOp),
    /// Where a track sends its sound.
    Assign {
        track: String,
        output: AudioAssignment,
    },
    /// An edit of a video clip that has no request of its own: where it starts, how it fits.
    VideoClip {
        id: String,
        op: VideoClipOp,
        frame: u64,
    },
    /// The tempo of the timeline, its signature or its metronome.
    Tempo {
        bpm: Option<f64>,
        beats_per_bar: Option<u8>,
        click: Option<bool>,
    },
    /// The beat unit of the signature, for the whole timeline.
    BeatUnit {
        timeline: String,
        unit: u8,
    },
    /// A tempo change at the bar nearest `at`, starting from the tempo and signature that are there now.
    TempoChange {
        timeline: String,
        at: u64,
    },
    /// An edit of the markers, regions and tempo changes (see [`MarksOp`]).
    Marks(MarksOp),
    /// Sets a wait or a loop of `timeline`, which is added when its id is not there.
    PutControl {
        timeline: String,
        control: TimelineControl,
    },
    RemoveControl {
        timeline: String,
        id: String,
    },
    /// A wait, or a loop of a second, `at` frames from the origin.
    AddControl {
        timeline: String,
        at: u64,
        looped: bool,
        name: String,
    },
}

/// The kinds of track that are added empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewTrack {
    Voice,
    Midi,
    Osc,
    Dmx,
}

impl NewTrack {
    /// The key of the default name of a track of the kind.
    pub fn name_key(self) -> &'static str {
        match self {
            Self::Voice => "track.kind.operator",
            Self::Midi => "track.kind.midi",
            Self::Osc => "track.kind.osc",
            Self::Dmx => "track.kind.dmx",
        }
    }

    fn cue(self) -> Option<CueTrackKind> {
        match self {
            Self::Voice => None,
            Self::Midi => Some(CueTrackKind::Midi),
            Self::Osc => Some(CueTrackKind::Osc),
            Self::Dmx => Some(CueTrackKind::Dmx),
        }
    }
}

impl Request {
    /// Whether it can change which clips of a track overlap. A cut leaves each half where it was.
    fn moves_clips(&self) -> bool {
        matches!(
            self,
            Self::Move { .. }
                | Self::Remove { .. }
                | Self::Trim { .. }
                | Self::Stretch { .. }
                | Self::Speed { .. }
                | Self::Paste { .. }
                | Self::VideoClip {
                    op: VideoClipOp::Move,
                    ..
                }
                | Self::Item(ItemOp::MoveItem { .. } | ItemOp::DuplicateClip { .. })
        )
    }

    /// Whether it needs the length of songs or videos, which can mean decoding one: it is then for a thread that may wait.
    pub fn reads_media(&self) -> bool {
        matches!(
            self,
            Self::Trim { .. }
                | Self::Stretch { .. }
                | Self::Speed { .. }
                | Self::Fade { .. }
                | Self::Split { .. }
                | Self::VideoClip { .. }
                | Self::PasteCurves { .. }
                | Self::Normalise { .. }
                | Self::Remove {
                    ripple: Ripple::Track | Ripple::All,
                    ..
                }
        )
    }

    /// Whether it puts new items on the timeline that are then the ones selected: copies of others, or a text.
    pub fn selects_new(&self) -> bool {
        matches!(
            self,
            Self::Paste { .. } | Self::AddText { .. } | Self::Item(ItemOp::DuplicateClip { .. })
        )
    }

    /// Whether it changes only how a clip looks, which nothing that is heard follows.
    pub fn only_looks(&self) -> bool {
        matches!(
            self,
            Self::Item(
                ItemOp::SetClipText { .. }
                    | ItemOp::AddClipEffect { .. }
                    | ItemOp::RemoveClipEffect { .. }
                    | ItemOp::MoveClipEffect { .. }
                    | ItemOp::ToggleClipEffect { .. }
                    | ItemOp::SetClipEffect { .. }
            )
        )
    }
}

impl App {
    /// An edit of the voice operator's tracks, with the errors of the project (the window shows their words).
    fn operator(&self, project: Project, op: OperatorOp) -> Result<ProjectState> {
        self.run(move |s| {
            s.update(project)?;
            s.operator_edit(op)
        })
    }

    /// Makes `request` on the active timeline of `project`; the answer is the project with the edit made.
    pub fn timeline_edit(&self, project: Project, request: Request) -> Result<ProjectState> {
        if request.moves_clips() {
            return self.crossfaded(project, |project| self.request(project, request));
        }
        self.request(project, request)
    }

    fn request(&self, project: Project, request: Request) -> Result<ProjectState> {
        match request {
            Request::Paste { at } => self.paste_items(project, at),
            Request::Normalise { ids } => self.normalise(project, &ids),
            Request::PasteCurves { ids } => self.paste_curves(project, &ids),
            Request::Move {
                ids,
                delta,
                ripple,
                onto,
            } => self.items_edit(
                project,
                ItemsOp::Move {
                    ids,
                    delta,
                    ripple,
                    onto,
                },
            ),
            Request::Remove { ids, ripple } => {
                self.items_edit(project, ItemsOp::Remove { ids, ripple })
            }
            Request::Trim {
                id,
                video: false,
                end,
                frame,
            } => self.clip_edit(
                project,
                &id,
                if end {
                    ClipOp::TrimEnd
                } else {
                    ClipOp::TrimStart
                },
                frame,
            ),
            Request::Trim {
                id,
                video: true,
                end,
                frame,
            } => self.video_clip_edit(
                project,
                &id,
                if end {
                    VideoClipOp::TrimEnd
                } else {
                    VideoClipOp::TrimStart
                },
                frame,
            ),
            Request::Stretch {
                id,
                video: false,
                end,
                frame,
            } => self.clip_edit(
                project,
                &id,
                if end {
                    ClipOp::StretchEnd
                } else {
                    ClipOp::StretchStart
                },
                frame,
            ),
            Request::Stretch {
                id,
                video: true,
                end,
                frame,
            } => self.video_clip_edit(
                project,
                &id,
                if end {
                    VideoClipOp::StretchEnd
                } else {
                    VideoClipOp::StretchStart
                },
                frame,
            ),
            Request::Speed {
                id,
                video: false,
                speed,
            } => self.clip_edit(project, &id, ClipOp::Speed(speed), 0),
            Request::Speed {
                id,
                video: true,
                speed,
            } => self.video_clip_edit(project, &id, VideoClipOp::Speed(speed), 0),
            Request::Fade {
                id,
                video: false,
                out,
                frame,
                ..
            } => self.clip_edit(
                project,
                &id,
                if out { ClipOp::FadeOut } else { ClipOp::FadeIn },
                frame,
            ),
            Request::Fade {
                id,
                video: true,
                of,
                out,
                frame,
            } => self.video_clip_edit(
                project,
                &id,
                if out {
                    VideoClipOp::FadeOut(of)
                } else {
                    VideoClipOp::FadeIn(of)
                },
                frame,
            ),
            Request::EnvelopeAdd { id, of, at, value } => self
                .item_edit(project, ItemOp::AddCurvePoint { id, of, at, value })
                .map(|edited| edited.state),
            Request::EnvelopeMove {
                id,
                of,
                index,
                at,
                value,
            } => self
                .item_edit(
                    project,
                    ItemOp::MoveCurvePoint {
                        id,
                        of,
                        index,
                        at,
                        value,
                    },
                )
                .map(|edited| edited.state),
            Request::EnvelopeRemove { id, of, index } => self
                .item_edit(project, ItemOp::RemoveCurvePoint { id, of, index })
                .map(|edited| edited.state),
            Request::EnvelopeCurve {
                id,
                of,
                index,
                curve,
            } => self
                .item_edit(
                    project,
                    ItemOp::SetPointCurve {
                        id,
                        of,
                        index,
                        curve,
                    },
                )
                .map(|edited| edited.state),
            Request::Split {
                id,
                video: false,
                frame,
            } => self.clip_edit(project, &id, ClipOp::Split, frame),
            Request::Split {
                id,
                video: true,
                frame,
            } => self.video_clip_edit(project, &id, VideoClipOp::Split, frame),
            Request::AddNote {
                track,
                at,
                track_name,
            } => self
                .item_edit(
                    project,
                    ItemOp::AddNote {
                        track_id: track,
                        at: at as f64,
                        track_name,
                    },
                )
                .map(|edited| edited.state),
            Request::AddText {
                track,
                at,
                text,
                track_name,
            } => self
                .item_edit(
                    project,
                    ItemOp::AddText {
                        track_id: track,
                        at: at as f64,
                        text,
                        track_name,
                    },
                )
                .map(|edited| edited.state),
            Request::AddTrack { kind, name } => match kind.cue() {
                Some(kind) => self
                    .cue_edit(project, CueOp::AddTrack { kind, name })
                    .map(|edited| edited.state),
                None => self.operator(project, OperatorOp::AddTrack { name }),
            },
            Request::AddEvent {
                kind,
                track,
                at,
                name,
            } => self
                .cue_edit(
                    project,
                    CueOp::AddEvent {
                        track_id: track,
                        kind,
                        at,
                        track_name: name,
                    },
                )
                .map(|edited| edited.state),
            Request::AddOrder { track, at } => self.operator(
                project,
                OperatorOp::AddOrder {
                    track_id: track,
                    at,
                },
            ),
            Request::RemoveTrack { id } => self
                .item_edit(project, ItemOp::RemoveTrack { id })
                .map(|edited| edited.state),
            Request::MoveTrack { id, to } => self
                .item_edit(project, ItemOp::MoveTrack { id, to: to as i64 })
                .map(|edited| edited.state),
            Request::RenameTrack { id, name } => self
                .item_edit(project, ItemOp::RenameTrack { id, name })
                .map(|edited| edited.state),
            Request::RenameClip { id, name } => self
                .item_edit(project, ItemOp::RenameClip { id, name })
                .map(|edited| edited.state),
            Request::RenameTimeline { id, name } => self.timeline_rename(project, &id, &name),
            Request::RemoveTimeline { id } => self.timeline_remove(project, &id),
            Request::MoveTimeline { id, to } => self.timeline_move(project, &id, to),
            Request::RemoveOrder { id } => self.operator(project, OperatorOp::RemoveOrder { id }),
            Request::DuplicateOrder { id } => {
                self.operator(project, OperatorOp::DuplicateOrder { id })
            }
            Request::Collapse { track, on } => self
                .item_edit(project, ItemOp::CollapseTrack { id: track, on })
                .map(|edited| edited.state),
            Request::ToggleMute { track } => self
                .item_edit(project, ItemOp::ToggleMute { id: track })
                .map(|edited| edited.state),
            Request::Tempo {
                bpm,
                beats_per_bar,
                click,
            } => self
                .marks_edit(
                    project,
                    MarksOp::SetTempo {
                        bpm,
                        beats_per_bar,
                        click,
                    },
                )
                .map(|edited| edited.state),
            Request::BeatUnit { timeline, unit } => {
                let tempo = project
                    .timeline(&timeline)
                    .map_or_else(Default::default, |t| t.tempo);
                self.marks_edit(
                    project,
                    MarksOp::SetTempoAt {
                        at: 0,
                        bpm: tempo.bpm,
                        beats_per_bar: tempo.beats_per_bar,
                        beat_unit: unit,
                    },
                )
                .map(|edited| edited.state)
            }
            Request::TempoChange { timeline, at } => {
                let segments = self.tempo_segments(&project, &timeline);
                let Some(here) = segments
                    .iter()
                    .rev()
                    .find(|segment| segment.start_frame <= at as f64)
                    .or(segments.first())
                    .copied()
                else {
                    return Ok(ProjectState {
                        project,
                        active: timeline,
                    });
                };
                self.marks_edit(
                    project,
                    MarksOp::SetTempoAt {
                        at,
                        bpm: here.bpm,
                        beats_per_bar: here.beats_per_bar,
                        beat_unit: here.beat_unit,
                    },
                )
                .map(|edited| edited.state)
            }
            Request::Marks(op) => self.marks_edit(project, op).map(|edited| edited.state),
            Request::PutControl { timeline, control } => self.control_edit(
                project,
                ShowEdit::PutControl {
                    timeline_id: timeline,
                    control,
                },
            ),
            Request::RemoveControl { timeline, id } => self.control_edit(
                project,
                ShowEdit::RemoveControl {
                    timeline_id: timeline,
                    id,
                },
            ),
            Request::AddControl {
                timeline,
                at,
                looped,
                name,
            } => {
                let start = project.timeline(&timeline).map_or(0, |t| t.timecode.start);
                let kind = if looped {
                    ShowControlKind::Loop
                } else {
                    ShowControlKind::Wait
                };
                self.control_add(project, &timeline, start + at, kind, name)
            }
            Request::Item(op) => self.item_edit(project, op).map(|edited| edited.state),
            Request::Cue(op) => self.cue_edit(project, op).map(|edited| edited.state),
            Request::Dmx(op) => self.dmx_edit(project, op).map(|edited| edited.state),
            Request::Operator(op) => self.operator(project, op),
            Request::Assign { track, output } => self
                .audio_routing_edit(
                    project,
                    AudioRoutingOp::Assign {
                        track_id: track,
                        output,
                    },
                )
                .map_err(ProjectError::AudioRouting),
            Request::VideoClip { id, op, frame } => self.video_clip_edit(project, &id, op, frame),
            Request::TrackGain { track, db } => self
                .item_edit(
                    project,
                    ItemOp::SetTrackGain {
                        id: track,
                        gain_db: db,
                    },
                )
                .map(|edited| edited.state),
        }
    }
}

#[cfg(test)]
mod tests {
    use xhape_core::FrameRate;
    use xhape_project::{AudioClip, Note, Timeline, Track, TrackKind};

    use super::super::lanes::{Media, Words};
    use super::*;

    fn clip(id: &str, start: u64, length: u64) -> AudioClip {
        let mut clip = AudioClip::new(id, "a", start);
        clip.length = Some(length);
        clip
    }

    fn track(id: &str, kind: TrackKind) -> Track {
        Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: id.into(),
            name: id.into(),
            muted: false,
            gain_db: None,
            color: None,
            kind,
        }
    }

    fn lanes() -> Lanes {
        let mut timeline = Timeline::new("t", FrameRate::Fps25);
        timeline.tracks.push(track(
            "t1",
            TrackKind::Audio {
                clips: vec![
                    clip("c1", 100, 200),
                    clip("c2", 400, 100),
                    clip("c3", 600, 50),
                ],
            },
        ));
        timeline.tracks.push(track(
            "t2",
            TrackKind::Notes {
                notes: vec![Note {
                    id: "n1".into(),
                    at: 250,
                    text: "hello".into(),
                    length: None,
                }],
            },
        ));
        let say = |key: &str| key.to_owned();
        Lanes::build(
            &timeline,
            &Default::default(),
            &Default::default(),
            &Media::default(),
            &Words { say: &say },
        )
    }

    #[test]
    fn the_keyboard_should_go_from_item_to_item_of_a_track() {
        let lanes = lanes();
        assert_eq!(lanes.beside("c1", true), Some("c2"));
        assert_eq!(lanes.beside("c1", false), None);
        assert_eq!(lanes.beside("c3", true), None);
        assert_eq!(lanes.nearest(0, 300.0, true), Some("c2"));
        assert_eq!(lanes.nearest(0, 300.0, false), Some("c1"));
        assert_eq!(lanes.nearest(0, 900.0, true), Some("c3"));
        assert_eq!(lanes.nearest(5, 0.0, true), None);
    }

    #[test]
    fn a_press_should_find_the_clip_and_the_part_of_it() {
        let lanes = lanes();
        let px = 1.0;
        let hit = |x, y| lanes.hit(px, x, y).unwrap().item;
        assert_eq!(hit(200.0, 10.0), Some(("c1".into(), Part::Body)));
        assert_eq!(hit(102.0, 10.0), Some(("c1".into(), Part::Start)));
        assert_eq!(hit(298.0, 10.0), Some(("c1".into(), Part::End)));
        assert_eq!(hit(350.0, 10.0), None);
        assert_eq!(hit(260.0, 130.0), Some(("n1".into(), Part::Body)));
        assert!(lanes.hit(px, 10.0, 9_999.0).is_none());
    }

    #[test]
    fn a_narrow_clip_should_have_no_edges() {
        let lanes = lanes();
        // c3 is 50 frames at 0.2 px a frame: 10 px, drawn 24 wide.
        let hit = lanes.hit(0.2, 600.0 * 0.2 + 12.0, 10.0).unwrap().item;
        assert_eq!(hit, Some(("c3".into(), Part::Body)));
    }

    #[test]
    fn a_box_should_pick_what_it_touches_on_the_lanes_it_crosses() {
        let lanes = lanes();
        assert_eq!(lanes.in_box(280.0, 420.0, 0.0, 10.0), vec!["c1", "c2"]);
        assert_eq!(lanes.in_box(0.0, 1_000.0, 130.0, 140.0), vec!["n1"]);
        assert_eq!(lanes.in_box(0.0, 1_000.0, 0.0, 140.0).len(), 4);
        assert_eq!(lanes.all_ids().len(), 4);
    }

    #[test]
    fn shift_should_pick_the_range_of_a_lane_and_ctrl_should_toggle() {
        let lanes = lanes();
        assert_eq!(lanes.range("c1", "c3").unwrap(), vec!["c1", "c2", "c3"]);
        assert_eq!(lanes.range("c3", "c2").unwrap(), vec!["c3", "c2"]);
        assert!(lanes.range("c1", "n1").is_none());
        let picked = vec!["c1".to_owned()];
        assert_eq!(toggled(&picked, "c2"), vec!["c1", "c2"]);
        assert_eq!(toggled(&toggled(&picked, "c2"), "c1"), vec!["c2"]);
        assert_eq!(
            with_box(&["a".into(), "b".into()], vec!["b".into(), "c".into()]),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn the_magnet_should_land_on_targets_before_the_grid() {
        let lanes = lanes();
        let none = HashSet::new();
        let all = targets(&lanes, &none, Some(50.0), &[], Sources::default());
        assert_eq!(all[0].source, Source::Origin);
        let mut exclude = HashSet::new();
        exclude.insert("c2");
        let rest = targets(&lanes, &exclude, None, &[], Sources::default());
        assert!(rest.iter().all(|t| t.frame != 400.0 && t.frame != 500.0));
        // 3 frames from the end of c1 at 1 px a frame: within 8 px.
        let snapped = snap_point(303.0, &all, &Grid::Off, 1.0);
        assert_eq!(
            (snapped.frame, snapped.onto),
            (300.0, Some(Some(Source::Items)))
        );
        // Far from everything: as it was, and the grid takes it only within reach.
        assert!(!snap_point(350.0, &all, &Grid::Off, 1.0).landed());
        assert_eq!(snap_point(353.0, &[], &Grid::Every(10.0), 1.0).frame, 350.0);
        assert_eq!(snap_point(356.0, &[], &Grid::Every(10.0), 1.0).frame, 360.0);
    }

    #[test]
    fn a_block_should_land_by_its_end_when_that_is_nearer() {
        let all = [Target {
            frame: 500.0,
            source: Source::Items,
        }];
        // A block 100 long starting at 396 ends at 496: its end is 4 away, its start has nothing.
        assert_eq!(
            snap_move(396.0, 100.0, &all, &Grid::Off, 1.0),
            (400.0, Some(500.0))
        );
        assert_eq!(snap_move(0.0, 100.0, &all, &Grid::Off, 1.0), (0.0, None));
    }

    #[test]
    fn a_group_should_stop_at_the_start_of_the_timeline_and_alt_should_turn_the_magnet_over() {
        let magnet = Magnet {
            on: true,
            sources: Sources::default(),
            grid: Grid::Every(10.0),
            px: 1.0,
        };
        let drag = Drag {
            ids: vec!["c1".into()],
            start: 100.0,
            len: 200.0,
            floor: 100.0,
            targets: Vec::new(),
        };
        assert_eq!(drag.delta(-500.0, &magnet, false).0, -100);
        // 33 px right: the grid takes the start to 130; with Alt it stays where the pointer put it.
        assert_eq!(drag.delta(33.0, &magnet, false), (30, Some(130.0)));
        assert_eq!(drag.delta(33.0, &magnet, true), (33, None));
        let off = Magnet {
            on: false,
            ..magnet.clone()
        };
        assert_eq!(drag.delta(33.0, &off, false), (33, None));
        assert_eq!(drag.delta(33.0, &off, true), (30, Some(130.0)));
    }

    #[test]
    fn the_bpm_field_should_take_a_decimal_point_or_comma_within_range() {
        assert_eq!(parse_bpm(" 124.5 "), Some(124.5));
        assert_eq!(parse_bpm("98,25"), Some(98.25));
        assert_eq!(parse_bpm("19"), None);
        assert_eq!(parse_bpm("401"), None);
        assert_eq!(parse_bpm("fast"), None);
        assert_eq!(parse_bpm(""), None);
    }

    #[test]
    fn the_grid_should_follow_the_ruler() {
        // At 1.6 px a frame the minor ticks of the ruler are the spacing.
        assert!(grid_spacing(1.6, 25) >= 1.0);
    }

    fn segment(start_frame: f64, beat_frames: f64, first_bar: u64) -> BeatSegment {
        BeatSegment {
            start_frame,
            beat_frames,
            beats_per_bar: 4,
            beat_unit: 4,
            bpm: 120.0,
            first_bar,
        }
    }

    #[test]
    fn the_grid_steps_should_pick_their_lines() {
        let segments = [segment(0.0, 10.0, 1), segment(100.0, 20.0, 3)];
        let grid = |step, bars| Grid::of(step, bars, &segments, 4.0, 25.0, 25);
        // A beat of the first segment, a bar of it, and a beat of the second.
        assert_eq!(grid(GridStep::Beat, false).nearest(23.0, 4.0), Some(20.0));
        assert_eq!(grid(GridStep::Bar, false).nearest(23.0, 4.0), Some(40.0));
        assert_eq!(grid(GridStep::Beat, false).nearest(112.0, 4.0), Some(120.0));
        // The next segment's start wins when it is nearer than the last line of this one.
        assert_eq!(grid(GridStep::Bar, false).nearest(98.0, 4.0), Some(100.0));
        // Fixed steps do not depend on the tempo.
        assert_eq!(grid(GridStep::Frame, false).nearest(7.4, 4.0), Some(7.0));
        assert_eq!(grid(GridStep::Second, false).nearest(30.0, 4.0), Some(25.0));
        // Auto follows the ruler: the bars view uses the beats, the time view the ticks.
        assert!(matches!(grid(GridStep::Auto, true), Grid::Beats { .. }));
        assert!(matches!(grid(GridStep::Auto, false), Grid::Every(_)));
        // Without a tempo the beats are left out.
        assert_eq!(
            Grid::of(GridStep::Beat, true, &[], 4.0, 25.0, 25),
            Grid::Off
        );
    }

    #[test]
    fn a_beat_grid_should_pull_the_magnet_in_the_bars_view() {
        let grid = Grid::of(
            GridStep::Beat,
            true,
            &[segment(0.0, 10.0, 1)],
            1.0,
            25.0,
            25,
        );
        assert_eq!(snap_point(23.0, &[], &grid, 1.0).frame, 20.0);
        assert!(!snap_point(25.0, &[], &grid, 8.0).landed());
    }

    fn app(name: &str) -> App {
        let scratch = std::env::temp_dir().join(name);
        App::new(crate::Paths {
            data: scratch.join("data"),
            logs: scratch.join("logs"),
            cache: scratch.join("cache"),
        })
    }

    /// A show with two clips of a song, of 100 frames, at 0 and 200.
    fn song() -> Project {
        let mut project = Project::new("Show", FrameRate::Fps25);
        project.assets.push(xhape_project::AudioAsset {
            id: "a".into(),
            name: "Song".into(),
            file: "audio/a.wav".into(),
            link: None,
            bpm: None,
        });
        project.timelines[0].tracks.push(track(
            "t",
            TrackKind::Audio {
                clips: vec![clip("c1", 0, 100), clip("c2", 200, 100)],
            },
        ));
        project
    }

    fn clips(project: &Project) -> Vec<AudioClip> {
        match &project.timelines[0].tracks[0].kind {
            TrackKind::Audio { clips } => clips.clone(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_clip_moved_over_another_should_cross_with_it_until_it_leaves() {
        let app = app("xhape-crossfade-edit-test");
        let project = song();
        let by = |delta| Request::Move {
            ids: vec!["c2".into()],
            delta,
            ripple: Ripple::Off,
            onto: None,
        };
        let over = app.timeline_edit(project.clone(), by(-120)).unwrap();
        assert!(clips(&over.project).iter().all(|c| c.envelope.len() == 2));
        let back = app.timeline_edit(over.project, by(120)).unwrap();
        assert_eq!(clips(&back.project), clips(&project));
    }

    #[test]
    fn a_drag_over_another_track_should_say_where_the_items_land() {
        let mut project = song();
        let mut other = project.timelines[0].tracks[0].clone();
        other.id = "t2".into();
        if let TrackKind::Audio { clips } = &mut other.kind {
            *clips = vec![clip("c3", 0, 100)];
        }
        let notes = track("n", TrackKind::Notes { notes: vec![] });
        project.timelines[0].tracks.extend([notes, other]);
        let say = |key: &str| key.to_owned();
        let lanes = Lanes::build(
            &project.timelines[0],
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Words { say: &say },
        );
        let y = |lane: usize| lanes.lanes[lane].y + 5.0;
        let to = |ids: &[&str], held, y| {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            lanes.onto(&ids, held, y).map(|(_, landing)| landing)
        };
        assert_eq!(to(&["c2"], "c2", y(2)), Some(vec![(0, 2)]));
        assert_eq!(to(&["c2"], "c2", y(0)), None);
        assert_eq!(to(&["c2"], "c2", y(1)), None);
        // Both tracks are held: there is no other for either.
        assert_eq!(to(&["c2", "c3"], "c2", y(2)), None);
        let under = lanes.rows_h + 5.0;
        assert_eq!(to(&["c2"], "c2", under), Some(vec![(0, 3)]));
        assert_eq!(to(&["c1", "c2"], "c2", under), None);
    }

    #[test]
    fn what_is_copied_should_be_pasted_only_in_the_show_it_came_from() {
        let app = app("xhape-clipboard-edit-test");
        let project = song();
        assert!(!app.timeline_copy(project.clone(), &[]).unwrap());
        assert_eq!(app.timeline_pasteable(), Default::default());
        let ids = ["c2".to_owned()];
        assert!(app.timeline_copy(project.clone(), &ids).unwrap());
        assert!(app.timeline_pasteable().items);
        let paste = Request::Paste { at: 400 };
        let pasted = app.timeline_edit(project, paste.clone()).unwrap();
        let starts: Vec<_> = clips(&pasted.project).iter().map(|c| c.start).collect();
        assert_eq!(starts, [0, 200, 400]);
        let other = app
            .session
            .lock()
            .unwrap()
            .new_project("Other", FrameRate::Fps25);
        assert!(!app.timeline_pasteable().items);
        assert!(app.timeline_edit(other, paste).is_err());
    }

    #[test]
    fn an_edit_request_should_answer_with_the_project_changed() {
        let scratch = std::env::temp_dir().join("xhape-timeline-edit-test");
        let app = App::new(crate::Paths {
            data: scratch.join("data"),
            logs: scratch.join("logs"),
            cache: scratch.join("cache"),
        });
        let mut project = Project::new("Show", FrameRate::Fps25);
        let note = |id: &str, at| Note {
            id: id.into(),
            at,
            text: id.into(),
            length: None,
        };
        project.timelines[0].tracks.push(track(
            "t",
            TrackKind::Notes {
                notes: vec![note("n1", 100), note("n2", 200)],
            },
        ));
        let notes = |state: &ProjectState| match &state.project.timelines[0].tracks[0].kind {
            TrackKind::Notes { notes } => notes
                .iter()
                .map(|n| (n.id.clone(), n.at))
                .collect::<Vec<_>>(),
            _ => unreachable!(),
        };
        let moved = app
            .timeline_edit(
                project,
                Request::Move {
                    ids: vec!["n1".into()],
                    delta: 50,
                    ripple: Ripple::Off,
                    onto: None,
                },
            )
            .unwrap();
        assert_eq!(notes(&moved), vec![("n1".into(), 150), ("n2".into(), 200)]);
        let removed = app
            .timeline_edit(
                moved.project,
                Request::Remove {
                    ids: vec!["n1".into()],
                    ripple: Ripple::Off,
                },
            )
            .unwrap();
        assert_eq!(notes(&removed), vec![("n2".into(), 200)]);
        let muted = app
            .timeline_edit(removed.project, Request::ToggleMute { track: "t".into() })
            .unwrap();
        assert!(muted.project.timelines[0].tracks[0].muted);
    }

    #[test]
    fn the_tempo_requests_should_change_the_timeline() {
        let scratch = std::env::temp_dir().join("xhape-timeline-tempo-test");
        let app = App::new(crate::Paths {
            data: scratch.join("data"),
            logs: scratch.join("logs"),
            cache: scratch.join("cache"),
        });
        let project = Project::new("Show", FrameRate::Fps25);
        let id = project.timelines[0].id.clone();
        let set = app
            .timeline_edit(
                project,
                Request::Tempo {
                    bpm: Some(100.0),
                    beats_per_bar: Some(3),
                    click: Some(true),
                },
            )
            .unwrap();
        let tempo = set.project.timelines[0].tempo;
        assert_eq!(
            (tempo.bpm, tempo.beats_per_bar, tempo.click),
            (100.0, 3, true)
        );
        let unit = app
            .timeline_edit(
                set.project,
                Request::BeatUnit {
                    timeline: id.clone(),
                    unit: 8,
                },
            )
            .unwrap();
        assert_eq!(unit.project.timelines[0].tempo.beat_unit, 8);
        let change = app
            .timeline_edit(
                unit.project,
                Request::TempoChange {
                    timeline: id,
                    at: 500,
                },
            )
            .unwrap();
        let changes = &change.project.timelines[0].tempo_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].bpm, changes[0].beat_unit), (100.0, 8));
    }

    #[test]
    fn the_rail_requests_should_edit_the_marks_and_the_controls() {
        let scratch = std::env::temp_dir().join("xhape-timeline-rails-test");
        let app = App::new(crate::Paths {
            data: scratch.join("data"),
            logs: scratch.join("logs"),
            cache: scratch.join("cache"),
        });
        let project = Project::new("Show", FrameRate::Fps25);
        let id = project.timelines[0].id.clone();
        let marked = app
            .timeline_edit(
                project,
                Request::Marks(MarksOp::AddMarker {
                    at: 40,
                    label: "Marker".into(),
                }),
            )
            .unwrap();
        assert_eq!(marked.project.timelines[0].markers[0].name, "Marker 1");
        let added = app
            .timeline_edit(
                marked.project,
                Request::AddControl {
                    timeline: id.clone(),
                    at: 100,
                    looped: true,
                    name: "Loop".into(),
                },
            )
            .unwrap();
        let control = added.project.timelines[0].controls[0].clone();
        assert_eq!(
            (control.at, &control.kind),
            (
                100,
                &xhape_project::ControlKind::Loop {
                    end: 125,
                    turns: None
                }
            )
        );
        let mut moved = control.clone();
        moved.at = 50;
        let put = app
            .timeline_edit(
                added.project,
                Request::PutControl {
                    timeline: id.clone(),
                    control: moved,
                },
            )
            .unwrap();
        assert_eq!(put.project.timelines[0].controls[0].at, 50);
        let gone = app
            .timeline_edit(
                put.project,
                Request::RemoveControl {
                    timeline: id,
                    id: control.id,
                },
            )
            .unwrap();
        assert!(gone.project.timelines[0].controls.is_empty());
    }

    #[test]
    fn the_menu_requests_should_edit_the_tracks_and_the_timelines() {
        let scratch = std::env::temp_dir().join("xhape-timeline-menus-test");
        let app = App::new(crate::Paths {
            data: scratch.join("data"),
            logs: scratch.join("logs"),
            cache: scratch.join("cache"),
        });
        let mut project = Project::new("Show", FrameRate::Fps25);
        fn edit(app: &App, project: &mut Project, request: Request) {
            *project = app.timeline_edit(project.clone(), request).unwrap().project;
        }
        for kind in [
            NewTrack::Midi,
            NewTrack::Osc,
            NewTrack::Dmx,
            NewTrack::Voice,
        ] {
            edit(
                &app,
                &mut project,
                Request::AddTrack {
                    kind,
                    name: kind.name_key().into(),
                },
            );
        }
        let tracks = |project: &Project| -> Vec<String> {
            project.timelines[0]
                .tracks
                .iter()
                .map(|t| t.id.clone())
                .collect()
        };
        assert_eq!(tracks(&project).len(), 4);
        let [midi, _, _, voice] = tracks(&project).try_into().unwrap();
        edit(
            &app,
            &mut project,
            Request::AddEvent {
                kind: CueTrackKind::Midi,
                track: Some(midi.clone()),
                at: 30,
                name: "MIDI".into(),
            },
        );
        edit(
            &app,
            &mut project,
            Request::AddOrder {
                track: voice.clone(),
                at: 10,
            },
        );
        edit(
            &app,
            &mut project,
            Request::AddNote {
                track: None,
                at: 5,
                track_name: "Notes".into(),
            },
        );
        assert_eq!(
            project.timelines[0].tracks.len(),
            5,
            "the note made its track"
        );
        edit(
            &app,
            &mut project,
            Request::MoveTrack {
                id: voice.clone(),
                to: 0,
            },
        );
        assert_eq!(tracks(&project)[0], voice);
        edit(
            &app,
            &mut project,
            Request::RenameTrack {
                id: midi.clone(),
                name: " Lights ".into(),
            },
        );
        assert!(
            project.timelines[0]
                .tracks
                .iter()
                .any(|t| t.name == "Lights")
        );
        edit(
            &app,
            &mut project,
            Request::ToggleMute {
                track: midi.clone(),
            },
        );
        edit(&app, &mut project, Request::RemoveTrack { id: midi });
        assert_eq!(project.timelines[0].tracks.len(), 4);

        let first = project.timelines[0].id.clone();
        project = app.timeline_add(project, "Timeline").unwrap().project;
        let second = project.timelines[1].id.clone();
        edit(
            &app,
            &mut project,
            Request::MoveTimeline {
                id: second.clone(),
                to: 0,
            },
        );
        assert_eq!(project.timelines[0].id, second);
        edit(
            &app,
            &mut project,
            Request::RenameTimeline {
                id: first.clone(),
                name: "Encore".into(),
            },
        );
        assert!(project.timelines.iter().any(|t| t.name == "Encore"));
        edit(&app, &mut project, Request::RemoveTimeline { id: second });
        assert_eq!(project.timelines.len(), 1);
    }
}
