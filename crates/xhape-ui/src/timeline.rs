//! The timeline of the cue editor: puts `xhape_app::timeline_view` (what is in view, worked out there) into
//! the models of `ui/timeline.slint`. Nothing here decides what a scroll or a zoom means beyond forwarding it;
//! the maths is the backend's. What it does own is the toolkit's side: the models that are written only where
//! they changed, and the cache of the pictures over the clips.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use xhape_app::timeline_view::blocks::{self, Fade, Handle};
use xhape_app::timeline_view::context::{self, Spot as Where};
use xhape_app::timeline_view::edit::{
    self, BEAT_UNITS, Drag, Grid, GridStep, Magnet, Part, Request, Sources, mark_frames, pickable,
};
use xhape_app::timeline_view::follow::Follower;
use xhape_app::timeline_view::inspector::{self, Live, Outcome, Panel, Say, Shape};
use xhape_app::timeline_view::lanes::{
    CLIP_INSET, CONTROL_RAIL_H, Kind, Lanes, MARKER_RAIL_H, Media, RULER_H, Slot, View, VoiceMedia,
    Words, dim,
};
use xhape_app::timeline_view::marks::{self, Mark, MarkKind, MarkSlot};
use xhape_app::timeline_view::meter::{self, Bar};
use xhape_app::timeline_view::rails::{self, ControlForm, Field, Placed, Spot, TempoForm};
use xhape_app::timeline_view::scale::{
    self, DEFAULT_PX_PER_FRAME, PixelRange, TickPositions, clamp_zoom, frame_x,
};
use xhape_app::timeline_view::tiles::{TileReq, draw_thumbs, draw_wave};
use xhape_project::{BeatSegment, Project, TempoChange, TempoMap, Timeline, TimelineControl};

use crate::editor;
use xhape_project::Ripple;

use crate::{
    ClipSlot, EditorWindow, FadeDraw, Ghost, HeaderRow, InspectorRow, LaneRow, MarkRow, TickMark,
    TimelineData,
};
use crate::{MenuEntry, MenuKind, TabItem};

/// Each wheel step of Ctrl+wheel and each press of a zoom button changes the zoom by this much.
const ZOOM_STEP: f64 = 1.25;
/// Room under the last lane in the scroll, for the hint of the headers.
const FILLER_H: f64 = 44.0;
/// Bytes of pictures kept for the clips; the least recently used go first.
const CACHE_BYTES: usize = 96 << 20;
const PHOSPHOR: Color = Color::from_rgb_u8(0xb4, 0xe9, 0x66);
const PHOSPHOR_DIM: Color = Color::from_rgb_u8(0x6b, 0x8d, 0x38);
const AMBER: Color = Color::from_rgb_u8(0xf9, 0xb7, 0x3f);
const AMBER_DIM: Color = Color::from_rgb_u8(0x9e, 0x71, 0x1e);

/// The pictures drawn for the clips, by what they show, bounded in size.
#[derive(Default)]
struct TileCache {
    tiles: HashMap<TileReq, (Image, usize, u64)>,
    bytes: usize,
    clock: u64,
}

impl TileCache {
    /// The picture of `req`, drawn the first time. `None` when the media it needs is not there.
    fn get(&mut self, req: &TileReq, media: &Media) -> Option<Image> {
        self.clock += 1;
        if let Some(found) = self.tiles.get_mut(req) {
            found.2 = self.clock;
            return Some(found.0.clone());
        }
        let tile = match req {
            TileReq::Wave { asset, .. } => draw_wave(media.audio.get(asset)?.peaks.as_ref()?, req),
            TileReq::Thumbs { asset, .. } => {
                draw_thumbs(media.video.get(asset)?.strip.as_ref()?, req)
            }
        };
        let buffer =
            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&tile.rgba, tile.width, tile.height);
        let size = tile.rgba.len();
        let image = Image::from_rgba8(buffer);
        self.tiles
            .insert(req.clone(), (image.clone(), size, self.clock));
        self.bytes += size;
        while self.bytes > CACHE_BYTES {
            let Some(oldest) = self
                .tiles
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(req, _)| req.clone())
            else {
                break;
            };
            if let Some((_, size, _)) = self.tiles.remove(&oldest) {
                self.bytes -= size;
            }
        }
        Some(image)
    }
}

fn kind_number(kind: Kind) -> i32 {
    match kind {
        Kind::Audio => 0,
        Kind::Video => 1,
        Kind::Notes => 2,
        Kind::Midi => 3,
        Kind::Osc => 4,
        Kind::Dmx => 5,
        Kind::Voice => 6,
    }
}

