//! Adding, curving and taking away points on the canvas: a double click on a line, Delete, and the menu of a right
//! click. They ask the same of the backend as the properties do.

use xhape_project::mapping::{
    FULL_CORNERS, MAX_MASK_POINTS, MappingOp, MaskOp, Point, Size, VideoScreen, nearest_line,
};

use super::props::{key, mask};
use super::{
    Advanced, After, Canvas, Handle, Hit, Key, Kind, Outcome, Request, Stage, Surface, Word,
};

/// How far from a line, in pixels, a click is still on it.
const LINE_REACH: f32 = 8.0;
const LEAST: usize = 3;

/// Where the pointer is.
#[derive(Debug, Clone, Copy)]
pub struct Pointer {
    /// 0 to 1 over the picture, which is drawn `viewport` pixels large.
    pub at: Point,
    pub viewport: (f32, f32),
}

/// The points of a slice or a mask on a stage, and which of them the lines curve through and which were added to a curve.
struct Edge {
    surface: Surface,
    points: Vec<Point>,
    curved: Vec<bool>,
    added: Vec<f32>,
}

/// A slice with a mesh has none: its points are the crossings of the mesh.
fn edges(screen: &VideoScreen, stage: Stage, picture: Size) -> Vec<Edge> {
    let aspect = picture.width / picture.height.max(1.0);
    let slices = screen.slices.iter().filter(|s| s.mesh.is_none()).map(|s| {
        let points = match (stage, &s.shape) {
            (Stage::Input, Some(_)) => s.input_points(aspect),
            (Stage::Input, None) => s.input_outline(aspect),
            _ => s.output_points(),
        };
        let curved = s.shape.as_ref().map_or_else(
            || vec![false; FULL_CORNERS.len()],
            |shape| shape.points.iter().map(|p| p.curved).collect(),
        );
        Edge {
            surface: Surface::slice(&s.id),
            points,
            curved,
            added: s.shape.as_ref().map_or_else(Vec::new, |s| s.added.clone()),
        }
    });
    // The masks are of the screen, so the input stage does not show them.
    let masks = screen.masks.iter().filter(|_| stage == Stage::Output);
    let masks = masks.map(|m| Edge {
        surface: Surface::mask(&m.id),
        points: m.points.clone(),
        curved: vec![m.smooth; m.points.len()],
        added: m.added.clone(),
    });
    slices.chain(masks).collect()
}

fn add(screen: &str, surface: &Surface, after: usize, along: f32, size: Size) -> Outcome {
    let id = surface.id.clone();
    let then = After::Points(vec![after + 1]);
    match surface.kind {
        Kind::Slice => {
            let op = MappingOp::AddShapePoint {
                id,
                after,
                along,
                size,
            };
            let screen = screen.into();
            Outcome::Edit(Request::Mapping { screen, op }, then)
        }
        Kind::Mask => mask(screen, MaskOp::AddPoint { id, after, along }, then),
    }
}

fn remove(screen: &str, surface: &Surface, points: Vec<usize>, size: Size) -> Outcome {
    let id = surface.id.clone();
    let then = After::Points(Vec::new());
    match surface.kind {
        Kind::Slice => {
            let op = MappingOp::RemoveShapePoints { id, points, size };
            let screen = screen.into();
            Outcome::Edit(Request::Mapping { screen, op }, then)
        }
        Kind::Mask => mask(screen, MaskOp::RemovePoints { id, points }, then),
    }
}

impl Advanced {
    /// The line under the pointer, as its edge, the point it starts at and how far along it the pointer is. One of
    /// what is picked goes before the others, which it may share a side with.
    fn line_at(
        &self,
        screen: &VideoScreen,
        canvas: &Canvas,
        picture: Size,
        pointer: Pointer,
    ) -> Option<(Edge, usize, f32)> {
        match canvas.hit(pointer.at, pointer.viewport) {
            Hit::Point(..) | Hit::Grip(Handle::Scale(0..4), ..) => return None,
            _ => {}
        }
        edges(screen, self.stage, picture)
            .into_iter()
            .filter_map(|edge| {
                let curved = |i: usize| edge.curved[i];
                let (after, along, far) = nearest_line(
                    &edge.points,
                    curved,
                    &edge.added,
                    pointer.at,
                    pointer.viewport,
                )?;
                (far <= LINE_REACH).then_some((edge, after, along, far))
            })
            .min_by(|a, b| {
                let rank = |edge: &Edge| !self.selection.has(&edge.surface);
                rank(&a.0).cmp(&rank(&b.0)).then(a.3.total_cmp(&b.3))
            })
            .map(|(edge, after, along, _)| (edge, after, along))
    }

