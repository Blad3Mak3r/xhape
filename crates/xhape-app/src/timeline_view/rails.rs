//! Editing the two rails under the ruler with the pointer: what a press hits, where a drag lands, what the
//! popover of a tempo change or a control edits, and the rows of the context menus. The maths of
//! `src/marks/MarkerLane.tsx` and `TempoChangeEditor.tsx`; the window only forwards the pointer and draws.

use xhape_core::{FrameRate, Timecode};
use xhape_project::{ClipCurve, ControlKind, CueTrackKind, MarksOp, TempoChange, TimelineControl};

use super::edit::{Magnet, NewTrack, Request, Source, Target, parse_bpm};
use super::marks::{Mark, MarkKind};
use super::scale::frame_x;

/// Pixels at each edge of a region or a loop that resize it.
pub const EDGE_PX: f64 = 5.0;
/// Pixels the pointer must move before a press becomes a drag.
pub const DRAG_PX: f64 = 4.0;
/// Pixels a character of a name is wide, for finding where a mark ends (the rails draw the name past a line).
const CHAR_PX: f64 = 6.5;
const NAME_MAX_PX: f64 = 180.0;
/// How far left of its line a mark is still hit.
const SLOP_PX: f64 = 3.0;

/// The part of a mark a press landed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailPart {
    Body,
    Start,
    End,
}

fn name_px(name: &str) -> f64 {
    (name.chars().count() as f64 * CHAR_PX).min(NAME_MAX_PX)
}

/// Pixels a mark is hit wide from its line, as the rails draw it.
fn reach(mark: &Mark, px: f64) -> f64 {
    let span = frame_x(mark.end, px) - frame_x(mark.start, px);
    match mark.kind {
        MarkKind::Marker => 10.0 + name_px(&mark.name),
        MarkKind::Tempo => 4.0 + name_px(&mark.name),
        MarkKind::Wait => (11.0 + name_px(&mark.name)).max(24.0),
        MarkKind::Region => span.max(2.0),
        MarkKind::Loop => span.max(24.0),
    }
}

/// The mark under `x` (content pixels) and the part of it. Later marks are drawn over earlier ones, so they win.
pub fn hit(marks: &[Mark], px: f64, x: f64) -> Option<(usize, RailPart)> {
    marks.iter().enumerate().rev().find_map(|(index, mark)| {
        let left = frame_x(mark.start, px);
        let width = reach(mark, px);
        if x < left - SLOP_PX || x > left + width {
            return None;
        }
        let edged =
            matches!(mark.kind, MarkKind::Region | MarkKind::Loop) && width >= 3.0 * EDGE_PX;
        let part = if edged && x <= left + EDGE_PX {
            RailPart::Start
        } else if edged && x >= left + width - EDGE_PX {
            RailPart::End
        } else {
            RailPart::Body
        };
        Some((index, part))
    })
}

/// Where a mark lands, in frames from the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub start: f64,
    pub end: f64,
    /// The line of the magnet when it took the position.
    pub guide: Option<f64>,
}

/// A mark being dragged by its body or one of its edges.
#[derive(Debug, Clone)]
pub struct Drag {
    pub id: String,
    pub kind: MarkKind,
    pub part: RailPart,
    pub start: f64,
    pub end: f64,
    grabbed: f64,
    targets: Vec<Target>,
}

impl Drag {
    /// `pointer` is the frame under the pressed pointer. The origin is not a target: a mark may sit anywhere.
    pub fn new(mark: &Mark, part: RailPart, pointer: f64, mut targets: Vec<Target>) -> Self {
        targets.retain(|t| t.source != Source::Origin);
        Self {
            id: mark.id.clone(),
            kind: mark.kind,
            part,
            start: mark.start,
            end: mark.end,
            grabbed: pointer - mark.start,
            targets,
        }
    }

