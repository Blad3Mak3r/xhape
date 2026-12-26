//! The timeline of the cue editor: puts `xhape_app::timeline_view` (what is in view, worked out there) into
//! the models of `ui/timeline.slint`. Nothing here decides what a scroll or a zoom means beyond forwarding it;
//! the maths is the backend's. What it does own is the toolkit's side: the models that are written only where
//! they changed, and the cache of the pictures over the clips.

mod draw;
mod gestures;
mod naming;
mod rail_gestures;
mod selection;

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

use self::draw::{TileCache, bend_grips, circles, color, kind_number, path};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use xhape_app::timeline_view::blocks::{self, Handle, Stretch};
use xhape_app::timeline_view::context::{self, Spot as Where};
use xhape_app::timeline_view::edit::{
    self, BEAT_UNITS, Drag, Grid, GridStep, Magnet, Part, Request, Sources, mark_frames,
};
use xhape_app::timeline_view::follow::Follower;
use xhape_app::timeline_view::inspector::{self, Live, Outcome, Panel, Say, Shape, Slide};
use xhape_app::timeline_view::lanes::{
    CLIP_INSET, CONTROL_RAIL_H, Item, Kind, Lanes, MARKER_RAIL_H, Media, RULER_H, Slot, View,
    VoiceMedia, Words, dim,
};
use xhape_app::timeline_view::marks::{self, Mark, MarkKind, MarkSlot};
use xhape_app::timeline_view::meter::{self, Bar};
use xhape_app::timeline_view::rails::{self, ControlForm, Field, Placed, Spot, TempoForm};
use xhape_app::timeline_view::scale::{
    self, DEFAULT_PX_PER_FRAME, PixelRange, TickPositions, clamp_zoom, frame_x,
};
use xhape_app::timeline_view::tiles::{TileReq, draw_thumbs, draw_wave};
use xhape_project::{
    BeatSegment, Bezier, ClipCurve, ENVELOPE_TICKS_PER_FRAME, EnvCurve, ItemOp, Project,
    TempoChange, TempoMap, Timeline, TimelineControl, moved_points,
};

use crate::editor;
use xhape_project::{Onto, Ripple};

use crate::{
    ClipSlot, EditorWindow, Ghost, HeaderRow, InspectorRow, LaneRow, MarkRow, TickMark,
    TimelineData,
};
use crate::{MenuEntry, MenuKind, TabItem};

/// Each wheel step of Ctrl+wheel and each press of a zoom button changes the zoom by this much.
const ZOOM_STEP: f64 = 1.25;
/// What a notch of a wheel scrolls, in logical pixels.
const WHEEL_NOTCH: f64 = 60.0;
/// Room under the last lane in the scroll, for the hint of the headers.
const FILLER_H: f64 = 44.0;
const PHOSPHOR: Color = Color::from_rgb_u8(0xb4, 0xe9, 0x66);
const PHOSPHOR_DIM: Color = Color::from_rgb_u8(0x6b, 0x8d, 0x38);
const AMBER: Color = Color::from_rgb_u8(0xf9, 0xb7, 0x3f);
const AMBER_DIM: Color = Color::from_rgb_u8(0x9e, 0x71, 0x1e);

fn len(px: f64) -> f32 {
    px as f32
}

/// Pixels each timeline tab is wide (`TimelineData.tab-w`), so that where a dragged one lands is worked out here.
const TAB_W: f64 = 104.0;
/// Pixels from the left of a header to its name, and from its right edge to the end of the name's room.
const NAME_FROM: f64 = 46.0;
const NAME_TO: f64 = 40.0 + SWITCH_W;
/// A switch of the header: solo, and the lock while it is on.
const SWITCH_W: f64 = 28.0;
/// The width of the headers (`Theme.header-w`).
const HEADER_W: f64 = 248.0;

/// What a name that is being typed belongs to, when it is not a mark of a rail.
#[derive(Debug, Clone, PartialEq)]
enum Naming {
    Track(String),
    Clip(String),
    Timeline(String),
    /// The value of a point of a curve of a clip.
    Point(String, ClipCurve, usize),
}

