//! A drag on the canvas: what it holds, how it is asked of the backend (which does the maths of moving, scaling,
//! rotating and snapping, `xhape_project::mapping::transform`) and what the backend answered while it runs.

use serde::Deserialize;
use serde_json::{Value, json};
use xhape_project::mapping::{
    MappingTransform, Point, Rect, VideoScreen, preview_mapping_transform,
};

use super::select::{Kind, Selection};
use super::tools::{Mode, Stage, Tools};

/// How far, in pixels, the pointer has to go before a press is a drag.
pub const DRAG_AT: f32 = 3.0;

/// A drag in progress.
#[derive(Debug, Clone)]
pub struct Gesture {
    pub screen: String,
    targets: Vec<Value>,
    mode: Mode,
    viewport: (f32, f32),
    from: Point,
    /// From where the hand took hold to where the drag's own point is: the handle is not under the pointer's centre.
    offset: Point,
    anchor: Option<Point>,
    /// A lone slice corner takes the corners on its edges along (the tools' switch).
    pub linked: bool,
    /// The pointer has gone far enough for this to be a drag and not a click.
    pub moved: bool,
}

impl Gesture {
    /// A drag that began at `pointer` of the surfaces of `selection`; `handle` is the point a scale takes hold of and
    /// the one it keeps in place.
    pub fn begin(
        screen: &str,
        stage: Stage,
        selection: &Selection,
        mode: Mode,
        viewport: (f32, f32),
        pointer: Point,
        handle: Option<(Point, Point)>,
    ) -> Self {
        let targets = selection
            .surfaces
            .iter()
            .map(|surface| {
                if stage == Stage::Input {
                    return json!({
                        "kind": "sliceInput",
                        "id": surface.id,
                        "points": (!selection.points.is_empty()).then_some(&selection.points),
                    });
                }
                let kind = match surface.kind {
                    Kind::Slice => "sliceOutput",
                    Kind::Mask => "mask",
                };
                json!({
                    "kind": kind,
                    "id": surface.id,
                    "points": (!selection.points.is_empty()).then_some(&selection.points),
                })
            })
            .collect();
        let from = handle.map_or(pointer, |(from, _)| from);
        Self {
            screen: screen.into(),
            targets,
            mode,
            viewport,
            from,
            offset: Point {
                x: from.x - pointer.x,
                y: from.y - pointer.y,
            },
            anchor: handle.map(|(_, anchor)| anchor),
            linked: false,
            moved: false,
        }
    }

    /// The pointer at `pointer`: whether it has gone far enough to count as a drag, which it keeps counting as.
    pub fn follow(&mut self, pointer: Point) -> bool {
        if !self.moved {
            let to = self.to(pointer);
            let (dx, dy) = (
                (to.x - self.from.x) * self.viewport.0,
                (to.y - self.from.y) * self.viewport.1,
            );
            self.moved = dx.hypot(dy) >= DRAG_AT;
        }
        self.moved
    }

    fn to(&self, pointer: Point) -> Point {
        Point {
            x: pointer.x + self.offset.x,
            y: pointer.y + self.offset.y,
        }
    }

    /// What is asked of the backend for the pointer at `pointer`. The snap is on when the tools say so, and Alt
    /// turns it the other way for as long as it is held.
    pub fn transform(
        &self,
        pointer: Point,
        tools: &Tools,
        alt: bool,
        size: (f32, f32),
    ) -> Option<MappingTransform> {
        let (from, to) = (self.from, self.to(pointer));
        let point = |p: Point| json!({ "x": p.x, "y": p.y });
        let mut gesture = json!({
            "kind": self.mode.wire(),
            "from": point(from),
            "to": point(to),
        });
        if let Some(anchor) = self.anchor {
            gesture["anchor"] = point(anchor);
        }
        let snap = (tools.snap != alt).then(|| {
            json!({
                "grid": { "x": tools.grid_width as f32 / size.0, "y": tools.grid_height as f32 / size.1 },
                "geometry": true,
                "tolerance": tools.snap_distance,
            })
        });
        serde_json::from_value(json!({
            "targets": self.targets.iter().cloned().map(|mut t| {
                t["linked"] = json!(self.linked);
                t
            }).collect::<Vec<_>>(),
            "gesture": gesture,
            "viewport": { "width": self.viewport.0, "height": self.viewport.1 },
            "snap": snap,
        }))
        .ok()
    }
}

/// A shape's new place, while a drag is not let go.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Edit {
    SliceInput {
        id: String,
        input: Rect,
        #[serde(default)]
        rotation: f32,
    },
    SliceInputPoints {
        id: String,
        points: Vec<Point>,
    },
    SliceOutput {
        id: String,
        points: Vec<Point>,
    },
    Mask {
        id: String,
        points: Vec<Point>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Guide {
    pub axis: char,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Segment {
    pub from: Point,
    pub to: Point,
}

/// What the backend answers for a drag that is not let go: the shapes where they would be, and the lines that snapped
/// them there.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Draft {
    edits: Vec<Edit>,
    /// How many times as wide as it is high the picture is.
    #[serde(skip)]
    aspect: f32,
    pub guides: Vec<Guide>,
    pub segments: Vec<Segment>,
}

impl Draft {
    /// Asks the backend where `transform` puts the shapes of `screen`.
    pub fn of(screen: &VideoScreen, transform: &MappingTransform, aspect: f32) -> Option<Self> {
        let preview = preview_mapping_transform(screen, transform).ok()?;
        let draft: Self = serde_json::from_value(serde_json::to_value(preview).ok()?).ok()?;
        Some(Self { aspect, ..draft })
    }

    /// `screen` with the shapes where the drag has them.
    pub fn applied(&self, screen: &VideoScreen) -> VideoScreen {
        let mut screen = screen.clone();
        for edit in &self.edits {
            match edit {
                Edit::SliceInput {
                    id,
                    input,
                    rotation,
                } => {
                    if let Some(slice) = screen.slices.iter_mut().find(|s| s.id == *id) {
                        slice.input = *input;
                        slice.rotation = *rotation;
                    }
                }
                Edit::SliceInputPoints { id, points } => {
                    if let Some(slice) = screen.slices.iter_mut().find(|s| s.id == *id) {
                        let _ = slice.set_input_points(points, self.aspect);
                    }
                }
                Edit::SliceOutput { id, points } => {
                    if let Some(slice) = screen.slices.iter_mut().find(|s| s.id == *id) {
                        // As many as the screen's slice has: the preview was made from it.
                        let _ = slice.set_output_points(points);
                    }
                }
                Edit::Mask { id, points } => {
                    if let Some(mask) = screen.masks.iter_mut().find(|m| m.id == *id) {
                        mask.points.clone_from(points);
                    }
                }
            }
        }
        screen
    }
}