    /// Where the mark lies with the pointer at the frame `pointer`.
    pub fn place(&self, pointer: f64, magnet: &Magnet, alt: bool) -> Placed {
        let pointer = pointer.max(0.0);
        let point = |frame: f64| {
            let (frame, guide) = magnet.point(frame, &self.targets, alt);
            (frame.max(0.0), guide)
        };
        match (self.kind, self.part) {
            // A tempo change goes onto the bar nearest, which the backend finds.
            (MarkKind::Tempo, _) => Placed {
                start: pointer,
                end: pointer,
                guide: None,
            },
            (MarkKind::Marker | MarkKind::Wait, _) => {
                let (frame, guide) = point(pointer);
                Placed {
                    start: frame,
                    end: frame,
                    guide,
                }
            }
            (_, RailPart::Start) => {
                let (frame, guide) = point(pointer);
                Placed {
                    start: frame.min(self.end - 1.0).max(0.0),
                    end: self.end,
                    guide,
                }
            }
            (_, RailPart::End) => {
                let (frame, guide) = point(pointer);
                Placed {
                    start: self.start,
                    end: frame.max(self.start + 1.0),
                    guide,
                }
            }
            (_, RailPart::Body) => {
                let len = self.end - self.start;
                let (start, guide) = magnet.block(pointer - self.grabbed, len, &self.targets, alt);
                let start = start.max(0.0);
                Placed {
                    start,
                    end: start + len,
                    guide,
                }
            }
        }
    }

    /// The edit the drag asks for when let go at `placed`; `None` when nothing moved. `controls` are the waits and
    /// loops of the timeline `timeline`.
    pub fn request(
        &self,
        placed: &Placed,
        timeline: &str,
        controls: &[TimelineControl],
    ) -> Option<Request> {
        if placed.start == self.start && placed.end == self.end {
            return None;
        }
        let frame = |f: f64| f.round().max(0.0) as u64;
        let id = self.id.clone();
        Some(match self.kind {
            MarkKind::Marker => Request::Marks(MarksOp::MoveMarker {
                id,
                at: frame(placed.start),
            }),
            MarkKind::Region => Request::Marks(MarksOp::SetRegion {
                id,
                start: frame(placed.start),
                end: frame(placed.end),
            }),
            MarkKind::Tempo => Request::Marks(MarksOp::MoveTempoChange {
                id,
                at: frame(placed.start),
            }),
            MarkKind::Wait | MarkKind::Loop => {
                let mut control = controls.iter().find(|c| c.id == id)?.clone();
                control.at = frame(placed.start);
                if let ControlKind::Loop { end, .. } = &mut control.kind {
                    *end = frame(placed.end);
                }
                Request::PutControl {
                    timeline: timeline.to_owned(),
                    control,
                }
            }
        })
    }
}

/// A region being drawn in the empty marker lane.
#[derive(Debug, Clone)]
pub struct Draw {
    pub from: f64,
    targets: Vec<Target>,
}

impl Draw {
    /// The press is at the frame `pointer`; it lands on the grid only.
    pub fn new(pointer: f64, magnet: &Magnet, alt: bool, mut targets: Vec<Target>) -> Self {
        targets.retain(|t| t.source != Source::Origin);
        Self {
            from: magnet.point(pointer.max(0.0), &[], alt).0.max(0.0),
            targets,
        }
    }

    /// The region from where it began to the pointer, and the guide.
    pub fn place(&self, pointer: f64, magnet: &Magnet, alt: bool) -> Placed {
        let (frame, guide) = magnet.point(pointer.max(0.0), &self.targets, alt);
        let frame = frame.max(0.0);
        Placed {
            start: self.from.min(frame),
            end: self.from.max(frame),
            guide,
        }
    }

    /// The region to add, when it spans some frames.
    pub fn request(&self, placed: &Placed, label: &str) -> Option<Request> {
        (placed.end > placed.start).then(|| {
            Request::Marks(MarksOp::AddRegion {
                start: placed.start.round() as u64,
                end: placed.end.round() as u64,
                label: label.to_owned(),
            })
        })
    }
}

// ---- The popovers ----

/// The tempo and signature a tempo change starts, as its popover edits them.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoForm {
    pub id: String,
    pub at: u64,
    pub bpm: f64,
    pub beats: u8,
    pub unit: u8,
}

impl TempoForm {
    pub fn of(changes: &[TempoChange], id: &str) -> Option<Self> {
        let change = changes.iter().find(|c| c.id == id)?;
        Some(Self {
            id: change.id.clone(),
            at: change.at,
            bpm: change.bpm,
            beats: change.beats_per_bar,
            unit: change.beat_unit,
        })
    }

    fn set(&self, bpm: f64, beats: u8, unit: u8) -> Request {
        Request::Marks(MarksOp::SetTempoAt {
            at: self.at,
            bpm,
            beats_per_bar: beats,
            beat_unit: unit,
        })
    }