/// What the timeline of the window is showing, and the models it writes into.
pub struct TimelineView {
    lanes: Lanes,
    media: Media,
    segments: Vec<BeatSegment>,
    marks: Vec<Mark>,
    controls: Vec<Mark>,
    px: f64,
    scroll_x: f64,
    scroll_y: f64,
    view_w: f64,
    view_h: f64,
    scale: u32,
    bars: bool,
    follow: bool,
    follower: Follower,
    playhead: f64,
    playing: bool,
    hover: Option<f64>,
    /// The clip the pointer is over, whose grips show.
    hot: Option<String>,
    cache: TileCache,
    // The models and what was last written into them.
    lane_rows: Rc<VecModel<LaneRow>>,
    pools: Vec<Rc<VecModel<ClipSlot>>>,
    shadow: Vec<Vec<Slot>>,
    headers: Rc<VecModel<HeaderRow>>,
    bars_meter: Vec<Bar>,
    ticks: Rc<VecModel<TickMark>>,
    ticks_key: Option<(PixelRange, u64, bool, u64)>,
    marks_model: Rc<VecModel<MarkRow>>,
    marks_shown: Vec<MarkSlot>,
    controls_model: Rc<VecModel<MarkRow>>,
    controls_shown: Vec<MarkSlot>,
    scratch: Vec<Slot>,
    // Editing: what is selected, the gesture under the pointer, and the magnet and ripple.
    selected: Vec<String>,
    picked: HashSet<String>,
    /// The track whose header was clicked, shown in the panel while no item is selected.
    selected_track: Option<String>,
    /// The point of a curve that was pressed last, as the clip, the curve and its index, while that clip stays selected.
    selected_point: Option<(String, ClipCurve, Vec<usize>)>,
    /// The curve drawn over the pictures of the video clips.
    picture: ClipCurve,
    /// What the SELECTION panel lists now, and the model it is drawn from.
    panel: Option<Panel>,
    inspector: Rc<VecModel<InspectorRow>>,
    gesture: Gesture,
    snap_on: bool,
    sources: Sources,
    ripple: Ripple,
    step: GridStep,
    /// Real frames a second of the timeline, for the one-second grid step.
    fps: f64,
    mark_frames: Vec<f64>,
    // The rails: the timeline they edit, its tempo changes and controls (for what the popovers edit), the mark
    // that is picked and the one whose name is being typed, and the drag under the pointer.
    timeline_id: String,
    tempo_changes: Vec<TempoChange>,
    control_items: Vec<TimelineControl>,
    picked_mark: Option<String>,
    renaming: Option<String>,
    naming: Option<Naming>,
    rail: RailGesture,
}

/// What the user did in a row of the SELECTION panel.
pub enum Used<'a> {
    Text(&'a str),
    Pick(usize),
    Press(bool),
    Slide(Slide),
}

/// A row of the panel as the window draws it.
fn inspector_row(row: &inspector::Row) -> InspectorRow {
    let entry = |(index, label): (usize, &String)| MenuEntry {
        kind: match row.headings.get(index) {
            Some(true) => MenuKind::Heading,
            _ => MenuKind::Item,
        },
        label: label.as_str().into(),
        shortcut: SharedString::new(),
        checked: false,
        disabled: false,
        flag: Default::default(),
        sub: ModelRc::default(),
    };
    InspectorRow {
        shape: match row.shape {
            Shape::Note => 0,
            Shape::Title => 1,
            Shape::Fact => 2,
            Shape::Text => 3,
            Shape::Mono => 4,
            Shape::Area => 5,
            Shape::Choice => 6,
            Shape::Check => 7,
            Shape::Button => 8,
            Shape::Danger => 9,
            Shape::Swatches => 10,
            Shape::Cells => 11,
            Shape::Progress => 12,
            Shape::Warning => 13,
            Shape::Slider => 14,
            Shape::Colour => 15,
            Shape::Effect => 16,
        },
        key: row.key.as_str().into(),
        label: row.label.as_str().into(),
        value: row.value.as_str().into(),
        note: row.note.as_str().into(),
        invalid: row.fault,
        disabled: row.disabled,
        current: row.current,
        cells: ModelRc::new(VecModel::from(
            row.cells
                .iter()
                .map(|c| SharedString::from(c.as_str()))
                .collect::<Vec<_>>(),
        )),
        options: if row.shape == Shape::Choice {
            ModelRc::new(VecModel::from(
                row.choices
                    .iter()
                    .enumerate()
                    .map(entry)
                    .collect::<Vec<_>>(),
            ))
        } else {
            ModelRc::default()
        },
        colors: if row.shape == Shape::Swatches {
            ModelRc::new(VecModel::from(
                row.choices
                    .iter()
                    .filter_map(|hex| xhape_app::timeline_view::lanes::hex(hex))
                    .map(|[r, g, b]| Color::from_rgb_u8(r, g, b))
                    .collect::<Vec<_>>(),
            ))
        } else {
            ModelRc::default()
        },
        fraction: row.fraction,
        unity: row.unity,
        swatch: xhape_app::timeline_view::lanes::hex(&row.value)
            .filter(|_| row.shape == Shape::Colour)
            .map(|[r, g, b]| Color::from_rgb_u8(r, g, b))
            .unwrap_or_default(),
        first: row.first,
        last: row.last,
        fonts: row.fonts,
    }
}

/// The pointer gesture in progress on a rail. Positions are content pixels.
#[derive(Default)]
enum RailGesture {
    #[default]
    None,
    Move {
        rail: u8,
        index: usize,
        press_x: f64,
        drag: rails::Drag,
        moved: bool,
        placed: Option<Placed>,
    },
    Draw {
        press_x: f64,
        draw: rails::Draw,
        moved: bool,
        placed: Option<Placed>,
    },
}

/// The id of the region that shows a drawing, before it is a region.
const DRAWING: &str = "~drawing";

/// What a click that did not move does once released, for an item that was already in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    None,
    /// The group becomes the one item.
    Collapse,
    /// The item leaves the group.
    Toggle,
}