fn color([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// A polyline as the commands of a Slint `Path`; empty without points.
fn path(line: &[(f64, f64)]) -> SharedString {
    let mut commands = String::new();
    for (n, (x, y)) in line.iter().enumerate() {
        let _ = write!(
            commands,
            "{} {x:.1} {y:.1} ",
            if n == 0 { 'M' } else { 'L' }
        );
    }
    commands.into()
}

/// Width of the columns the part a fade takes away is shaded with, and the most columns one fade gets.
const SHADE_PX: f64 = 2.0;
const SHADE_COLUMNS: f64 = 1200.0;
/// Room around a fade's line for its stroke and the diamonds on its ends.
const FADE_MARGIN: f64 = 6.0;

/// What is drawn for one fade, in the pixels of a box of its own: it starts `x` pixels from the clip's left edge and is
/// `width` wide. The GPU renderer draws a path as big as a long clip out of place, so each fade gets only its own width.
#[derive(Default)]
struct FadeDrawing {
    x: f64,
    width: f64,
    line: SharedString,
    area: SharedString,
    area_width: f64,
    dots: SharedString,
}

fn fade_draw(line: &[(f64, f64)]) -> FadeDraw {
    let drawing = fade_drawing(line);
    FadeDraw {
        x: len(drawing.x),
        w: len(drawing.width),
        line: drawing.line,
        area: drawing.area,
        area_w: len(drawing.area_width),
        dots: drawing.dots,
    }
}

fn fade_drawing(line: &[(f64, f64)]) -> FadeDrawing {
    let Some(first) = line.first() else {
        return FadeDrawing::default();
    };
    let x = first.0 - FADE_MARGIN;
    let local: Vec<(f64, f64)> = line.iter().map(|&(px, py)| (px - x, py)).collect();
    let (first, last) = (local[0], local[local.len() - 1]);
    // The part a fade takes away is above its line: stroked columns, because the GPU renderer does not fill a large
    // concave shape right and draws strokes well.
    let step = SHADE_PX.max((last.0 - first.0) / SHADE_COLUMNS);
    let mut area = String::new();
    let mut segment = 0;
    let mut column = first.0 + step / 2.0;
    while column < last.0 + 1.0 {
        while segment + 2 < local.len() && local[segment + 1].0 < column {
            segment += 1;
        }
        let ((x0, y0), (x1, y1)) = (local[segment], local[segment + 1]);
        let y = if x1 > x0 {
            y0 + (y1 - y0) * ((column - x0) / (x1 - x0)).clamp(0.0, 1.0)
        } else {
            y0
        };
        if y > 0.5 {
            let _ = write!(area, "M {column:.1} 0 L {column:.1} {y:.1} ");
        }
        column += step;
    }
    let mut dots = String::new();
    for (px, py) in [first, last] {
        let _ = write!(
            dots,
            "M {px:.1} {:.1} l 3.5 3.5 l -3.5 3.5 l -3.5 -3.5 z ",
            py - 3.5
        );
    }
    FadeDrawing {
        x,
        width: last.0 + FADE_MARGIN,
        line: path(&local),
        area: area.into(),
        area_width: step,
        dots: dots.into(),
    }
}

/// The squares that mark envelope points, centred on `points`.
fn squares(points: &[(f64, f64)]) -> SharedString {
    let half = blocks::POINT_PX / 2.0;
    let mut commands = String::new();
    for (x, y) in points {
        let _ = write!(
            commands,
            "M {:.1} {:.1} h {2} v {2} h -{2} z ",
            x - half,
            y - half,
            blocks::POINT_PX
        );
    }
    commands.into()
}

fn len(px: f64) -> f32 {
    px as f32
}

/// Pixels each timeline tab is wide (`TimelineData.tab-w`), so that where a dragged one lands is worked out here.
const TAB_W: f64 = 104.0;
/// Pixels from the left of a header to its name, and from its right edge to the end of the name's room.
const NAME_FROM: f64 = 36.0;
const NAME_TO: f64 = 40.0;
/// The width of the headers (`Theme.header-w`).
const HEADER_W: f64 = 248.0;

/// What a name that is being typed belongs to, when it is not a mark of a rail.
#[derive(Debug, Clone, PartialEq)]
enum Naming {
    Track(String),
    Clip(String),
    Timeline(String),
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
    /// The envelope point that was pressed last, as the clip and its index, while that clip stays selected.
    selected_point: Option<(String, usize)>,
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
}

/// A row of the panel as the window draws it.
fn inspector_row(row: &inspector::Row) -> InspectorRow {
    let entry = |label: &String| MenuEntry {
        kind: MenuKind::Item,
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
                row.choices.iter().map(entry).collect::<Vec<_>>(),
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
    },
    Trim {
        id: String,
        video: bool,
        end: bool,
        edge: f64,
        to: f64,
        other: f64,
        targets: Vec<edit::Target>,
    },
    /// A fade handle: `to` is the frame it is dragged to, `at` the frame it was pressed on.
    Fade {
        id: String,
        video: bool,
        out: bool,
        at: f64,
        to: f64,
        targets: Vec<edit::Target>,
        was: Fades,
    },
    /// A point of an envelope: `moved` is where it lands, as (thousandths of a frame in the file, dB).
    Point {
        id: String,
        index: usize,
        press: (f64, f64),
        moved: Option<(i64, f32)>,
        targets: Vec<edit::Target>,
        was: Vec<xhape_project::EnvPoint>,
    },
    Box {
        x0: f64,
        y0: f64,
        base: Vec<String>,
    },
}

/// The fades of a clip before a drag, to put back when it is cancelled.
#[derive(Debug, Clone, Copy)]
pub struct Fades(u64, u64);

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
        let (num, den) = timeline.timecode.frame_rate.fraction();
        self.fps = num as f64 / den as f64;
        self.segments = TempoMap::of(timeline).beat_segments(self.fps);
        (self.marks, self.controls) = marks::of(timeline);
        self.mark_frames = mark_frames(&self.marks);
        self.timeline_id.clone_from(&timeline.id);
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
                muted: lane.muted,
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
            fade_in: fade_draw(&slot.fade_in),
            fade_out: fade_draw(&slot.fade_out),
            envelope_path: path(&slot.envelope),
            points_path: squares(&slot.points),
            grips: slot.handles.is_some(),
            handle_in: len(slot.handles.map_or(0.0, |h| h[0])),
            handle_out: len(slot.handles.map_or(0.0, |h| h[1])),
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
    /// else the lanes scroll. Scrolling by hand turns the follow off.
    pub fn wheel(
        &mut self,
        window: &EditorWindow,
        (dx, dy): (f64, f64),
        ctrl: bool,
        shift: bool,
        pointer: f64,
    ) {
        if ctrl {
            let factor = if dy > 0.0 { ZOOM_STEP } else { 1.0 / ZOOM_STEP };
            self.zoom_at(window, self.px * factor, pointer);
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

    // ---- Editing ----

    fn magnet(&self) -> Magnet {
        Magnet {
            on: self.snap_on,
            sources: self.sources,
            grid: Grid::of(
                self.step,
                self.bars,
                &self.segments,
                self.px,
                self.fps,
                self.lanes.nominal_fps,
            ),
            px: self.px,
        }
    }

    /// The ids selected, the last being the one the panel shows.
    pub fn selection(&self) -> &[String] {
        &self.selected
    }

    pub fn set_selection(&mut self, window: &EditorWindow, ids: Vec<String>) {
        if !ids.is_empty() {
            self.pick_mark(window, None);
            self.pick_track(None);
        }
        if ids == self.selected {
            return;
        }
        self.selected_point = None;
        self.picked = ids.iter().cloned().collect();
        self.selected = ids;
        self.update(window);
    }

    /// The track whose header was clicked, when no item is selected.
    pub fn selected_track(&self) -> Option<&str> {
        self.selected_track.as_deref()
    }

    /// Marks the header of `id` as the one selected (or none).
    fn pick_track(&mut self, id: Option<String>) {
        if self.selected_track == id {
            return;
        }
        self.selected_track = id;
        for (at, lane) in self.lanes.lanes.iter().enumerate() {
            let on = self.selected_track.as_deref() == Some(lane.id.as_str());
            if let Some(mut row) = self.headers.row_data(at)
                && row.selected != on
            {
                row.selected = on;
                self.headers.set_row_data(at, row);
            }
        }
    }

    /// A click on a header selects its track and lets go of the items and marks.
    pub fn select_track(&mut self, window: &EditorWindow, id: &str) {
        self.pick_mark(window, None);
        self.selected.clear();
        self.picked.clear();
        self.pick_track(Some(id.to_owned()));
        self.update(window);
    }

    /// The lane of the item or of the header that is selected.
    fn selected_lane(&self) -> Option<usize> {
        if let Some(id) = self.selected.last() {
            return self.lanes.index.get(id).map(|&(lane, _)| lane);
        }
        let track = self.selected_track.as_deref()?;
        self.lanes.lanes.iter().position(|lane| lane.id == track)
    }

    /// Selects the item before or after the one selected on its track; with none selected, the nearest to the playhead
    /// on the track selected (the first track when none is).
    pub fn step_item(&mut self, window: &EditorWindow, forward: bool) {
        let next = match self.selected.last() {
            Some(id) => self.lanes.beside(id, forward),
            None => {
                let lane = self.selected_lane().unwrap_or(0);
                self.lanes.nearest(lane, self.playhead, forward)
            }
        };
        let Some(id) = next.map(str::to_owned) else {
            return;
        };
        let &(lane, index) = &self.lanes.index[&id];
        self.set_selection(window, vec![id]);
        let (x, w) = self.lanes.extent_px(lane, index, self.px);
        self.reveal(window, lane, Some((x, x + w)));
    }

    /// Selects the track above or under the one selected, or the first.
    pub fn step_track(&mut self, window: &EditorWindow, down: bool) {
        let last = self.lanes.lanes.len().saturating_sub(1);
        let lane = match self.selected_lane() {
            Some(lane) if down => (lane + 1).min(last),
            Some(lane) => lane.saturating_sub(1),
            None => 0,
        };
        if let Some(id) = self.track_at(lane) {
            self.select_track(window, &id);
            self.reveal(window, lane, None);
        }
    }

    /// Scrolls the least that shows the lane and, if it is given, the stretch of it between two pixels.
    fn reveal(&mut self, window: &EditorWindow, lane: usize, span: Option<(f64, f64)>) {
        let into = |scroll: f64, view: f64, from: f64, to: f64| scroll.max(to - view).min(from);
        let (y, h) = (self.lanes.lanes[lane].y, self.lanes.lanes[lane].h);
        let top = into(self.scroll_y, self.view_h, y, y + h);
        let left = span.map_or(self.scroll_x, |(from, to)| {
            into(self.scroll_x, self.view_w, from, to)
        });
        if (left, top) != (self.scroll_x, self.scroll_y) {
            self.scrolled_by_hand(window, left, top);
        }
    }

    /// The kind of lane of the one item that is selected.
    pub fn selected_kind(&self) -> Option<Kind> {
        let [id] = &self.selected[..] else {
            return None;
        };
        let &(l, _) = self.lanes.index.get(id)?;
        Some(self.lanes.lanes[l].kind)
    }

    /// The codec of each video of the show, by id.
    pub fn codecs(&self) -> HashMap<String, String> {
        self.media
            .video
            .iter()
            .map(|(id, video)| (id.clone(), video.codec.clone()))
            .collect()
    }

    /// The id of the track of the header `index`.
    pub fn track_at(&self, index: usize) -> Option<String> {
        self.lanes.lanes.get(index).map(|lane| lane.id.clone())
    }

    /// The id of the track whose header is at `y` pixels from the top of the rows.
    pub fn header_at(&self, y: f64) -> Option<String> {
        let lane = &self.lanes.lanes[self.lanes.lane_at(y)?];
        Some(lane.id.clone())
    }

    /// Writes the rows of the SELECTION panel: of the item or track selected, if it has any.
    pub fn show_inspector(
        &mut self,
        window: &EditorWindow,
        project: &Project,
        active: &str,
        mut live: Live,
        say: Say,
    ) {
        live.point = self
            .selected_point
            .as_ref()
            .filter(|(id, _)| self.selected.len() == 1 && self.selected[0] == *id)
            .map(|(_, index)| *index);
        let ids = if self.selected.is_empty() {
            &[][..]
        } else {
            &self.selected[..]
        };
        self.panel = project.timeline(active).and_then(|timeline| {
            Panel::of(
                project,
                timeline,
                ids,
                self.selected_track.as_deref(),
                &live,
                say,
            )
        });
        let rows: Vec<InspectorRow> = self
            .panel
            .iter()
            .flat_map(|panel| &panel.rows)
            .map(inspector_row)
            .collect();
        self.inspector.set_vec(rows);
        let _ = window;
    }

    /// What a field of the panel asked for.
    pub fn inspect(&self, key: &str, what: Used<'_>, say: Say) -> Outcome {
        match (&self.panel, what) {
            (Some(panel), Used::Text(text)) => panel.commit(key, text, say),
            (Some(panel), Used::Pick(index)) => panel.pick(key, index, say),
            (Some(panel), Used::Press(on)) => panel.press(key, on),
            (None, _) => Outcome::Nothing,
        }
    }

    /// Update the meter without rebuilding the project or disturbing the stop button.
    pub fn recording_level(&self, rows: [inspector::Row; 2]) {
        if let Some(panel) = &self.panel {
            for row in rows {
                if let Some(index) = panel.rows.iter().position(|r| r.key == row.key) {
                    self.inspector.set_row_data(index, inspector_row(&row));
                }
            }
        }
    }

    /// The text of the field `key` was refused: it shows `message` under it.
    pub fn refuse(&self, key: &str, message: &str) {
        if let Some(at) = self
            .panel
            .as_ref()
            .and_then(|p| p.rows.iter().position(|r| r.key == key))
            && let Some(mut row) = self.inspector.row_data(at)
        {
            row.invalid = true;
            row.note = message.into();
            self.inspector.set_row_data(at, row);
        }
    }

    pub fn select_all(&mut self, window: &EditorWindow) {
        let all = self.lanes.all_ids();
        self.set_selection(window, all);
    }

    pub fn deselect(&mut self, window: &EditorWindow) {
        self.set_selection(window, Vec::new());
    }

    /// The label and the start and end (as frames from the origin) of the item `id`, for the panel.
    pub fn describe(&self, id: &str) -> Option<(String, f64, f64)> {
        let &(l, i) = self.lanes.index.get(id)?;
        let item = &self.lanes.lanes[l].items[i];
        Some((item.label.clone(), item.start, item.start + item.len))
    }

    /// Writes what the SELECTION panel says: the item selected with where it lies, or how many are.
    pub fn show_selection(
        &self,
        window: &EditorWindow,
        rate: xhape_core::FrameRate,
        start: u64,
        many: &dyn Fn(usize) -> String,
        hint: &str,
    ) {
        let span = |label: String, a: f64, b: f64| {
            let at = |frame: f64| editor::readout(start + frame as u64, rate);
            let detail = if b > a {
                format!("{} - {}", at(a), at(b))
            } else {
                at(a)
            };
            (label, detail)
        };
        let (title, detail) = match self.selected.as_slice() {
            // A mark of a rail that is picked stands in for the items, which it let go of.
            [] => self
                .picked_mark
                .as_deref()
                .and_then(|id| self.marks.iter().chain(&self.controls).find(|m| m.id == id))
                .map_or_else(Default::default, |m| span(m.name.clone(), m.start, m.end)),
            [id] => self
                .describe(id)
                .map_or_else(Default::default, |(label, a, b)| span(label, a, b)),
            more => (many(more.len()), hint.to_owned()),
        };
        let data = window.global::<TimelineData>();
        data.set_selection_title(title.into());
        data.set_selection_detail(detail.into());
    }

    pub fn snap_on(&self) -> bool {
        self.snap_on
    }

    pub fn toggle_snap(&mut self, window: &EditorWindow) {
        self.snap_on = !self.snap_on;
        window.global::<TimelineData>().set_snap_on(self.snap_on);
    }

    pub fn sources(&self) -> Sources {
        self.sources
    }

    /// Turns a source of the magnet on or off: 0 grid, 1 items, 2 playhead, 3 markers.
    pub fn toggle_source(&mut self, which: u8) {
        let s = &mut self.sources;
        match which {
            0 => s.grid = !s.grid,
            1 => s.items = !s.items,
            2 => s.playhead = !s.playhead,
            _ => s.markers = !s.markers,
        }
    }

    /// The step of the snap grid, as its index in `GridStep::ALL`.
    pub fn grid_step(&self) -> u8 {
        GridStep::ALL
            .iter()
            .position(|s| *s == self.step)
            .map_or(0, |i| i as u8)
    }

    pub fn set_grid_step(&mut self, index: u8) {
        if let Some(&step) = GridStep::ALL.get(usize::from(index)) {
            self.step = step;
        }
    }

    pub fn ripple(&self) -> Ripple {
        self.ripple
    }

    pub fn set_ripple(&mut self, window: &EditorWindow, ripple: Ripple) {
        self.ripple = ripple;
        window
            .global::<TimelineData>()
            .set_ripple_mode(match ripple {
                Ripple::Off => 0,
                Ripple::Track => 1,
                Ripple::All => 2,
            });
    }

    pub fn cycle_ripple(&mut self, window: &EditorWindow) {
        let next = match self.ripple {
            Ripple::Off => Ripple::Track,
            Ripple::Track => Ripple::All,
            Ripple::All => Ripple::Off,
        };
        self.set_ripple(window, next);
    }

    /// The track at `index` of the lanes.
    pub fn track_id(&self, index: usize) -> Option<&str> {
        self.lanes.lanes.get(index).map(|lane| lane.id.as_str())
    }

    /// Moves the fader of a header while it is dragged, before the edit is made.
    pub fn preview_gain(&self, index: usize, position: f32, db: f32) {
        if let Some(mut row) = self.headers.row_data(index) {
            row.fader = position;
            row.gain = meter::format_db(db).into();
            self.headers.set_row_data(index, row);
        }
    }

    pub fn track_muted(&self, index: usize) -> bool {
        self.lanes.lanes.get(index).is_some_and(|lane| lane.muted)
    }

    /// Delete: the selected items go, with ripple if it is on.
    pub fn delete_request(&self) -> Option<Request> {
        let ids: Vec<String> = self
            .selected
            .iter()
            .filter(|id| {
                self.lanes
                    .index
                    .get(*id)
                    .is_some_and(|&(l, _)| pickable(self.lanes.lanes[l].kind))
            })
            .cloned()
            .collect();
        (!ids.is_empty()).then_some(Request::Remove {
            ids,
            ripple: self.ripple,
        })
    }

    /// An arrow key with items selected: they move by `by` frames, but not before the start of the timeline.
    /// `None` when nothing is selected or there is no room to go.
    pub fn nudge_request(&self, by: i64) -> Option<Request> {
        let ids: Vec<String> = self
            .selected
            .iter()
            .filter(|id| {
                self.lanes
                    .index
                    .get(*id)
                    .is_some_and(|&(l, _)| pickable(self.lanes.lanes[l].kind))
            })
            .cloned()
            .collect();
        if ids.is_empty() {
            return None;
        }
        let delta = by.max(-(self.lanes.group_start(&ids) as i64));
        (delta != 0).then_some(Request::Move {
            ids,
            delta,
            ripple: self.ripple,
        })
    }

    /// Whether an arrow key has items to move.
    pub fn can_nudge(&self) -> bool {
        self.selected.iter().any(|id| {
            self.lanes
                .index
                .get(id)
                .is_some_and(|&(l, _)| pickable(self.lanes.lanes[l].kind))
        })
    }

    /// Split: the selected clip is cut at the playhead. `Err` is the key of what to tell the user.
    pub fn split_request(&self) -> Result<Request, &'static str> {
        let Some(&(l, i)) = self.selected.last().and_then(|id| self.lanes.index.get(id)) else {
            return Err("status.splitNeedsClip");
        };
        let lane = &self.lanes.lanes[l];
        if !lane.kind.is_clip() {
            return Err("status.splitNeedsClip");
        }
        Ok(Request::Split {
            id: lane.items[i].id.clone(),
            video: lane.kind == Kind::Video,
            frame: self.playhead.max(0.0) as u64,
        })
    }

    /// The press of the primary button in the clip area at (`x`, `y`) of it.
    pub fn press(&mut self, window: &EditorWindow, x: f64, y: f64, mods: Mods) {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        self.gesture = Gesture::None;
        if let Some((l, i, handle, _)) = self.grip_at(cx, cy) {
            self.press_grip(window, (l, i), handle, (cx, cy));
            return;
        }
        let hit = self.lanes.hit(self.px, cx, cy).and_then(|hit| hit.item);
        let Some((id, part)) = hit else {
            let base = if (mods.shift || mods.ctrl) && self.selected_kind() != Some(Kind::Voice) {
                self.selected.clone()
            } else {
                self.set_selection(window, Vec::new());
                Vec::new()
            };
            self.gesture = Gesture::Box {
                x0: cx,
                y0: cy,
                base,
            };
            return;
        };
        let Some(&(l, i)) = self.lanes.index.get(&id) else {
            return;
        };
        let lane = &self.lanes.lanes[l];
        let (kind, item) = (lane.kind, &lane.items[i]);
        let (start, len) = (item.start, item.len);
        if part != Part::Body {
            self.set_selection(window, vec![id.clone()]);
            let exclude: HashSet<&str> = [id.as_str()].into();
            let targets = edit::targets(
                &self.lanes,
                &exclude,
                Some(self.playhead),
                &self.mark_frames,
                self.sources,
            );
            let end = part == Part::End;
            let edge = if end { start + len } else { start };
            self.gesture = Gesture::Trim {
                id,
                video: kind == Kind::Video,
                end,
                edge,
                to: edge,
                other: if end { start } else { start + len },
                targets,
            };
            return;
        }
        let pick = pickable(kind);
        if pick && mods.shift {
            let range = self
                .selected
                .last()
                .and_then(|anchor| self.lanes.range(anchor, &id));
            self.set_selection(window, range.unwrap_or_else(|| vec![id]));
            return;
        }
        let mut click = Click::None;
        if pick && mods.ctrl && self.selected_kind() != Some(Kind::Voice) {
            if self.picked.contains(&id) {
                click = Click::Toggle;
            } else {
                let more = edit::toggled(&self.selected, &id);
                self.set_selection(window, more);
            }
        } else if pick && self.selected.len() >= 2 && self.picked.contains(&id) {
            click = Click::Collapse;
        } else {
            self.set_selection(window, vec![id.clone()]);
        }
        let group = self.selected.len() >= 2 && self.picked.contains(&id);
        let ids = if group {
            self.selected.clone()
        } else {
            vec![id.clone()]
        };
        let exclude: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let targets = edit::targets(
            &self.lanes,
            &exclude,
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        let floor = if group {
            self.lanes.group_start(&ids)
        } else {
            start
        };
        self.gesture = Gesture::Drag {
            press_x: cx,
            id,
            drag: Drag {
                ids,
                start,
                len,
                floor,
                targets,
            },
            click,
            by: 0,
        };
    }

    /// The pointer moved over the clip area, with a gesture or without.
    pub fn pointer(&mut self, window: &EditorWindow, x: f64, y: f64, alt: bool) {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let data = window.global::<TimelineData>();
        let magnet = self.magnet();
        let mut gesture = std::mem::take(&mut self.gesture);
        match &mut gesture {
            Gesture::None => {
                let over = self.lanes.hit(self.px, cx, cy).and_then(|h| h.item);
                let hot = over.as_ref().map(|(id, _)| id.clone());
                if hot != self.hot {
                    self.hot = hot;
                    self.update(window);
                }
                let cursor = match (self.grip_at(cx, cy), over) {
                    (Some((.., Handle::Fade(_), _)), _) => 2,
                    (Some((.., Handle::Point(_), _)), _) => 3,
                    (None, Some((_, Part::Body))) => 1,
                    (None, Some(_)) => 2,
                    (None, None) => 0,
                };
                data.set_lane_cursor(cursor);
            }
            Gesture::Fade {
                id,
                out,
                to,
                targets,
                was,
                ..
            } => {
                let raw = (cx / self.px).round().max(0.0);
                let (snapped, guide) = magnet.point(raw, targets, alt);
                *to = snapped.max(0.0);
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
                if let Some(&(l, i)) = self.lanes.index.get(id.as_str()) {
                    let item = &mut self.lanes.lanes[l].items[i];
                    let fade = if *out { Fade::Out } else { Fade::In };
                    let (fade_in, fade_out) = blocks::fades_after(
                        was.0,
                        was.1,
                        item.len as u64,
                        fade,
                        (*to - item.start) as i64,
                    );
                    (item.fade_in, item.fade_out) = (fade_in, fade_out);
                    self.update(window);
                }
            }
            Gesture::Point {
                id,
                index,
                press,
                moved,
                targets,
                was,
            } => {
                if let Some(&(l, i)) = self.lanes.index.get(id.as_str()) {
                    let lane = &self.lanes.lanes[l];
                    let item = &lane.items[i];
                    if let (Some(g), Some(point)) = (lane.geometry(item, self.px), was.get(*index))
                    {
                        let (mut tick, db) = blocks::dragged(
                            point.at,
                            point.gain_db,
                            cx - press.0,
                            cy - press.1,
                            &g,
                        );
                        let origin = item.start - g.offset;
                        let whole = (origin + tick / 1000.0).round();
                        let (snapped, guide) = magnet.point(whole, targets, alt);
                        if snapped != whole {
                            tick = (snapped - origin) * 1000.0;
                        }
                        data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
                        let preview = blocks::preview_move(was, *index, tick.max(0.0), db);
                        *moved = Some((preview[*index].at as i64, preview[*index].gain_db));
                        self.lanes.lanes[l].items[i].envelope = preview;
                        self.update(window);
                    }
                }
            }
            Gesture::Drag {
                press_x, drag, by, ..
            } => {
                let (delta, guide) = drag.delta(cx - *press_x, &magnet, alt);
                *by = delta;
                let ghosts = if delta == 0 {
                    Vec::new()
                } else {
                    self.ghosts(&drag.ids, delta)
                };
                data.set_ghosts(ModelRc::new(VecModel::from(ghosts)));
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
            }
            Gesture::Trim {
                other,
                to,
                targets,
                id,
                ..
            } => {
                let raw = (cx / self.px).round().max(0.0);
                let (snapped, guide) = magnet.point(raw, targets, alt);
                *to = snapped.max(0.0);
                let lane = self.lanes.index.get(id).map(|&(l, _)| &self.lanes.lanes[l]);
                let ghost = Ghost {
                    x: len(frame_x(to.min(*other), self.px)),
                    y: lane.map_or(0.0, |lane| len(lane.y + 6.0)),
                    w: len((*to - *other).abs() * self.px),
                    h: lane.map_or(0.0, |lane| len(lane.h - 12.0)),
                };
                data.set_ghosts(ModelRc::new(VecModel::from(vec![ghost])));
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
            }
            Gesture::Box { x0, y0, base } => {
                let (left, right) = (x0.min(cx), x0.max(cx));
                let (top, bottom) = (y0.min(cy), y0.max(cy));
                data.set_box_x(len(left - self.scroll_x));
                data.set_box_y(len(top - self.scroll_y));
                data.set_box_w(len(right - left));
                data.set_box_h(len(bottom - top));
                data.set_box_on(true);
                let hit = self.lanes.in_box(
                    (left / self.px).floor(),
                    (right / self.px).ceil(),
                    top,
                    bottom,
                );
                let all = edit::with_box(base, hit);
                if all != self.selected {
                    self.picked = all.iter().cloned().collect();
                    self.selected = all;
                    self.update(window);
                }
            }
        }
        self.gesture = gesture;
    }

    /// The boxes the items `ids` would fill moved by `delta` frames.
    fn ghosts(&self, ids: &[String], delta: i64) -> Vec<Ghost> {
        ids.iter()
            .filter_map(|id| self.lanes.index.get(id))
            .map(|&(l, i)| {
                let lane = &self.lanes.lanes[l];
                let (x, w) = self.lanes.extent_px(l, i, self.px);
                // The box the item fills in its lane: a clip nearly all of it, a tag its strip.
                let (top, h) = if lane.kind.is_clip() {
                    (6.0, lane.h - 12.0)
                } else if lane.kind == Kind::Voice {
                    (10.0, lane.h - 20.0)
                } else {
                    (8.0, 20.0)
                };
                Ghost {
                    x: len(x + delta as f64 * self.px),
                    y: len(lane.y + top),
                    w: len(w),
                    h: len(h),
                }
            })
            .collect()
    }

    /// The button went up: what the gesture asks of the project, if anything.
    pub fn release(&mut self, window: &EditorWindow) -> Option<Request> {
        let data = window.global::<TimelineData>();
        data.set_ghosts(ModelRc::new(VecModel::<Ghost>::default()));
        data.set_guide_x(-1.0);
        data.set_box_on(false);
        match std::mem::take(&mut self.gesture) {
            Gesture::Drag {
                id,
                drag,
                click,
                by,
                ..
            } => {
                if by != 0 {
                    return Some(self.lanes.move_request(drag.ids, by, self.ripple));
                }
                match click {
                    Click::Collapse => self.set_selection(window, vec![id]),
                    Click::Toggle => {
                        let rest = edit::toggled(&self.selected, &id);
                        self.set_selection(window, rest);
                    }
                    Click::None => {}
                }
                None
            }
            Gesture::Trim {
                id,
                video,
                end,
                edge,
                to,
                ..
            } => (to != edge).then_some(Request::Trim {
                id,
                video,
                end,
                frame: to.max(0.0) as u64,
            }),
            Gesture::Fade {
                id,
                video,
                out,
                at,
                to,
                ..
            } => (to != at).then_some(Request::Fade {
                id,
                video,
                out,
                frame: to.max(0.0) as u64,
            }),
            Gesture::Point {
                id,
                index,
                moved,
                was,
                ..
            } => moved
                .filter(|&(at, gain_db)| {
                    was.get(index)
                        .is_some_and(|p| p.at as i64 != at || p.gain_db != gain_db)
                })
                .map(|(at, gain_db)| Request::EnvelopeMove {
                    id,
                    index,
                    at,
                    gain_db,
                }),
            Gesture::Box { .. } | Gesture::None => None,
        }
    }

    /// Escape during a fade or a point drag: the clip is as it was. False when there was no such drag.
    pub fn lane_cancel(&mut self, window: &EditorWindow) -> bool {
        let restored = match std::mem::take(&mut self.gesture) {
            Gesture::Fade { id, was, .. } => {
                if let Some(&(l, i)) = self.lanes.index.get(&id) {
                    let item = &mut self.lanes.lanes[l].items[i];
                    (item.fade_in, item.fade_out) = (was.0, was.1);
                }
                true
            }
            Gesture::Point { id, was, .. } => {
                if let Some(&(l, i)) = self.lanes.index.get(&id) {
                    self.lanes.lanes[l].items[i].envelope = was;
                }
                true
            }
            other => {
                self.gesture = other;
                false
            }
        };
        if restored {
            let data = window.global::<TimelineData>();
            data.set_guide_x(-1.0);
            self.update(window);
        }
        restored
    }

    pub fn dragging(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }

    /// Resolve a file drop relative to the scrolled lane viewport.
    pub fn drop_spot(&self, x: f64, y: f64) -> (Option<String>, u64) {
        let cx = x + self.scroll_x;
        let track = self
            .lanes
            .hit(self.px, cx, y + self.scroll_y)
            .map(|hit| self.lanes.lanes[hit.lane].id.clone());
        (track, self.frame_at(cx))
    }

    /// A double click at (`x`, `y`) of the clip area on the empty part of a notes lane: the track and the frame.
    pub fn note_spot(&self, x: f64, y: f64) -> Option<(String, u64)> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let lane = &self.lanes.lanes[hit.lane];
        if hit.item.is_some() || lane.kind != Kind::Notes {
            return None;
        }
        let frame = self
            .magnet()
            .point((cx / self.px).round().max(0.0), &[], false)
            .0;
        Some((lane.id.clone(), frame as u64))
    }

    /// The grip under the content point (`cx`, `cy`) of a clip that is selected or under the pointer: its lane and item,
    /// the grip, and where the clip's box starts. The points of the envelope are only the selected clip's.
    fn grip_at(&self, cx: f64, cy: f64) -> Option<(usize, usize, Handle, (f64, f64))> {
        let l = self.lanes.lane_at(cy)?;
        let lane = &self.lanes.lanes[l];
        if !lane.kind.is_clip() {
            return None;
        }
        let frame = cx / self.px;
        let reach = 30.0 / self.px;
        for i in lane.span(frame - reach, frame + reach).rev() {
            let item = &lane.items[i];
            let picked = self.picked.contains(&item.id);
            if !picked && self.hot.as_deref() != Some(item.id.as_str()) {
                continue;
            }
            let origin = (frame_x(item.start, self.px), lane.y + CLIP_INSET / 2.0);
            let at = (cx - origin.0, cy - origin.1);
            if let Some(handle) = lane.grip(item, self.px, at, picked) {
                return Some((l, i, handle, origin));
            }
        }
        None
    }

    /// A press on a grip: a fade handle or an envelope point starts its drag.
    fn press_grip(
        &mut self,
        window: &EditorWindow,
        (l, i): (usize, usize),
        handle: Handle,
        press: (f64, f64),
    ) {
        let lane = &self.lanes.lanes[l];
        let (video, item) = (lane.kind == Kind::Video, lane.items[i].clone());
        let exclude: HashSet<&str> = [item.id.as_str()].into();
        let targets = edit::targets(
            &self.lanes,
            &exclude,
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        self.gesture = match handle {
            Handle::Fade(fade) => {
                let out = fade == Fade::Out;
                let at = if out {
                    item.start + item.len - item.fade_out as f64
                } else {
                    item.start + item.fade_in as f64
                };
                Gesture::Fade {
                    id: item.id.clone(),
                    video,
                    out,
                    at,
                    to: at,
                    targets,
                    was: Fades(item.fade_in, item.fade_out),
                }
            }
            Handle::Point(index) => Gesture::Point {
                id: item.id.clone(),
                index,
                press,
                moved: None,
                targets,
                was: item.envelope.clone(),
            },
        };
        if !self.picked.contains(&item.id) {
            self.set_selection(window, vec![item.id.clone()]);
        }
        // The panel offers the curve of the point that was pressed.
        self.selected_point = match handle {
            Handle::Point(index) => Some((item.id, index)),
            Handle::Fade(_) => None,
        };
    }

    /// A double click at (`x`, `y`) of the clip area on the envelope of the selected audio clip: on a point it removes it,
    /// elsewhere on the clip it adds one there (at the frame the magnet picks).
    pub fn envelope_request(&self, x: f64, y: f64) -> Option<Request> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        if let Some((l, i, handle, _)) = self.grip_at(cx, cy) {
            return match handle {
                Handle::Point(index) => Some(Request::EnvelopeRemove {
                    id: self.lanes.lanes[l].items[i].id.clone(),
                    index,
                }),
                Handle::Fade(fade) => {
                    let item = &self.lanes.lanes[l].items[i];
                    let out = fade == Fade::Out;
                    let (length, now) = if out {
                        (item.fade_out, item.fade_out_curve)
                    } else {
                        (item.fade_in, item.fade_in_curve)
                    };
                    (length > 0).then(|| Request::FadeCurve {
                        id: item.id.clone(),
                        out,
                        curve: blocks::next_fade_curve(now),
                    })
                }
            };
        }
        let (id, part) = self.lanes.hit(self.px, cx, cy)?.item?;
        let &(l, i) = self.lanes.index.get(&id)?;
        let lane = &self.lanes.lanes[l];
        let item = &lane.items[i];
        if lane.kind != Kind::Audio || part != Part::Body || !self.picked.contains(&id) {
            return None;
        }
        let g = lane.geometry(item, self.px)?;
        let exclude: HashSet<&str> = [id.as_str()].into();
        let targets = edit::targets(
            &self.lanes,
            &exclude,
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        let left = frame_x(item.start, self.px);
        let whole = (cx / self.px).round();
        let (snapped, _) = self.magnet().point(whole, &targets, false);
        let local = if snapped != whole {
            (snapped - item.start) * self.px
        } else {
            cx - left
        };
        let (at, gain_db) = blocks::new_point(local, cy - (lane.y + CLIP_INSET / 2.0), &g);
        Some(Request::EnvelopeAdd { id, at, gain_db })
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

// ---- The rails: markers, regions, tempo changes, loops and waits ----

/// What a refused text of a popover says, as the key of its words.
const BPM_INVALID: &str = "tempo.bpm.invalid";

impl TimelineView {
    fn rail_marks(&self, rail: u8) -> &[Mark] {
        if rail == 0 {
            &self.marks
        } else {
            &self.controls
        }
    }

    fn rail_marks_mut(&mut self, rail: u8) -> &mut Vec<Mark> {
        if rail == 0 {
            &mut self.marks
        } else {
            &mut self.controls
        }
    }

    /// Draws the marks again, where they are now.
    fn redraw_marks(&mut self) {
        self.marks_shown.clear();
        self.controls_shown.clear();
        self.update_marks();
    }

    /// The frame under a pixel of the clip area, as the pointer reads it.
    fn rail_frame(&self, x: f64) -> f64 {
        ((x + self.scroll_x) / self.px).round().max(0.0)
    }

    /// Picks the mark `id` (or lets go of the one picked); the items are let go of in the same breath.
    fn pick_mark(&mut self, window: &EditorWindow, id: Option<String>) {
        if self.picked_mark == id {
            return;
        }
        self.picked_mark = id;
        self.stop_rename(window);
        self.redraw_marks();
        self.show_popover(window);
    }

    /// Lets go of the picked mark.
    pub fn picked_mark(&self) -> Option<&str> {
        self.picked_mark.as_deref()
    }

    pub fn drop_mark(&mut self, window: &EditorWindow) {
        self.pick_mark(window, None);
    }

    /// The press of the primary button on a rail at `x` of the clip area. A mark is picked and can be dragged; the
    /// empty marker lane begins a region.
    pub fn rail_press(&mut self, window: &EditorWindow, rail: u8, x: f64, alt: bool) {
        let cx = x + self.scroll_x;
        let pointer = self.rail_frame(x);
        self.rail = RailGesture::None;
        match rails::hit(self.rail_marks(rail), self.px, cx) {
            Some((index, part)) => {
                let mark = self.rail_marks(rail)[index].clone();
                self.set_selection(window, Vec::new());
                self.pick_mark(window, Some(mark.id.clone()));
                let rest: Vec<Mark> = self
                    .marks
                    .iter()
                    .filter(|m| m.id != mark.id)
                    .cloned()
                    .collect();
                let targets = edit::targets(
                    &self.lanes,
                    &HashSet::new(),
                    Some(self.playhead),
                    &mark_frames(&rest),
                    self.sources,
                );
                self.rail = RailGesture::Move {
                    rail,
                    index,
                    press_x: cx,
                    drag: rails::Drag::new(&mark, part, pointer, targets),
                    moved: false,
                    placed: None,
                };
            }
            None => {
                self.pick_mark(window, None);
                if rail == 0 {
                    let targets = edit::targets(
                        &self.lanes,
                        &HashSet::new(),
                        Some(self.playhead),
                        &self.mark_frames,
                        self.sources,
                    );
                    self.rail = RailGesture::Draw {
                        press_x: cx,
                        draw: rails::Draw::new(pointer, &self.magnet(), alt, targets),
                        moved: false,
                        placed: None,
                    };
                }
            }
        }
    }

    /// The pointer moved with a press on a rail: the mark shows where it would land.
    pub fn rail_moved(&mut self, window: &EditorWindow, x: f64, alt: bool) {
        let (cx, pointer, magnet) = (x + self.scroll_x, self.rail_frame(x), self.magnet());
        let mut gesture = std::mem::take(&mut self.rail);
        let guide = match &mut gesture {
            RailGesture::None => return,
            RailGesture::Move {
                rail,
                index,
                press_x,
                drag,
                moved,
                placed,
            } => {
                if !*moved && (cx - *press_x).abs() < rails::DRAG_PX {
                    self.rail = gesture;
                    return;
                }
                *moved = true;
                let now = drag.place(pointer, &magnet, alt);
                if let Some(mark) = self.rail_marks_mut(*rail).get_mut(*index) {
                    (mark.start, mark.end) = (now.start, now.end);
                }
                *placed = Some(now);
                now.guide
            }
            RailGesture::Draw {
                press_x,
                draw,
                moved,
                placed,
            } => {
                if !*moved && (cx - *press_x).abs() < rails::DRAG_PX {
                    self.rail = gesture;
                    return;
                }
                let first = !*moved;
                *moved = true;
                let now = draw.place(pointer, &magnet, alt);
                if first {
                    self.marks.push(Mark {
                        id: DRAWING.into(),
                        kind: MarkKind::Region,
                        start: now.start,
                        end: now.end,
                        name: String::new(),
                        color: None,
                        hex: None,
                    });
                } else if let Some(mark) = self.marks.last_mut() {
                    (mark.start, mark.end) = (now.start, now.end);
                }
                *placed = Some(now);
                now.guide
            }
        };
        self.rail = gesture;
        self.redraw_marks();
        window
            .global::<TimelineData>()
            .set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
    }

    /// The button went up on a rail: the edit the drag asks for, if any. `label` names a region that was drawn.
    pub fn rail_released(&mut self, window: &EditorWindow, label: &str) -> Option<Request> {
        window.global::<TimelineData>().set_guide_x(-1.0);
        match std::mem::take(&mut self.rail) {
            RailGesture::Move {
                drag,
                moved: true,
                placed: Some(placed),
                ..
            } => drag.request(&placed, &self.timeline_id, &self.control_items),
            RailGesture::Draw {
                draw,
                moved: true,
                placed: Some(placed),
                ..
            } => {
                self.marks.retain(|m| m.id != DRAWING);
                self.redraw_marks();
                draw.request(&placed, label)
            }
            _ => None,
        }
    }

    /// Escape in the middle of a drag: the mark goes back. Whether there was a drag.
    pub fn rail_cancel(&mut self, window: &EditorWindow) -> bool {
        let gesture = std::mem::take(&mut self.rail);
        let moved = match gesture {
            RailGesture::Move {
                rail,
                index,
                drag,
                moved,
                ..
            } => {
                if let Some(mark) = self.rail_marks_mut(rail).get_mut(index) {
                    (mark.start, mark.end) = (drag.start, drag.end);
                }
                moved
            }
            RailGesture::Draw { moved, .. } => {
                self.marks.retain(|m| m.id != DRAWING);
                moved
            }
            RailGesture::None => false,
        };
        if moved {
            self.redraw_marks();
            window.global::<TimelineData>().set_guide_x(-1.0);
        }
        moved
    }

    /// A double click on a rail: the name of the mark under it is typed over.
    pub fn rail_double_click(&mut self, window: &EditorWindow, rail: u8, x: f64) {
        let hit = rails::hit(self.rail_marks(rail), self.px, x + self.scroll_x);
        if let Some((index, _)) = hit {
            let mark = &self.rail_marks(rail)[index];
            if mark.kind != MarkKind::Tempo {
                let id = mark.id.clone();
                self.start_rename(window, &id);
            }
        }
    }

    /// Shows the field that types over the name of the mark `id`.
    pub fn start_rename(&mut self, window: &EditorWindow, id: &str) {
        let found = [0u8, 1].into_iter().find_map(|rail| {
            self.rail_marks(rail)
                .iter()
                .find(|m| m.id == id)
                .map(|m| (rail, m.clone()))
        });
        let Some((rail, mark)) = found else { return };
        self.renaming = Some(id.to_owned());
        let data = window.global::<TimelineData>();
        data.set_rename_in(0);
        data.set_rename_rail(i32::from(rail));
        data.set_rename_x(len(frame_x(mark.start, self.px)));
        data.set_rename_w(len((frame_x(mark.end, self.px)
            - frame_x(mark.start, self.px))
        .max(0.0)));
        data.set_rename_text(mark.name.as_str().into());
        data.set_rename_on(true);
    }

    pub fn stop_rename(&mut self, window: &EditorWindow) {
        self.renaming = None;
        self.naming = None;
        window.global::<TimelineData>().set_rename_on(false);
    }

    /// The name typed over a mark: the edit it asks. The field is gone either way.
    pub fn rename_request(&mut self, window: &EditorWindow, text: &str) -> Option<Request> {
        if let Some(naming) = self.naming.clone() {
            self.stop_rename(window);
            let name = text.trim().to_owned();
            return match naming {
                Naming::Track(id) if !name.is_empty() => Some(Request::RenameTrack { id, name }),
                // A blank name takes the clip's own name away.
                Naming::Clip(id) => Some(Request::RenameClip { id, name }),
                Naming::Timeline(id) if !name.is_empty() => {
                    Some(Request::RenameTimeline { id, name })
                }
                _ => None,
            };
        }
        let id = self.renaming.clone()?;
        self.stop_rename(window);
        let kind = self
            .marks
            .iter()
            .chain(&self.controls)
            .find(|m| m.id == id)?
            .kind;
        rails::rename(kind, &id, text, &self.control_items, &self.timeline_id)
    }

    /// What a right click on a rail at `x` landed on.
    pub fn rail_spot(&self, rail: u8, x: f64) -> Spot {
        match rails::hit(self.rail_marks(rail), self.px, x + self.scroll_x) {
            Some((index, _)) => {
                let mark = &self.rail_marks(rail)[index];
                Spot::Mark {
                    kind: mark.kind,
                    id: mark.id.clone(),
                    hex: mark.hex.clone(),
                }
            }
            None if rail == 0 => Spot::Lane(self.rail_frame(x) as u64),
            None => Spot::Controls(self.rail_frame(x) as u64),
        }
    }

    /// The timeline the rails edit.
    pub fn timeline_id(&self) -> &str {
        &self.timeline_id
    }

    /// Delete with a mark picked: the edit that removes it.
    pub fn delete_mark_request(&self) -> Option<Request> {
        let id = self.picked_mark.as_ref()?;
        let kind = self
            .marks
            .iter()
            .chain(&self.controls)
            .find(|m| &m.id == id)?
            .kind;
        rails::Action::Delete {
            kind,
            id: id.clone(),
        }
        .request(&self.timeline_id, &|key| key.to_owned())
    }

    /// Writes the popover of the picked tempo change, wait or loop, or hides it.
    pub fn show_popover(&self, window: &EditorWindow) {
        let data = window.global::<TimelineData>();
        data.set_pop_kind(0);
        data.set_pop_invalid(false);
        let Some(id) = self.picked_mark.as_deref() else {
            return;
        };
        let at = |frame: u64| SharedString::from(editor::readout(frame, self.rate()));
        if let Some(form) = TempoForm::of(&self.tempo_changes, id) {
            data.set_pop_x(len(frame_x(form.at as f64, self.px)));
            data.set_pop_bpm(form.bpm.to_string().into());
            data.set_pop_beats(i32::from(form.beats) - 1);
            data.set_pop_unit(
                BEAT_UNITS
                    .iter()
                    .position(|&u| u == form.unit)
                    .map_or(-1, |i| i as i32),
            );
            data.set_pop_kind(1);
        } else if let Some(form) = ControlForm::of(&self.control_items, &self.timeline_id, id) {
            data.set_pop_x(len(frame_x(form.control.at as f64, self.px)));
            data.set_pop_name(form.control.name.as_str().into());
            data.set_pop_at(at(form.control.at));
            data.set_pop_end(at(form.end().unwrap_or(0)));
            data.set_pop_repeat(i32::from(form.turns().is_some()));
            data.set_pop_turns(form.turns().unwrap_or(2).to_string().into());
            data.set_pop_kind(if form.is_loop() { 3 } else { 2 });
        }
    }

    /// A field of the popover was typed: 0 BPM, 1 name, 2 position, 3 end, 4 turns. `Err` is the key of what to say.
    pub fn popover_typed(
        &self,
        window: &EditorWindow,
        field: i32,
        text: &str,
    ) -> Result<Option<Request>, &'static str> {
        let id = self.picked_mark.as_deref().ok_or("")?;
        if field == 0 {
            let form = TempoForm::of(&self.tempo_changes, id).ok_or("")?;
            return match form.with_bpm(text) {
                Some(request) => Ok((edit::parse_bpm(text) != Some(form.bpm)).then_some(request)),
                None => {
                    window.global::<TimelineData>().set_pop_invalid(true);
                    Err(BPM_INVALID)
                }
            };
        }
        let form = ControlForm::of(&self.control_items, &self.timeline_id, id).ok_or("")?;
        let field = match field {
            1 => Field::Name,
            2 => Field::At,
            3 => Field::End,
            _ => Field::Turns,
        };
        form.typed(field, text, self.rate())
            .map_err(|why| match why {
                rails::Refused::Timecode => "field.timecodeInvalid",
                rails::Refused::Number => "field.integerInvalid",
                rails::Refused::Name => "",
            })
    }

    /// A list of the popover was picked: 0 beats, 1 beat unit, 2 repeat.
    pub fn popover_picked(&self, what: i32, index: i32) -> Option<Request> {
        let id = self.picked_mark.as_deref()?;
        let index = usize::try_from(index).ok()?;
        match what {
            0 => TempoForm::of(&self.tempo_changes, id)
                .map(|form| form.with_beats(u8::try_from(index + 1).unwrap_or(1))),
            1 => {
                let unit = *BEAT_UNITS.get(index)?;
                TempoForm::of(&self.tempo_changes, id).map(|form| form.with_unit(unit))
            }
            _ => ControlForm::of(&self.control_items, &self.timeline_id, id)?.repeat(index == 1),
        }
    }

    /// Delete in the popover: removes the tempo change, wait or loop.
    pub fn popover_delete(&self) -> Option<Request> {
        let id = self.picked_mark.as_deref()?;
        match TempoForm::of(&self.tempo_changes, id) {
            Some(form) => Some(form.remove()),
            None => ControlForm::of(&self.control_items, &self.timeline_id, id)
                .map(|form| form.remove()),
        }
    }
}

// ---- The menus, the names and the tabs ----

impl TimelineView {
    /// What a right click landed on, in the clip area (`area` 2, at `x`, `y` of it) or in the headers (3, `y` counted
    /// from the top of the rows). A click on an item that is not selected selects it, as a click would.
    pub fn context_spot(
        &mut self,
        window: &EditorWindow,
        area: i32,
        (x, y): (f64, f64),
        playhead: u64,
    ) -> Where {
        let snap = self.snap_on;
        if area == 3 {
            return match self.lanes.lane_at(y) {
                Some(l) => {
                    let lane = &self.lanes.lanes[l];
                    Where::Header {
                        kind: lane.kind,
                        track: lane.id.clone(),
                        muted: lane.muted,
                        unity: lane.gain_db == 0.0,
                        playhead,
                        snap,
                    }
                }
                None => Where::Tracks { playhead },
            };
        }
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        if let Some((l, i, Handle::Point(index), _)) = self.grip_at(cx, cy) {
            let item = &self.lanes.lanes[l].items[i];
            return Where::Point {
                id: item.id.clone(),
                index,
                curve: item.envelope[index].curve,
            };
        }
        let Some(hit) = self.lanes.hit(self.px, cx, cy) else {
            return Where::Empty { playhead, snap };
        };
        let lane = &self.lanes.lanes[hit.lane];
        let (kind, track) = (lane.kind, lane.id.clone());
        // Video clips have no menu of their own: the lane's.
        if let Some((id, _)) = hit.item.filter(|_| kind != Kind::Video) {
            let (l, i) = self.lanes.index[&id];
            let item = &self.lanes.lanes[l].items[i];
            let (at, muted, unity) = (item.start as u64, lane.muted, lane.gain_db == 0.0);
            if !self.picked.contains(&id) {
                self.picked_mark = None;
                self.set_selection(window, vec![id.clone()]);
            }
            return Where::Item {
                kind,
                track,
                id,
                at,
                muted,
                unity,
                snap,
            };
        }
        Where::Lane {
            kind,
            track,
            at: (cx / self.px).round().max(0.0) as u64,
            playhead,
            snap,
        }
    }

    /// A double click in the clip area on the empty part of a lane that holds notes, events or orders: what adding
    /// one there does, at the frame the magnet picks.
    pub fn add_spot(&self, x: f64, y: f64) -> Option<(Kind, String, u64)> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let lane = &self.lanes.lanes[hit.lane];
        if hit.item.is_some() || lane.kind.is_clip() {
            return None;
        }
        let frame = self
            .magnet()
            .point((cx / self.px).round().max(0.0), &[], false)
            .0;
        Some((lane.kind, lane.id.clone(), frame as u64))
    }

    /// A double click in the clip area on the label of an audio clip: its name is typed over.
    pub fn clip_label_at(&self, x: f64, y: f64) -> Option<String> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let (id, _) = hit.item?;
        let lane = &self.lanes.lanes[hit.lane];
        (lane.kind == Kind::Audio && cy - lane.y < 24.0).then_some(id)
    }

    /// A double click in the headers, at `y` from the top of the rows: the track whose name it landed on.
    pub fn header_name_at(&self, x: f64, y: f64) -> Option<String> {
        let lane = &self.lanes.lanes[self.lanes.lane_at(y)?];
        let top = Self::name_top(lane.kind);
        let inside = y - lane.y >= top && y - lane.y < top + 28.0;
        (inside && (NAME_FROM..=HEADER_W - NAME_TO).contains(&x)).then(|| lane.id.clone())
    }

    /// Where the name row of a header begins.
    fn name_top(kind: Kind) -> f64 {
        if kind.is_audio() { 8.0 } else { 4.0 }
    }

    fn start_naming(&mut self, window: &EditorWindow, naming: Naming, rename_in: i32, text: &str) {
        self.stop_rename(window);
        self.naming = Some(naming);
        let data = window.global::<TimelineData>();
        data.set_rename_in(rename_in);
        data.set_rename_text(text.into());
        data.set_rename_on(true);
    }

    /// Shows the field that types over the name of the track `id`.
    pub fn rename_track(&mut self, window: &EditorWindow, id: &str) {
        let Some(lane) = self.lanes.lanes.iter().find(|l| l.id == id) else {
            return;
        };
        let (y, name) = (lane.y + Self::name_top(lane.kind), lane.name.clone());
        self.start_naming(window, Naming::Track(id.to_owned()), 1, &name);
        window.global::<TimelineData>().set_rename_y(len(y));
    }

    /// Shows the field that types over the name of the clip `id`.
    pub fn rename_clip(&mut self, window: &EditorWindow, id: &str) {
        let Some(&(l, i)) = self.lanes.index.get(id) else {
            return;
        };
        let (x, w) = self.lanes.extent_px(l, i, self.px);
        let lane = &self.lanes.lanes[l];
        let (y, name) = (lane.y + 4.0, lane.items[i].label.clone());
        self.start_naming(window, Naming::Clip(id.to_owned()), 2, &name);
        let data = window.global::<TimelineData>();
        data.set_rename_x(len(x));
        data.set_rename_y(len(y));
        data.set_rename_w(len(w));
    }

    /// Shows the field that types over the name of the tab `index`, which is `id` and is called `name`.
    pub fn rename_tab(&mut self, window: &EditorWindow, index: usize, id: &str, name: &str) {
        self.start_naming(window, Naming::Timeline(id.to_owned()), 3, name);
        window
            .global::<TimelineData>()
            .set_rename_x(len(index as f64 * TAB_W));
    }

    /// The tab `from` was dragged `dx` pixels, among `count`: the line where it would land, and the index it takes.
    pub fn drag_tab(&self, window: &EditorWindow, from: usize, dx: f64, count: usize) -> usize {
        let to = context::drop_index(&vec![TAB_W; count], from, dx);
        let above = if to <= from { to } else { to + 1 };
        window.global::<TimelineData>().set_tab_line(if to == from {
            len(-1.0)
        } else {
            len(above as f64 * TAB_W)
        });
        to
    }

    pub fn drop_tab(&self, window: &EditorWindow) {
        window.global::<TimelineData>().set_tab_line(len(-1.0));
    }
}