    /// The typed tempo; `None` when it is not one a tempo can be, or the one there is.
    pub fn with_bpm(&self, text: &str) -> Option<Request> {
        let bpm = parse_bpm(text)?;
        Some(self.set(bpm, self.beats, self.unit))
    }

    pub fn with_beats(&self, beats: u8) -> Request {
        self.set(self.bpm, beats, self.unit)
    }

    pub fn with_unit(&self, unit: u8) -> Request {
        self.set(self.bpm, self.beats, unit)
    }

    pub fn remove(&self) -> Request {
        Request::Marks(MarksOp::RemoveTempoChange {
            id: self.id.clone(),
        })
    }
}

/// What a field of a control's popover can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    At,
    End,
    Turns,
}

/// Why a typed text is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Timecode,
    Number,
    Name,
}

/// A wait or a loop, as its popover edits it.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlForm {
    pub timeline: String,
    pub control: TimelineControl,
}

impl ControlForm {
    pub fn of(controls: &[TimelineControl], timeline: &str, id: &str) -> Option<Self> {
        let control = controls.iter().find(|c| c.id == id)?.clone();
        Some(Self {
            timeline: timeline.to_owned(),
            control,
        })
    }

    pub fn is_loop(&self) -> bool {
        matches!(self.control.kind, ControlKind::Loop { .. })
    }

    /// The end of a loop.
    pub fn end(&self) -> Option<u64> {
        match self.control.kind {
            ControlKind::Loop { end, .. } => Some(end),
            ControlKind::Wait => None,
        }
    }

    /// The turns of a loop that has a fixed number; `None` is until GO.
    pub fn turns(&self) -> Option<u32> {
        match self.control.kind {
            ControlKind::Loop { turns, .. } => turns,
            ControlKind::Wait => None,
        }
    }

    fn put(&self, control: TimelineControl) -> Request {
        Request::PutControl {
            timeline: self.timeline.clone(),
            control,
        }
    }

    /// The edit that a typed `text` makes to `field`, at `rate`; `Err` says why it is refused. `Ok(None)` is no change.
    pub fn typed(
        &self,
        field: Field,
        text: &str,
        rate: FrameRate,
    ) -> Result<Option<Request>, Refused> {
        let mut control = self.control.clone();
        match field {
            Field::Name => {
                let name = text.trim();
                if name.is_empty() {
                    return Err(Refused::Name);
                }
                control.name = name.to_owned();
            }
            Field::At => {
                control.at = Timecode::parse_frames(text, rate).ok_or(Refused::Timecode)?
            }
            Field::End => {
                let end = Timecode::parse_frames(text, rate).ok_or(Refused::Timecode)?;
                if let ControlKind::Loop { end: old, .. } = &mut control.kind {
                    *old = end;
                }
            }
            Field::Turns => {
                let count: u32 = text.trim().parse().map_err(|_| Refused::Number)?;
                if count == 0 {
                    return Err(Refused::Number);
                }
                if let ControlKind::Loop { turns, .. } = &mut control.kind {
                    *turns = Some(count);
                }
            }
        }
        Ok((control != self.control).then(|| self.put(control)))
    }

    /// Until GO (`fixed` false) or a fixed number of turns, two to begin with.
    pub fn repeat(&self, fixed: bool) -> Option<Request> {
        let mut control = self.control.clone();
        let ControlKind::Loop { turns, .. } = &mut control.kind else {
            return None;
        };
        *turns = if fixed {
            Some(turns.unwrap_or(2))
        } else {
            None
        };
        (control != self.control).then(|| self.put(control))
    }

    pub fn remove(&self) -> Request {
        Request::RemoveControl {
            timeline: self.timeline.clone(),
            id: self.control.id.clone(),
        }
    }
}

// ---- The context menus ----

/// What a right-click on a rail landed on.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// The empty marker lane at a frame.
    Lane(u64),
    /// The empty loops and waits rail at a frame.
    Controls(u64),
    Mark {
        kind: MarkKind,
        id: String,
        hex: Option<String>,
    },
}