/// The pointer gesture in progress on the lanes. Positions are content pixels.
#[derive(Default)]
enum Gesture {
    #[default]
    None,
    Drag {
        press_x: f64,
        id: String,
        drag: Drag,
        click: Click,
        by: i64,
        /// The track it is over, when it changes track.
        onto: Option<Onto>,
    },
    Trim {
        id: String,
        video: bool,
        end: bool,
        /// With Ctrl held the clip plays slower or faster, and does not show more or less of its file.
        stretch: bool,
        edge: f64,
        to: f64,
        other: f64,
        targets: Vec<edit::Target>,
    },
    /// The grip that makes a fade: `to` is the frame it is dragged to, `was` the clip before the drag.
    Fade {
        video: bool,
        of: ClipCurve,
        out: bool,
        to: Option<f64>,
        targets: Vec<edit::Target>,
        was: Box<Item>,
    },
    /// A point of a curve: `moved` is where it lands, as (thousandths of a frame in the file, dB or opacity).
    Point {
        id: String,
        of: ClipCurve,
        index: usize,
        press: (f64, f64),
        moved: Option<(i64, f32)>,
        targets: Vec<edit::Target>,
        was: Vec<xhape_project::CurvePoint>,
    },
    /// A handle that bends a line. `grab` is what to take from the pointer to have the handle in the pixels of the clip's
    /// box, `was` the clip before the drag.
    Bend {
        of: ClipCurve,
        from: usize,
        second: bool,
        stretch: Stretch,
        grab: (f64, f64),
        was: Box<Item>,
        bezier: Bezier,
        moved: bool,
    },
    Box {
        x0: f64,
        y0: f64,
        base: Vec<String>,
    },
}

/// The modifier keys held with a press.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    /// Ctrl, or Cmd on a Mac.
    pub ctrl: bool,
    pub alt: bool,
}

impl Default for TimelineView {
    fn default() -> Self {
        let empty = Timeline::new("", xhape_core::FrameRate::Fps25);
        let say = |key: &str| key.to_owned();
        Self {
            lanes: Lanes::build(
                &empty,
                &HashMap::new(),
                &HashMap::new(),
                &Media::default(),
                &Words { say: &say },
            ),
            media: Media::default(),
            segments: Vec::new(),
            marks: Vec::new(),
            controls: Vec::new(),
            px: DEFAULT_PX_PER_FRAME,
            scroll_x: 0.0,
            scroll_y: 0.0,
            view_w: 900.0,
            view_h: 400.0,
            scale: 1,
            bars: false,
            follow: true,
            follower: Follower::default(),
            playhead: 0.0,
            playing: false,
            hover: None,
            hot: None,
            cache: TileCache::default(),
            lane_rows: Rc::default(),
            pools: Vec::new(),
            shadow: Vec::new(),
            headers: Rc::default(),
            bars_meter: Vec::new(),
            ticks: Rc::default(),
            ticks_key: None,
            marks_model: Rc::default(),
            marks_shown: Vec::new(),
            controls_model: Rc::default(),
            controls_shown: Vec::new(),
            scratch: Vec::new(),
            selected: Vec::new(),
            picked: HashSet::new(),
            selected_track: None,
            selected_point: None,
            picture: ClipCurve::default(),
            panel: None,
            inspector: Rc::default(),
            gesture: Gesture::None,
            snap_on: true,
            sources: Sources::default(),
            ripple: Ripple::Off,
            step: GridStep::Auto,
            fps: 25.0,
            mark_frames: Vec::new(),
            timeline_id: String::new(),
            tempo_changes: Vec::new(),
            control_items: Vec::new(),
            picked_mark: None,
            renaming: None,
            naming: None,
            rail: RailGesture::None,
        }
    }
}

impl TimelineView {
    /// Hands the models to the window's `TimelineData`.
    pub fn attach(&self, window: &EditorWindow) {
        let data = window.global::<TimelineData>();
        data.set_lanes(ModelRc::from(self.lane_rows.clone()));
        data.set_headers(ModelRc::from(self.headers.clone()));
        data.set_inspector(ModelRc::from(self.inspector.clone()));
        data.set_ticks(ModelRc::from(self.ticks.clone()));
        data.set_marks(ModelRc::from(self.marks_model.clone()));
        data.set_controls(ModelRc::from(self.controls_model.clone()));
        data.set_follow(self.follow);
        data.set_tab_w(len(TAB_W));
    }

    pub fn set_media(&mut self, media: Media) {
        self.media = media;
    }

    /// What the operator's view says of each order, for the voice lanes.
    pub fn set_voice(&mut self, views: Vec<xhape_project::VoiceView>) {
        self.media.voice = views
            .into_iter()
            .map(|view| {
                let range = view.start.zip(view.length);
                (
                    view.id,
                    VoiceMedia {
                        status: view.status,
                        range,
                        before_origin: view.before_origin,
                    },
                )
            })
            .collect();
    }

    pub fn media(&self) -> &Media {
        &self.media
    }