    /// A double click: on a line it adds a point there. `size` is the stage's, in pixels.
    pub fn double_click(
        &mut self,
        screens: &[VideoScreen],
        size: Size,
        picture: Size,
        pointer: Pointer,
    ) -> Outcome {
        let (Some(canvas), Some(screen)) = (self.canvas(screens, size), self.current(screens))
        else {
            return Outcome::Nothing;
        };
        let Some((edge, after, along)) = self.line_at(screen, &canvas, picture, pointer) else {
            return Outcome::Nothing;
        };
        let asked = add(&screen.id, &edge.surface, after, along, picture);
        // The click may have been just outside, which picks nothing or what is beside it.
        self.select(&screen.id.clone(), Some(edge.surface), false);
        asked
    }

    /// Delete: takes away the points that are picked, down to three.
    pub fn delete_points(&self, screens: &[VideoScreen], picture: Size) -> Outcome {
        let (Some(surface), Some(screen)) = (self.selection.single(), self.current(screens)) else {
            return Outcome::Nothing;
        };
        if self.stage == Stage::Fixtures {
            return Outcome::Nothing;
        }
        let points = self.selection.points.clone();
        let edges = edges(screen, self.stage, picture);
        let edge = edges.iter().find(|edge| edge.surface == *surface);
        // A plain slice has no points to pick on the input.
        match edge {
            Some(edge) if !points.is_empty() && edge.points.len() >= points.len() + LEAST => {
                remove(&screen.id, surface, points, picture)
            }
            _ => Outcome::Nothing,
        }
    }

    /// A right click: picks the point or the line under the pointer and says what can be done with it, each key with
    /// what it asks. Nothing elsewhere.
    pub fn menu(
        &mut self,
        screens: &[VideoScreen],
        size: Size,
        picture: Size,
        pointer: Pointer,
    ) -> Vec<(Key, Outcome)> {
        if self.dragging() {
            return Vec::new();
        }
        let (Some(canvas), Some(screen)) = (self.canvas(screens, size), self.current(screens))
        else {
            return Vec::new();
        };
        let Hit::Point(surface, index) = canvas.hit(pointer.at, pointer.viewport) else {
            let Some((edge, after, along)) = self.line_at(screen, &canvas, picture, pointer) else {
                return Vec::new();
            };
            let full = edge.points.len() >= MAX_MASK_POINTS;
            let asked = add(&screen.id, &edge.surface, after, along, picture);
            self.select(&screen.id.clone(), Some(edge.surface), false);
            return vec![(
                key(Word::Key("setup.video.addPointHere"), false, full),
                asked,
            )];
        };
        let Some(edge) = edges(screen, self.stage, picture)
            .into_iter()
            .find(|edge| edge.surface == surface)
        else {
            return Vec::new();
        };
        let screen = screen.id.clone();
        self.selection = self.selection.pick_point(&surface, index, false);
        let points = self.selection.points.clone();
        let mut keys = Vec::new();
        if surface.kind == Kind::Slice {
            let on = points.iter().all(|&at| edge.curved[at]);
            let op = MappingOp::SetCurved {
                id: surface.id.clone(),
                points: points.clone(),
                curved: !on,
                size: picture,
            };
            let request = Request::Mapping {
                screen: screen.clone(),
                op,
            };
            keys.push((
                key(Word::Key("setup.video.curvedPoints"), on, false),
                Outcome::Edit(request, After::Points(points.clone())),
            ));
        }
        let word = if points.len() > 1 {
            "envelope.removePoints"
        } else {
            "setup.video.removePoint"
        };
        let few = edge.points.len() < points.len() + LEAST;
        keys.push((
            key(Word::Key(word), false, few),
            remove(&screen, &surface, points, picture),
        ));
        keys
    }
}