/// What a row of the menu does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Rename(String),
    Color {
        kind: MarkKind,
        id: String,
        hex: Option<String>,
    },
    Delete {
        kind: MarkKind,
        id: String,
    },
    AddMarker(u64),
    AddTempo(u64),
    AddWait(u64),
    AddLoop(u64),
    // The rows of the menus of the lanes, the headers and the tabs (see [`super::context`]). The first ones, up to
    // `Key`, are for the window to do: it types over a name, asks first, moves the playhead, or runs the key's action.
    RenameTrack(String),
    RenameClip(String),
    /// Copies the curves of the clip, to paste them on others.
    CopyCurves(String),
    /// Pastes them on the clips that are selected.
    PasteCurves,
    /// Makes the clips that are selected equally loud.
    Normalise,
    /// Draws another curve over the pictures.
    ShowCurve(ClipCurve),
    /// Types the value of a point of a curve of the clip `id`.
    TypePoint {
        id: String,
        of: ClipCurve,
        index: usize,
    },
    RenameTimeline(String),
    RemoveTimeline(String),
    /// Moves the playhead to a frame counted from the origin.
    GoTo(u64),
    /// What a keymap action does, on the selection (split, delete, the magnet).
    Key(&'static str),
    /// An edit that needs no words.
    Edit(Request),
    /// A note at `at` on `track`, or on the first notes track.
    AddNote {
        track: Option<String>,
        at: u64,
    },
    /// A text at `at` on the video track `track`, or on one of texts over the videos.
    AddText {
        track: Option<String>,
        at: u64,
    },
    AddTrack(NewTrack),
    AddEvent {
        kind: CueTrackKind,
        track: Option<String>,
        at: u64,
    },
}

/// The colours a marker or a region can have: the key of its name in `src/i18n` and its `#rrggbb`.
pub const COLORS: [(&str, &str); 8] = [
    ("track.color.teal", "#66d5ba"),
    ("track.color.cyan", "#5cd0ea"),
    ("track.color.blue", "#92c1fd"),
    ("track.color.violet", "#c3b0fd"),
    ("track.color.magenta", "#eaa3da"),
    ("track.color.rose", "#f89fbb"),
    ("track.color.lime", "#c8c26b"),
    ("track.color.steel", "#b4bfca"),
];

/// A row of a menu: the key of its words, what it does, and whether it is ticked.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Row {
        key: &'static str,
        action: Action,
        checked: bool,
    },
    Rule,
    /// A row that cannot be chosen now.
    Off {
        key: &'static str,
    },
    Sub {
        key: &'static str,
        rows: Vec<(&'static str, Action, bool)>,
    },
}

/// The rows of the menu for a right-click on `spot`, as `MarkerLane.tsx` lists them.
pub fn menu(spot: &Spot) -> Vec<Item> {
    let row = |key, action| Item::Row {
        key,
        action,
        checked: false,
    };
    match spot {
        Spot::Lane(at) => vec![
            row("marks.menu.addMarker", Action::AddMarker(*at)),
            row("marks.menu.addTempo", Action::AddTempo(*at)),
        ],
        Spot::Controls(at) => vec![
            row("show.addWait", Action::AddWait(*at)),
            row("show.addLoop", Action::AddLoop(*at)),
        ],
        Spot::Mark { kind, id, hex } => {
            let mut rows = Vec::new();
            if *kind != MarkKind::Tempo {
                rows.push(row("marks.rename", Action::Rename(id.clone())));
            }
            if matches!(kind, MarkKind::Marker | MarkKind::Region) {
                let color = |hex: Option<String>| Action::Color {
                    kind: *kind,
                    id: id.clone(),
                    hex,
                };
                let mut colors = vec![("track.color.default", color(None), hex.is_none())];
                colors.extend(COLORS.iter().map(|(key, value)| {
                    (
                        *key,
                        color(Some((*value).to_owned())),
                        hex.as_deref() == Some(*value),
                    )
                }));
                rows.push(Item::Sub {
                    key: "marks.color",
                    rows: colors,
                });
            }
            if !rows.is_empty() {
                rows.push(Item::Rule);
            }
            rows.push(row(
                "marks.delete",
                Action::Delete {
                    kind: *kind,
                    id: id.clone(),
                },
            ));
            rows
        }
    }
}