    /// Rebuilds the lanes from the active timeline of `project`, keeping the zoom and the scroll.
    pub fn load(
        &mut self,
        window: &EditorWindow,
        project: &Project,
        active: &str,
        say: &dyn Fn(&str) -> String,
    ) {
        let Some(timeline) = project.timeline(active).or(project.timelines.first()) else {
            return;
        };
        let audio_names = project
            .assets
            .iter()
            .map(|a| (a.id.clone(), (a.name.clone(), a.bpm)))
            .collect();
        let video_names = project
            .videos
            .iter()
            .map(|v| (v.id.clone(), v.name.clone()))
            .collect();
        self.lanes = Lanes::build(
            timeline,
            &audio_names,
            &video_names,
            &self.media,
            &Words { say },
        );
        self.lanes
            .show(self.picture, &say(context::curve_keys(self.picture).0));
        // An undo can take points away that were selected.
        if let Some((id, of, picked)) = &mut self.selected_point {
            let count = self
                .lanes
                .index
                .get(id.as_str())
                .map_or(0, |&(l, i)| self.lanes.lanes[l].items[i].points(*of).len());
            picked.retain(|index| *index < count);
            if picked.is_empty() {
                self.selected_point = None;
            }
        }
        let (num, den) = timeline.timecode.frame_rate.fraction();
        self.fps = num as f64 / den as f64;
        self.segments = TempoMap::of(timeline).beat_segments(self.fps);
        (self.marks, self.controls) = marks::of(timeline);
        self.mark_frames = mark_frames(&self.marks);
        self.timeline_id.clone_from(&timeline.id);
        self.bars = project.ruler_bars;
        self.tempo_changes.clone_from(&timeline.tempo_changes);
        self.control_items.clone_from(&timeline.controls);
        let known = |id: &String| self.marks.iter().chain(&self.controls).any(|m| &m.id == id);
        if self.picked_mark.as_ref().is_some_and(|id| !known(id)) {
            self.picked_mark = None;
        }
        if self.renaming.as_ref().is_some_and(|id| !known(id)) {
            self.stop_rename(window);
        }
        self.rail = RailGesture::None;
        self.gesture = Gesture::None;
        self.selected.retain(|id| self.lanes.index.contains_key(id));
        if self
            .selected_track
            .as_ref()
            .is_some_and(|id| !self.lanes.lanes.iter().any(|l| &l.id == id))
        {
            self.selected_track = None;
        }
        self.picked = self.selected.iter().cloned().collect();
        self.pools.clear();
        self.shadow.clear();
        self.bars_meter = vec![Bar::default(); self.lanes.lanes.len()];
        let mut rows = Vec::new();
        let mut headers = Vec::new();
        for lane in &self.lanes.lanes {
            let pool = Rc::new(VecModel::from(vec![ClipSlot::default(); lane.pool()]));
            let (trace, trace_dim) = match (lane.color, lane.kind.is_audio()) {
                (Some(c), _) => (color(c), color(dim(c))),
                (None, true) => (PHOSPHOR, PHOSPHOR_DIM),
                (None, false) => (AMBER, AMBER_DIM),
            };
            rows.push(LaneRow {
                y: len(lane.y),
                h: len(lane.h),
                kind: kind_number(lane.kind),
                silent: lane.silent,
                locked: lane.locked,
                collapsed: lane.collapsed,
                trace,
                trace_dim,
                slots: ModelRc::from(pool.clone()),
            });
            headers.push(HeaderRow {
                y: len(lane.y),
                h: len(lane.h),
                kind: kind_number(lane.kind),
                name: lane.name.as_str().into(),
                muted: lane.muted,
                solo: lane.solo,
                silent: lane.silent,
                locked: lane.locked,
                collapsed: lane.collapsed,
                trace,
                colored: lane.color.is_some(),
                fader: meter::db_to_fader(lane.gain_db),
                unity: meter::db_to_fader(0.0),
                gain: meter::format_db(lane.gain_db).into(),
                lit: 0,
                clipped: false,
                output: timeline
                    .tracks
                    .iter()
                    .find(|t| t.id == lane.id)
                    .and_then(|t| inspector::track_output(project, t, &|k, _| say(k)))
                    .unwrap_or_default()
                    .into(),
                selected: self.selected_track.as_deref() == Some(lane.id.as_str()),
            });
            self.pools.push(pool);
            self.shadow.push(vec![Slot::default(); lane.pool()]);
        }
        self.lane_rows.set_vec(rows);
        self.headers.set_vec(headers);
        self.ticks_key = None;
        self.marks_shown.clear();
        self.controls_shown.clear();
        self.scale = window.window().scale_factor().round().max(1.0) as u32;
        self.update(window);
        self.show_popover(window);
    }

    fn rows_h(&self) -> f64 {
        self.lanes.rows_h + FILLER_H
    }

    fn content_w(&self) -> f64 {
        self.lanes.content_width(self.px, self.view_w)
    }

    fn clamp_scroll(&mut self) {
        self.scroll_x = self
            .scroll_x
            .clamp(0.0, (self.content_w() - self.view_w).max(0.0));
        self.scroll_y = self
            .scroll_y
            .clamp(0.0, (self.rows_h() - self.view_h).max(0.0));
    }

    /// Writes what changed into the window: the slots of every lane, the ticks and the marks.
    pub fn update(&mut self, window: &EditorWindow) {
        self.clamp_scroll();
        let view = View {
            px: self.px,
            scroll_x: self.scroll_x,
            scroll_y: self.scroll_y,
            width: self.view_w,
            height: self.view_h,
            scale: self.scale,
        };
        let chosen = self.selected.first().and_then(|id| self.chosen(id));
        let points = self
            .selected
            .first()
            .and_then(|id| self.points(id))
            .map(|(of, picked)| (of, picked.to_vec()));
        for (at, lane) in self.lanes.lanes.iter().enumerate() {
            // A lane under or over the viewport is not drawn: its pool is left as it was.
            let below = lane.y > self.scroll_y + self.view_h;
            let above = lane.y + lane.h < self.scroll_y;
            if below || above {
                continue;
            }
            self.lanes.fill(lane, &view, &self.media, &mut self.scratch);
            for slot in &mut self.scratch {
                slot.selected = !slot.id.is_empty() && self.picked.contains(&slot.id);
                if slot.selected
                    && let Some(&(l, i)) = self.lanes.index.get(&slot.id)
                {
                    let chosen = chosen.filter(|_| self.selected[0] == slot.id);
                    let points = points.as_ref().filter(|_| self.selected[0] == slot.id);
                    let lane = &self.lanes.lanes[l];
                    slot.chosen = lane
                        .curves(&lane.items[i], self.px)
                        .iter()
                        .flat_map(|(strip, all)| {
                            let of = strip.of;
                            blocks::env_squares(all, strip)
                                .into_iter()
                                .filter(move |(index, ..)| {
                                    points.is_some_and(|(curve, picked)| {
                                        *curve == of && picked.contains(index)
                                    })
                                })
                                .map(|(_, x, y)| (x, y))
                        })
                        .collect();
                    slot.bends = lane
                        .bends(&lane.items[i], self.px, chosen)
                        .iter()
                        .map(|(_, _, stretch, bezier)| {
                            let ([a, b], [first, second]) =
                                (stretch.ends(), stretch.handles(bezier));
                            [[a, first], [b, second]]
                        })
                        .collect();
                }
                slot.hot = !slot.id.is_empty() && self.hot.as_deref() == Some(slot.id.as_str());
            }
            for (index, slot) in self.scratch.iter().enumerate() {
                if self.shadow[at][index] != *slot {
                    let row = Self::row(slot, &mut self.cache, &self.media, self.scale);
                    self.pools[at].set_row_data(index, row);
                    self.shadow[at][index].clone_from(slot);
                }
            }
        }
        let data = window.global::<TimelineData>();
        data.set_scroll_x(len(self.scroll_x));
        data.set_scroll_y(len(self.scroll_y));
        data.set_content_w(len(self.content_w()));
        data.set_rows_h(len(self.lanes.rows_h));
        data.set_zoom_text(format!("{}%", (self.px / DEFAULT_PX_PER_FRAME * 100.0).round()).into());
        self.update_ticks();
        self.update_marks();
        self.place_playhead(window);
    }

    fn row(slot: &Slot, cache: &mut TileCache, media: &Media, scale: u32) -> ClipSlot {
        let scale = f64::from(scale.max(1));
        let wave = layer(&slot.wave, cache, media);
        let thumbs = layer(&slot.thumbs, cache, media);
        let wide = |layer: &(&xhape_app::timeline_view::lanes::Layer, Image)| {
            len(f64::from(layer.1.size().width) / scale)
        };
        ClipSlot {
            shown: slot.shown,
            kind: kind_number(slot.kind),
            dense: slot.dense,
            lod: slot.lod,
            x: len(slot.x),
            w: len(slot.w),
            label: slot.label.as_str().into(),
            detail: slot.detail.as_str().into(),
            offline: slot.offline,
            timed: slot.timed,
            selected: slot.selected,
            hot: slot.hot,
            bar: len(slot.bar),
            state: i32::from(slot.state),
            stripes_path: {
                let mut commands = String::new();
                for [a, b] in &slot.stripes {
                    let _ = write!(commands, "M {:.1} {:.1} L {:.1} {:.1} ", a.0, a.1, b.0, b.1);
                }
                commands.into()
            },
            picture_shade: path(std::slice::from_ref(&slot.picture_shade)),
            sound_shade: path(std::slice::from_ref(&slot.sound_shade)),
            envelope_path: path(&slot.curves),
            idle_path: path(&slot.idle),
            points_path: circles(&slot.points),
            chosen_path: circles(&slot.chosen),
            bends_path: path(
                &slot
                    .bends
                    .iter()
                    .flatten()
                    .map(|line| line.to_vec())
                    .collect::<Vec<_>>(),
            ),
            bend_grips_path: bend_grips(&slot.bends),
            fades_path: circles(&slot.fades),
            wave_x: wave.as_ref().map_or(0.0, |(l, _)| len(l.x)),
            wave_y: wave.as_ref().map_or(0.0, |(l, _)| len(l.y)),
            wave_w: wave.as_ref().map_or(0.0, wide),
            thumbs_x: thumbs.as_ref().map_or(0.0, |(l, _)| len(l.x)),
            thumbs_w: thumbs.as_ref().map_or(0.0, wide),
            wave: wave.map(|(_, image)| image).unwrap_or_default(),
            thumbs: thumbs.map(|(_, image)| image).unwrap_or_default(),
        }
    }