impl Action {
    /// The edit a row makes of the timeline `timeline`; `words` names what it adds. `Rename` is typed first.
    pub fn request(&self, timeline: &str, words: &dyn Fn(&str) -> String) -> Option<Request> {
        let timeline = timeline.to_owned();
        Some(match self {
            Action::Rename(_)
            | Action::RenameTrack(_)
            | Action::RenameClip(_)
            | Action::CopyCurves(_)
            | Action::PasteCurves
            | Action::Normalise
            | Action::ShowCurve(_)
            | Action::TypePoint { .. }
            | Action::RenameTimeline(_)
            | Action::RemoveTimeline(_)
            | Action::GoTo(_)
            | Action::Key(_) => return None,
            Action::Edit(request) => request.clone(),
            Action::AddNote { track, at } => Request::AddNote {
                track: track.clone(),
                at: *at,
                track_name: words("track.kind.notes"),
            },
            Action::AddText { track, at } => Request::AddText {
                track: track.clone(),
                at: *at,
                text: words("textClip.new"),
                track_name: words("textClip.track"),
            },
            Action::AddTrack(kind) => Request::AddTrack {
                kind: *kind,
                name: words(kind.name_key()),
            },
            Action::AddEvent { kind, track, at } => Request::AddEvent {
                kind: *kind,
                track: track.clone(),
                at: *at,
                name: words(match kind {
                    CueTrackKind::Midi => "track.kind.midi",
                    CueTrackKind::Osc => "track.kind.osc",
                    CueTrackKind::Dmx => "track.kind.dmx",
                }),
            },
            Action::Color { kind, id, hex } => {
                let (id, color) = (id.clone(), hex.clone());
                Request::Marks(if *kind == MarkKind::Region {
                    MarksOp::SetRegionColor { id, color }
                } else {
                    MarksOp::SetMarkerColor { id, color }
                })
            }
            Action::Delete { kind, id } => {
                let id = id.clone();
                match kind {
                    MarkKind::Marker => Request::Marks(MarksOp::RemoveMarker { id }),
                    MarkKind::Region => Request::Marks(MarksOp::RemoveRegion { id }),
                    MarkKind::Tempo => Request::Marks(MarksOp::RemoveTempoChange { id }),
                    MarkKind::Wait | MarkKind::Loop => Request::RemoveControl { timeline, id },
                }
            }
            Action::AddMarker(at) => Request::Marks(MarksOp::AddMarker {
                at: *at,
                label: words("marks.marker.label"),
            }),
            Action::AddTempo(at) => Request::TempoChange { timeline, at: *at },
            Action::AddWait(at) => Request::AddControl {
                timeline,
                at: *at,
                looped: false,
                name: words("show.wait"),
            },
            Action::AddLoop(at) => Request::AddControl {
                timeline,
                at: *at,
                looped: true,
                name: words("show.loop"),
            },
        })
    }
}