    fn update_ticks(&mut self) {
        let range = scale::visible_range(self.scroll_x, self.view_w, self.content_w());
        let key = (range, self.px.to_bits(), self.bars, self.lanes.start);
        if self.ticks_key == Some(key) {
            return;
        }
        self.ticks_key = Some(key);
        let width = self.content_w();
        let positions: TickPositions = if self.bars && !self.segments.is_empty() {
            scale::bar_tick_positions(self.px, &self.segments, width, Some(range))
        } else {
            scale::tick_positions(self.px, self.lanes.nominal_fps, width, Some(range))
        };
        let whole = scale::pick_ticks(self.px, self.lanes.nominal_fps).whole_seconds;
        let (start, rate) = (self.lanes.start, self.rate());
        let mut ticks: Vec<TickMark> = positions
            .minor
            .iter()
            .map(|f| TickMark {
                x: len(frame_x(*f, self.px)),
                major: false,
                label: SharedString::new(),
            })
            .collect();
        for (frame, label) in &positions.major {
            let label = match label {
                Some(text) => text.clone(),
                None => {
                    let full = editor::readout(start + *frame as u64, rate);
                    if whole && !self.bars {
                        full[..8.min(full.len())].to_owned()
                    } else {
                        full
                    }
                }
            };
            ticks.push(TickMark {
                x: len(frame_x(*frame, self.px)),
                major: true,
                label: label.into(),
            });
        }
        self.ticks.set_vec(ticks);
    }

    fn rate(&self) -> xhape_core::FrameRate {
        // Real rate to the nearest the project names; 29.97 shows as drop frame, as the faceplate does.
        match (self.lanes.fps * 1001.0).round() as u64 {
            24_000..=24_100 => xhape_core::FrameRate::Fps24,
            25_000..=25_100 => xhape_core::FrameRate::Fps25,
            30_000..=30_100 => xhape_core::FrameRate::Fps30,
            _ => xhape_core::FrameRate::Fps2997Drop,
        }
    }

    fn update_marks(&mut self) {
        for (marks, shown, model) in [
            (&self.marks, &mut self.marks_shown, &self.marks_model),
            (
                &self.controls,
                &mut self.controls_shown,
                &self.controls_model,
            ),
        ] {
            let now = marks::visible(
                marks,
                self.picked_mark.as_deref(),
                self.scroll_x,
                self.view_w,
                self.px,
            );
            if now != *shown {
                model.set_vec(
                    now.iter()
                        .map(|m| MarkRow {
                            kind: match m.kind {
                                MarkKind::Marker => 0,
                                MarkKind::Region => 1,
                                MarkKind::Tempo => 2,
                                MarkKind::Wait => 3,
                                MarkKind::Loop => 4,
                            },
                            x: len(m.x),
                            w: len(m.w),
                            name: m.name.as_str().into(),
                            color: m.color.map_or(Color::default(), color),
                            selected: m.selected,
                        })
                        .collect::<Vec<_>>(),
                );
                *shown = now;
            }
        }
    }

    fn place_playhead(&self, window: &EditorWindow) {
        let data = window.global::<TimelineData>();
        data.set_playhead_x(len(frame_x(self.playhead, self.px) + 0.0));
        data.set_playing(self.playing);
        let hover = self
            .hover
            .map_or(-1.0, |f| frame_x(f, self.px) - self.scroll_x);
        data.set_hover_x(len(hover));
    }

    // ---- What the user did ----

    pub fn resize(&mut self, window: &EditorWindow, width: f64, height: f64) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        (self.view_w, self.view_h) = (width, height);
        self.scale = window.window().scale_factor().round().max(1.0) as u32;
        self.follower.sync(self.scroll_x);
        self.update(window);
    }

    /// A wheel or trackpad event over the lanes: Ctrl zooms around the pointer, Shift scrolls sideways,
    /// else the lanes scroll. Scrolling by hand turns the follow off. A notch of a wheel is one step of zoom; a
    /// trackpad sends many small ones, which add up.
    pub fn wheel(
        &mut self,
        window: &EditorWindow,
        (dx, dy): (f64, f64),
        ctrl: bool,
        shift: bool,
        pointer: f64,
    ) {
        if ctrl {
            let steps = (dy / WHEEL_NOTCH).clamp(-1.0, 1.0);
            self.zoom_at(window, self.px * ZOOM_STEP.powf(steps), pointer);
            return;
        }
        let (dx, dy) = if shift && dx == 0.0 {
            (dy, 0.0)
        } else {
            (dx, dy)
        };
        self.scroll_to(window, self.scroll_x - dx, self.scroll_y - dy);
        self.set_follow(window, false);
    }

    /// Scrolls to pixels from the origin; `by_hand` scrolls turn the follow off.
    pub fn scroll_to(&mut self, window: &EditorWindow, x: f64, y: f64) {
        (self.scroll_x, self.scroll_y) = (x, y);
        self.clamp_scroll();
        self.follower.sync(self.scroll_x);
        self.update(window);
    }

    pub fn scrolled_by_hand(&mut self, window: &EditorWindow, x: f64, y: f64) {
        self.scroll_to(window, x, y);
        self.set_follow(window, false);
    }

    fn zoom_at(&mut self, window: &EditorWindow, px: f64, pointer: f64) {
        let frame = (self.scroll_x + pointer) / self.px;
        self.px = clamp_zoom(px);
        self.scroll_x = frame * self.px - pointer;
        self.clamp_scroll();
        self.follower.sync(self.scroll_x);
        self.update(window);
    }

    /// The buttons and keys: zoom around the middle of the view.
    pub fn zoom_by(&mut self, window: &EditorWindow, factor: f64) {
        self.zoom_at(window, self.px * factor, self.view_w / 2.0);
    }

    pub fn zoom_in(&mut self, window: &EditorWindow) {
        self.zoom_by(window, ZOOM_STEP);
    }

    pub fn zoom_out(&mut self, window: &EditorWindow) {
        self.zoom_by(window, 1.0 / ZOOM_STEP);
    }

    /// Zooms to the whole timeline.
    pub fn fit(&mut self, window: &EditorWindow) {
        if let Some((px, scroll)) = self.lanes.fit(self.view_w) {
            self.px = px;
            self.scroll_x = scroll;
            self.clamp_scroll();
            self.follower.sync(self.scroll_x);
            self.update(window);
        }
    }

    pub fn set_ruler_bars(&mut self, window: &EditorWindow, bars: bool) {
        self.bars = bars;
        self.update(window);
    }

    pub fn follow(&self) -> bool {
        self.follow
    }

    pub fn set_follow(&mut self, window: &EditorWindow, on: bool) {
        self.follow = on;
        window.global::<TimelineData>().set_follow(on);
        self.follower.sync(self.scroll_x);
    }

    /// The frame (from the origin) under a content x, for a seek or the readout.
    pub fn frame_at(&self, x: f64) -> u64 {
        (x / self.px).round().max(0.0) as u64
    }

    /// The frame under a content x of the ruler, pulled by the magnet onto the grid, clips, markers and, when the
    /// playhead is not the thing being moved, itself. Alt turns the magnet over.
    pub fn snapped_frame_at(&self, x: f64, alt: bool) -> u64 {
        let raw = (x / self.px).round().max(0.0);
        let targets = edit::targets(
            &self.lanes,
            &HashSet::new(),
            None,
            &self.mark_frames,
            self.sources,
        );
        self.magnet().point(raw, &targets, alt).0.max(0.0) as u64
    }

    /// The hover line of the ruler, snapped as a seek there would be.
    pub fn hover_snapped(&mut self, window: &EditorWindow, x: f64, alt: bool) -> u64 {
        let frame = self.snapped_frame_at(x, alt);
        self.hover = Some(frame as f64);
        self.place_playhead(window);
        frame
    }

    pub fn hover(&mut self, window: &EditorWindow, x: f64) -> u64 {
        let frame = self.frame_at(x);
        self.hover = Some(frame as f64);
        self.place_playhead(window);
        frame
    }

    /// The playhead as frames from the origin.
    pub fn playhead_frame(&self) -> f64 {
        self.playhead
    }

    // ---- The transport ----

    /// The playhead at `frame` from the origin. With the follow on the scroll goes after it, sliding when it
    /// was far; answers whether another frame is due to finish a slide.
    pub fn playhead(
        &mut self,
        window: &EditorWindow,
        frame: u64,
        playing: bool,
        now_ms: f64,
    ) -> bool {
        self.playhead = frame as f64;
        self.playing = playing;
        let mut sliding = false;
        if self.follow {
            let x = frame_x(self.playhead, self.px);
            let max = (self.content_w() - self.view_w).max(0.0);
            let scroll = self.follower.step(x, now_ms, self.view_w, max);
            sliding = self.follower.sliding();
            if (scroll - self.scroll_x).abs() >= 0.5 {
                self.scroll_x = scroll;
                self.update(window);
                return sliding;
            }
        }
        self.place_playhead(window);
        sliding
    }

    /// Feeds the meters of the headers with the latest peaks (linear, by track id); answers whether any
    /// still moves.
    pub fn levels(
        &mut self,
        window: &EditorWindow,
        peaks: &HashMap<String, f32>,
        dt_ms: f32,
    ) -> bool {
        let mut moving = false;
        for (at, lane) in self.lanes.lanes.iter().enumerate() {
            if !lane.kind.is_audio() {
                continue;
            }
            let peak = peaks.get(&lane.id).copied().unwrap_or(0.0);
            let lit = self.bars_meter[at].step(meter::db_from_linear(peak), dt_ms);
            moving |= !self.bars_meter[at].settled();
            if let Some(mut row) = self.headers.row_data(at)
                && row.lit != lit
            {
                row.lit = lit;
                self.headers.set_row_data(at, row);
            }
        }
        let _ = window;
        moving
    }

    // ---- The bar ----

    /// The tabs, the ruler choice and the tempo of the toolbar.
    pub fn bar(
        &self,
        window: &EditorWindow,
        project: &Project,
        active: &str,
        playing: bool,
        say: &dyn Fn(&str) -> String,
    ) {
        let data = window.global::<TimelineData>();
        let tabs: Vec<TabItem> = project
            .timelines
            .iter()
            .map(|t| TabItem {
                text: if t.name.is_empty() {
                    say("timeline.default")
                } else {
                    t.name.clone()
                }
                .into(),
                playing: playing && t.id == active,
                disabled: playing && t.id != active,
                tooltip: if playing && t.id != active {
                    say("timeline.lockedPlaying").into()
                } else {
                    SharedString::new()
                },
            })
            .collect();
        data.set_current(
            project
                .timelines
                .iter()
                .position(|t| t.id == active)
                .map_or(-1, |i| i as i32),
        );
        data.set_tabs(ModelRc::new(VecModel::from(tabs)));
        let entry = |key: &str| MenuEntry {
            kind: MenuKind::Item,
            label: say(key).into(),
            shortcut: SharedString::new(),
            checked: false,
            disabled: false,
            flag: Default::default(),
            sub: ModelRc::default(),
        };
        data.set_ruler_options(ModelRc::new(VecModel::from(vec![
            entry("tempo.ruler.time"),
            entry("tempo.ruler.bars"),
        ])));
        data.set_ruler_mode(i32::from(self.bars));
        let plain = |text: String| MenuEntry {
            kind: MenuKind::Item,
            label: text.into(),
            shortcut: SharedString::new(),
            checked: false,
            disabled: false,
            flag: Default::default(),
            sub: ModelRc::default(),
        };
        data.set_beats_options(ModelRc::new(VecModel::from(
            (1..=xhape_project::MAX_BEATS_PER_BAR)
                .map(|n| plain(n.to_string()))
                .collect::<Vec<_>>(),
        )));
        data.set_unit_options(ModelRc::new(VecModel::from(
            BEAT_UNITS
                .iter()
                .map(|n| plain(n.to_string()))
                .collect::<Vec<_>>(),
        )));
        data.set_repeat_options(ModelRc::new(VecModel::from(vec![
            entry("show.untilGo"),
            entry("show.fixedTurns"),
        ])));
        data.set_snap_on(self.snap_on);
        data.set_ripple_mode(match self.ripple {
            Ripple::Off => 0,
            Ripple::Track => 1,
            Ripple::All => 2,
        });
        if let Some(timeline) = project.timeline(active) {
            data.set_bpm(timeline.tempo.bpm.to_string().into());
            data.set_beats_mode(i32::from(timeline.tempo.beats_per_bar) - 1);
            data.set_unit_mode(
                BEAT_UNITS
                    .iter()
                    .position(|u| *u == timeline.tempo.beat_unit)
                    .map_or(-1, |i| i as i32),
            );
            data.set_click(timeline.tempo.click);
            data.set_bpm_invalid(false);
        }
    }

    pub fn lanes(&self) -> &Lanes {
        &self.lanes
    }

    pub fn zoom(&self) -> f64 {
        self.px
    }

    pub fn scroll(&self) -> (f64, f64) {
        (self.scroll_x, self.scroll_y)
    }

    /// Pixels of the head of the lanes (ruler and rails), for the tests that look at pictures.
    pub const HEAD_H: f64 = RULER_H + MARKER_RAIL_H + CONTROL_RAIL_H;

    /// Sets the zoom directly (the tests and a restored view).
    pub fn set_zoom(&mut self, window: &EditorWindow, px: f64, scroll: f64) {
        self.px = clamp_zoom(px);
        self.scroll_x = scroll;
        self.follower.sync(self.scroll_x);
        self.update(window);
    }
}

/// The audio of a project the window can draw: every asset's length and peaks, or offline.
pub fn media_of(app: &xhape_app::App, project: &Project) -> Media {
    Media::load(app, project, strip_of)
}

/// The strip of thumbnails as pixels.
pub fn strip_of(
    meta: &xhape_app::video::VideoThumbs,
    jpeg: &[u8],
) -> Option<xhape_app::timeline_view::tiles::Strip> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .to_rgba8();
    (meta.count > 0 && picture.width() >= meta.width * meta.count).then(|| {
        xhape_app::timeline_view::tiles::Strip {
            tile_w: picture.width() / meta.count,
            tile_h: picture.height(),
            count: meta.count,
            seconds: meta.seconds,
            rgba: picture.into_raw(),
        }
    })
}

/// The picture of one layer of a slot, when its tile is ready.
fn layer<'a>(
    layer: &'a Option<xhape_app::timeline_view::lanes::Layer>,
    cache: &mut TileCache,
    media: &Media,
) -> Option<(&'a xhape_app::timeline_view::lanes::Layer, Image)> {
    let l = layer.as_ref()?;
    cache.get(&l.req, media).map(|image| (l, image))
}