/// The name typed for a mark: the edit it asks, `None` for a blank name or a mark that cannot be renamed.
pub fn rename(
    kind: MarkKind,
    id: &str,
    text: &str,
    controls: &[TimelineControl],
    timeline: &str,
) -> Option<Request> {
    let name = text.trim();
    if name.is_empty() {
        return None;
    }
    let (id, name) = (id.to_owned(), name.to_owned());
    match kind {
        MarkKind::Marker => Some(Request::Marks(MarksOp::RenameMarker { id, name })),
        MarkKind::Region => Some(Request::Marks(MarksOp::RenameRegion { id, name })),
        MarkKind::Tempo => None,
        MarkKind::Wait | MarkKind::Loop => {
            let mut control = controls.iter().find(|c| c.id == id)?.clone();
            control.name = name;
            Some(Request::PutControl {
                timeline: timeline.to_owned(),
                control,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::edit::{Grid, Sources};
    use super::*;

    fn mark(id: &str, kind: MarkKind, start: f64, end: f64) -> Mark {
        Mark {
            id: id.into(),
            kind,
            start,
            end,
            name: id.into(),
            color: None,
            hex: None,
        }
    }

    fn off() -> Magnet {
        Magnet {
            on: false,
            sources: Sources::default(),
            grid: Grid::Off,
            px: 1.0,
        }
    }

    fn on(grid: Grid) -> Magnet {
        Magnet {
            on: true,
            sources: Sources::default(),
            grid,
            px: 1.0,
        }
    }

    #[test]
    fn a_press_should_find_the_mark_drawn_on_top_and_the_edge_of_a_region() {
        let marks = [
            mark("r", MarkKind::Region, 100.0, 300.0),
            mark("m", MarkKind::Marker, 200.0, 200.0),
        ];
        assert_eq!(hit(&marks, 1.0, 205.0), Some((1, RailPart::Body)));
        assert_eq!(hit(&marks, 1.0, 102.0), Some((0, RailPart::Start)));
        assert_eq!(hit(&marks, 1.0, 298.0), Some((0, RailPart::End)));
        assert_eq!(hit(&marks, 1.0, 150.0), Some((0, RailPart::Body)));
        assert_eq!(hit(&marks, 1.0, 50.0), None);
        // A region too narrow for edges is only a body.
        let narrow = [mark("r", MarkKind::Region, 100.0, 108.0)];
        assert_eq!(hit(&narrow, 1.0, 101.0), Some((0, RailPart::Body)));
    }

    #[test]
    fn a_marker_should_follow_the_pointer_onto_a_target_and_never_before_the_start() {
        let target = Target {
            frame: 500.0,
            source: Source::Items,
        };
        let origin = Target {
            frame: 0.0,
            source: Source::Origin,
        };
        let m = mark("m", MarkKind::Marker, 100.0, 100.0);
        let drag = Drag::new(&m, RailPart::Body, 100.0, vec![origin, target]);
        let placed = drag.place(496.0, &on(Grid::Off), false);
        assert_eq!((placed.start, placed.guide), (500.0, Some(500.0)));
        assert_eq!(drag.place(-30.0, &off(), false).start, 0.0);
        // Alt turns the magnet the other way for the gesture.
        assert_eq!(drag.place(496.0, &on(Grid::Off), true).start, 496.0);
        // The origin is not a target.
        assert_eq!(drag.place(3.0, &on(Grid::Off), false).start, 3.0);
        assert_eq!(
            drag.request(&placed, "t", &[]),
            Some(Request::Marks(MarksOp::MoveMarker {
                id: "m".into(),
                at: 500
            }))
        );
        assert_eq!(
            drag.request(&drag.place(100.0, &off(), false), "t", &[]),
            None
        );
    }

    #[test]
    fn a_region_should_move_whole_and_resize_by_an_edge_without_collapsing() {
        let r = mark("r", MarkKind::Region, 100.0, 300.0);
        let body = Drag::new(&r, RailPart::Body, 150.0, Vec::new());
        let moved = body.place(170.0, &off(), false);
        assert_eq!((moved.start, moved.end), (120.0, 320.0));
        let early = body.place(10.0, &off(), false);
        assert_eq!((early.start, early.end), (0.0, 200.0));
        let start = Drag::new(&r, RailPart::Start, 100.0, Vec::new());
        assert_eq!(start.place(400.0, &off(), false).start, 299.0);
        let end = Drag::new(&r, RailPart::End, 300.0, Vec::new());
        assert_eq!(end.place(50.0, &off(), false).end, 101.0);
        assert_eq!(
            end.request(&end.place(350.0, &off(), false), "t", &[]),
            Some(Request::Marks(MarksOp::SetRegion {
                id: "r".into(),
                start: 100,
                end: 350
            }))
        );
    }

    #[test]
    fn a_tempo_change_should_not_snap_and_a_loop_should_keep_its_turns() {
        let t = mark("c", MarkKind::Tempo, 600.0, 600.0);
        let drag = Drag::new(
            &t,
            RailPart::Body,
            600.0,
            vec![Target {
                frame: 700.0,
                source: Source::Items,
            }],
        );
        assert_eq!(drag.place(698.0, &on(Grid::Off), false).start, 698.0);

        let control = TimelineControl {
            id: "l".into(),
            name: "Loop".into(),
            at: 100,
            kind: ControlKind::Loop {
                end: 200,
                turns: Some(3),
            },
        };
        let l = mark("l", MarkKind::Loop, 100.0, 200.0);
        let drag = Drag::new(&l, RailPart::Body, 150.0, Vec::new());
        let placed = drag.place(160.0, &off(), false);
        let Some(Request::PutControl { control: put, .. }) = drag.request(&placed, "t", &[control])
        else {
            panic!("a loop moved is put again");
        };
        assert_eq!(
            (put.at, put.kind),
            (
                110,
                ControlKind::Loop {
                    end: 210,
                    turns: Some(3)
                }
            )
        );
    }

    #[test]
    fn a_region_should_be_drawn_from_the_press_in_either_direction() {
        let draw = Draw::new(400.0, &off(), false, Vec::new());
        let back = draw.place(250.0, &off(), false);
        assert_eq!((back.start, back.end), (250.0, 400.0));
        assert_eq!(
            draw.request(&back, "Region"),
            Some(Request::Marks(MarksOp::AddRegion {
                start: 250,
                end: 400,
                label: "Region".into()
            }))
        );
        assert_eq!(
            draw.request(&draw.place(400.0, &off(), false), "Region"),
            None
        );
    }

    #[test]
    fn the_tempo_popover_should_refuse_a_tempo_out_of_range_and_edit_in_place() {
        let change = TempoChange {
            id: "c".into(),
            at: 600,
            bpm: 90.0,
            beats_per_bar: 6,
            beat_unit: 8,
        };
        let form = TempoForm::of(&[change], "c").unwrap();
        assert_eq!(form.with_bpm("5"), None);
        assert_eq!(
            form.with_bpm("100,5"),
            Some(Request::Marks(MarksOp::SetTempoAt {
                at: 600,
                bpm: 100.5,
                beats_per_bar: 6,
                beat_unit: 8
            }))
        );
        assert!(matches!(
            form.with_unit(4),
            Request::Marks(MarksOp::SetTempoAt {
                beat_unit: 4,
                beats_per_bar: 6,
                ..
            })
        ));
        assert!(TempoForm::of(&[], "c").is_none());
    }

    #[test]
    fn the_control_popover_should_parse_what_is_typed() {
        let control = TimelineControl {
            id: "l".into(),
            name: "Loop".into(),
            at: 100,
            kind: ControlKind::Loop {
                end: 200,
                turns: None,
            },
        };
        let form = ControlForm::of(&[control], "t", "l").unwrap();
        let rate = FrameRate::Fps25;
        assert_eq!(form.typed(Field::Name, "  ", rate), Err(Refused::Name));
        assert_eq!(form.typed(Field::At, "x", rate), Err(Refused::Timecode));
        assert_eq!(form.typed(Field::Turns, "0", rate), Err(Refused::Number));
        assert_eq!(form.typed(Field::Name, "Loop", rate), Ok(None));
        let Ok(Some(Request::PutControl { control, .. })) = form.typed(Field::End, "0:10", rate)
        else {
            panic!("the end is typed");
        };
        assert_eq!(
            control.kind,
            ControlKind::Loop {
                end: 10,
                turns: None
            }
        );
        let Some(Request::PutControl { control, .. }) = form.repeat(true) else {
            panic!("a fixed number of turns");
        };
        assert_eq!(
            control.kind,
            ControlKind::Loop {
                end: 200,
                turns: Some(2)
            }
        );
        assert_eq!(form.repeat(false), None);
    }

    #[test]
    fn the_menus_should_list_what_react_lists() {
        let keys = |spot: &Spot| {
            menu(spot)
                .iter()
                .map(|item| match item {
                    Item::Row { key, .. } | Item::Sub { key, .. } => *key,
                    Item::Rule => "-",
                    Item::Off { key } => *key,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            keys(&Spot::Lane(10)),
            ["marks.menu.addMarker", "marks.menu.addTempo"]
        );
        let marker = Spot::Mark {
            kind: MarkKind::Marker,
            id: "m".into(),
            hex: Some("#66d5ba".into()),
        };
        assert_eq!(
            keys(&marker),
            ["marks.rename", "marks.color", "-", "marks.delete"]
        );
        let Item::Sub { rows, .. } = &menu(&marker)[1] else {
            panic!("the colours are a submenu");
        };
        assert_eq!(rows.iter().filter(|r| r.2).count(), 1);
        assert!(rows[1].2, "the teal row is ticked");
        let tempo = Spot::Mark {
            kind: MarkKind::Tempo,
            id: "c".into(),
            hex: None,
        };
        assert_eq!(keys(&tempo), ["marks.delete"]);
    }

    #[test]
    fn a_row_should_ask_the_edit_it_names() {
        let say = |key: &str| format!("<{key}>");
        assert_eq!(
            Action::AddMarker(7).request("t", &say),
            Some(Request::Marks(MarksOp::AddMarker {
                at: 7,
                label: "<marks.marker.label>".into()
            }))
        );
        assert_eq!(
            Action::AddLoop(7).request("t", &say),
            Some(Request::AddControl {
                timeline: "t".into(),
                at: 7,
                looped: true,
                name: "<show.loop>".into()
            })
        );
        assert_eq!(Action::Rename("m".into()).request("t", &say), None);
        assert_eq!(
            rename(MarkKind::Marker, "m", " Verse ", &[], "t"),
            Some(Request::Marks(MarksOp::RenameMarker {
                id: "m".into(),
                name: "Verse".into()
            }))
        );
        assert_eq!(rename(MarkKind::Marker, "m", " ", &[], "t"), None);
    }
}
