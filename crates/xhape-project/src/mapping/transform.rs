//! One canvas gesture can move several shapes or a subset of their vertices.

use serde::{Deserialize, Serialize};

use super::*;
use crate::{ProjectError, Result};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingTransform {
    targets: Vec<Target>,
    gesture: Gesture,
    viewport: Size,
    snap: Option<Snap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    SliceInput,
    SliceOutput,
    Mask,
}

#[derive(Debug, Deserialize)]
struct Target {
    kind: Kind,
    id: String,
    points: Option<Vec<usize>>,
    /// A slice corner moved alone drags the two corners that share its edges along their axis, so the quad keeps
    /// its sides straight.
    #[serde(default)]
    linked: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Gesture {
    Move {
        from: Point,
        to: Point,
    },
    Scale {
        from: Point,
        to: Point,
        anchor: Option<Point>,
    },
    Rotate {
        from: Point,
        to: Point,
        anchor: Option<Point>,
    },
}

#[derive(Debug, Deserialize)]
struct Snap {
    grid: Option<Point>,
    #[serde(default)]
    geometry: bool,
    tolerance: f32,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MappingGeometryEdit {
    SliceInput {
        id: String,
        input: Rect,
        rotation: f32,
    },
    /// The points of a slice's shape on the picture, see [`Slice::set_input_points`].
    SliceInputPoints {
        id: String,
        points: Vec<Point>,
    },
    SliceOutput {
        id: String,
        /// The slice's [`Slice::output_points`].
        points: Vec<Point>,
    },
    Mask {
        id: String,
        points: Vec<Point>,
    },
}

#[derive(Debug, Serialize)]
pub struct MappingGuide {
    axis: char,
    value: f32,
}

#[derive(Debug, Serialize)]
pub struct MappingPreview {
    edits: Vec<MappingGeometryEdit>,
    guides: Vec<MappingGuide>,
    segments: Vec<Segment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Segment {
    from: Point,
    to: Point,
}

struct Shape<'a> {
    target: &'a Target,
    original: Vec<Point>,
    selected: Vec<usize>,
    /// How far a turned rectangle is turned, in radians: an input, or a slice or a mask on the output that is one (see
    /// [`turn_of`]).
    turn: f64,
    /// It is a slice placed by its four corners alone.
    cornered: bool,
    viewport: Size,
}

fn invalid(why: &str) -> ProjectError {
    ProjectError::Invalid(format!("video mapping transform: {why}"))
}

fn rect_corners(rect: Rect) -> [Point; 4] {
    FULL_CORNERS.map(|p| Point {
        x: rect.x + p.x * rect.width,
        y: rect.y + p.y * rect.height,
    })
}

/// The corners of a slice's input, turned as it is, in a picture of `viewport` pixels.
fn input_corners(slice: &Slice, viewport: Size) -> [Point; 4] {
    slice
        .input
        .turned_corners(slice.rotation, viewport.width / viewport.height)
}

fn center(points: &[Point]) -> Point {
    let mut min = points[0];
    let mut max = min;
    for point in &points[1..] {
        min.x = min.x.min(point.x);
        min.y = min.y.min(point.y);
        max.x = max.x.max(point.x);
        max.y = max.y.max(point.y);
    }
    Point {
        x: (min.x + max.x) / 2.0,
        y: (min.y + max.y) / 2.0,
    }
}

fn average(points: &[Point]) -> Point {
    let n = points.len() as f32;
    Point {
        x: points.iter().map(|p| p.x).sum::<f32>() / n,
        y: points.iter().map(|p| p.y).sum::<f32>() / n,
    }
}

/// The upright rectangle and the turn of four input corners (clockwise from the top left) in a picture of `viewport`
/// pixels: the sides are the lengths of two edges and the middle is where the corners average to.
fn input_rect(points: &[Point], viewport: Size) -> (Rect, f32) {
    let pixels = |from: Point, to: Point| {
        (
            f64::from(to.x - from.x) * f64::from(viewport.width),
            f64::from(to.y - from.y) * f64::from(viewport.height),
        )
    };
    let (x, y) = pixels(points[0], points[1]);
    let rotation = y.atan2(x).to_degrees() as f32;
    if rotation.abs() < 1e-3 {
        let rect = Rect {
            x: points[0].x,
            y: points[0].y,
            width: (points[2].x - points[0].x).max(MIN_SIDE),
            height: (points[2].y - points[0].y).max(MIN_SIDE),
        };
        return (rect, 0.0);
    }
    let (dx, dy) = pixels(points[0], points[3]);
    let width = ((x.hypot(y) / f64::from(viewport.width)) as f32).max(MIN_SIDE);
    let height = ((dx.hypot(dy) / f64::from(viewport.height)) as f32).max(MIN_SIDE);
    let middle = average(points);
    let rect = Rect {
        x: middle.x - width / 2.0,
        y: middle.y - height / 2.0,
        width,
        height,
    };
    (rect, rotation)
}

impl<'a> Shape<'a> {
    fn read(screen: &VideoScreen, target: &'a Target, viewport: Size) -> Result<Self> {
        let turn;
        let mut cornered = false;
        let aspect = viewport.width / viewport.height;
        let original = match target.kind {
            Kind::SliceInput | Kind::SliceOutput => {
                let slice = screen
                    .slices
                    .iter()
                    .find(|s| s.id == target.id)
                    .ok_or_else(|| invalid("unknown slice"))?;
                if target.kind == Kind::SliceInput && target.points.is_some() {
                    turn = 0.0;
                    slice.input_points(aspect)
                } else if target.kind == Kind::SliceInput {
                    turn = f64::from(slice.rotation).to_radians();
                    input_corners(slice, viewport).to_vec()
                } else {
                    cornered = slice.shape.is_none() && slice.mesh.is_none();
                    turn = if slice.shape.is_some() {
                        turn_of(&slice.output_points(), aspect)
                    } else {
                        turn_of(&slice.corners, aspect)
                    };
                    slice.output_points()
                }
            }
            Kind::Mask => {
                let mask = screen
                    .masks
                    .iter()
                    .find(|m| m.id == target.id)
                    .ok_or_else(|| invalid("unknown mask"))?;
                turn = turn_of(&mask.points, aspect);
                mask.points.clone()
            }
        };
        let selected = match &target.points {
            None => (0..original.len()).collect(),
            Some(indices) => {
                if indices.is_empty()
                    || indices
                        .iter()
                        .enumerate()
                        .any(|(i, index)| *index >= original.len() || indices[..i].contains(index))
                {
                    return Err(invalid("invalid vertex selection"));
                }
                indices.clone()
            }
        };
        Ok(Self {
            target,
            original,
            selected,
            turn,
            cornered,
            viewport,
        })
    }

    /// The rectangle of a slice's part of the picture, which is moved as a whole.
    fn part(&self) -> bool {
        self.target.kind == Kind::SliceInput && self.target.points.is_none()
    }

    fn whole(&self) -> bool {
        self.selected.len() == self.original.len()
    }

    /// Where its points may be: within [`REACH`], or as far off as they already are.
    fn range(&self) -> std::ops::RangeInclusive<f32> {
        // Room for rounding, which the commit takes back.
        const SLACK: f32 = 1e-5;
        let points = || self.original.iter().flat_map(|p| [p.x, p.y]);
        points().fold(*REACH.start(), f32::min) - SLACK
            ..=points().fold(*REACH.end(), f32::max) + SLACK
    }

    fn linked(&self) -> bool {
        self.target.linked && self.cornered
    }

    fn geometry_edit(self, points: Vec<Point>) -> Result<MappingGeometryEdit> {
        let id = self.target.id.clone();
        Ok(match self.target.kind {
            Kind::SliceInput if !self.part() => {
                MappingGeometryEdit::SliceInputPoints { id, points }
            }
            Kind::SliceInput => {
                let (input, rotation) = input_rect(&points, self.viewport);
                MappingGeometryEdit::SliceInput {
                    id,
                    input,
                    rotation,
                }
            }
            Kind::SliceOutput => MappingGeometryEdit::SliceOutput { id, points },
            Kind::Mask => MappingGeometryEdit::Mask { id, points },
        })
    }
}

fn stationary_geometry(
    screen: &VideoScreen,
    targets: &[Shape<'_>],
    input: bool,
    viewport: Size,
) -> (Vec<Point>, Vec<Segment>) {
    let mut points = FULL_CORNERS.to_vec();
    points.push(center(&FULL_CORNERS));
    let mut segments = Vec::new();
    let mut add = |kind: Kind, id: &str, geometry: &[Point], looped: bool| {
        let target = targets
            .iter()
            .find(|s| s.target.kind == kind && s.target.id == id);
        let fixed = |index| target.is_none_or(|s| !s.whole() && !s.selected.contains(&index));
        points.extend(
            geometry
                .iter()
                .enumerate()
                .filter_map(|(index, point)| fixed(index).then_some(*point)),
        );
        // The points of a mesh are a grid, not a loop with sides to follow.
        let sides = if looped { geometry } else { &[] };
        for (index, &from) in sides.iter().enumerate().filter(|(index, _)| fixed(*index)) {
            let next = (index + 1) % geometry.len();
            let to = geometry[next];
            // Axis-aligned edges already provide horizontal or vertical guides.
            if fixed(next) && from.x != to.x && from.y != to.y {
                segments.push(Segment { from, to });
            }
        }
        if target.is_none() {
            points.push(center(geometry));
        }
    };
    for slice in screen.slices.iter().filter(|s| !s.hidden) {
        if input {
            let points = if slice.shape.is_some() {
                slice.input_points(viewport.width / viewport.height)
            } else {
                input_corners(slice, viewport).to_vec()
            };
            add(Kind::SliceInput, &slice.id, &points, true);
        } else {
            add(
                Kind::SliceOutput,
                &slice.id,
                &slice.output_points(),
                slice.mesh.is_none(),
            );
        }
    }
    if !input {
        for mask in screen.masks.iter().filter(|m| !m.hidden) {
            add(Kind::Mask, &mask.id, &mask.points, true);
        }
    }
    (points, segments)
}

fn segment_snap(
    points: &[Point],
    segments: &[Segment],
    viewport: Size,
    tolerance: f32,
) -> Option<(Point, Segment, f32)> {
    let pixels = |point: Point| Point {
        x: point.x * viewport.width,
        y: point.y * viewport.height,
    };
    let dot = |a: Point, b: Point| a.x * b.x + a.y * b.y;
    let mut best: Option<(Point, Segment, f32)> = None;
    for &segment in segments {
        let edge = difference(segment.to, segment.from);
        let edge_px = pixels(edge);
        let length_squared = dot(edge_px, edge_px);
        if length_squared <= f32::EPSILON {
            continue;
        }
        for &point in points {
            let offset = difference(point, segment.from);
            let t = dot(pixels(offset), edge_px) / length_squared;
            if !(0.0..=1.0).contains(&t) {
                continue;
            }
            let delta = Point {
                x: edge.x * t - offset.x,
                y: edge.y * t - offset.y,
            };
            let delta_px = pixels(delta);
            let distance = delta_px.x.hypot(delta_px.y);
            if distance <= tolerance && best.is_none_or(|(_, _, old)| distance < old) {
                best = Some((delta, segment, distance));
            }
        }
    }
    best
}

fn nearest_snap(
    moving: impl Iterator<Item = f32>,
    stationary: &[f32],
    grid: Option<f32>,
    tolerance: f32,
) -> Option<(f32, f32)> {
    moving
        .flat_map(|value| {
            let grid_line = grid.map(|step| (value / step).round() * step);
            stationary
                .iter()
                .copied()
                .chain(grid_line)
                .map(move |guide| (guide - value, guide))
        })
        .filter(|(delta, _)| delta.abs() <= tolerance)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

fn snapped(
    points: &[Point],
    stationary: &[Point],
    viewport: Size,
    snap: Option<&Snap>,
) -> (Point, Vec<MappingGuide>) {
    let mut delta = Point { x: 0.0, y: 0.0 };
    let mut guides = Vec::new();
    if let Some(snap) = snap {
        let xs: Vec<_> = stationary.iter().map(|p| p.x).collect();
        let ys: Vec<_> = stationary.iter().map(|p| p.y).collect();
        if let Some((x, value)) = nearest_snap(
            points.iter().map(|p| p.x),
            &xs,
            snap.grid.map(|p| p.x).filter(|step| *step > 0.0),
            snap.tolerance / viewport.width,
        ) {
            delta.x = x;
            guides.push(MappingGuide { axis: 'x', value });
        }
        if let Some((y, value)) = nearest_snap(
            points.iter().map(|p| p.y),
            &ys,
            snap.grid.map(|p| p.y).filter(|step| *step > 0.0),
            snap.tolerance / viewport.height,
        ) {
            delta.y = y;
            guides.push(MappingGuide { axis: 'y', value });
        }
    }
    (delta, guides)
}

fn translated(point: Point, delta: Point) -> Point {
    Point {
        x: point.x + delta.x,
        y: point.y + delta.y,
    }
}

fn difference(to: Point, from: Point) -> Point {
    Point {
        x: to.x - from.x,
        y: to.y - from.y,
    }
}

fn rotate(point: Point, anchor: Point, viewport: Size, angle: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    let offset = difference(point, anchor);
    let width = f64::from(viewport.width);
    let height = f64::from(viewport.height);
    let x = f64::from(offset.x) * width;
    let y = f64::from(offset.y) * height;
    translated(
        anchor,
        Point {
            x: ((x * cos - y * sin) / width) as f32,
            y: ((x * sin + y * cos) / height) as f32,
        },
    )
}

/// `points` turned `degrees` clockwise about their middle on a screen of `size`.
pub(super) fn turned_points(points: &[Point], degrees: f32, size: Size) -> Vec<Point> {
    let middle = average(points);
    let angle = f64::from(degrees).to_radians();
    let turn = |&point| rotate(point, middle, size, angle);
    points.iter().map(turn).collect()
}

/// The degrees of the steps a rotation snaps to.
const ROTATION_STEP: f64 = 15.0;

fn shortest_angle(angle: f64) -> f64 {
    let pi = std::f64::consts::PI;
    (angle + pi).rem_euclid(2.0 * pi) - pi
}

// Project each target line onto the vertex's circle and choose the smallest correction.
fn snap_rotation(
    selected: &[Point],
    stationary: &[Point],
    anchor: Point,
    viewport: Size,
    angle: f64,
    snap: &Snap,
) -> Option<(f64, MappingGuide)> {
    let mut best: Option<(f64, MappingGuide)> = None;
    for point in selected {
        let point = rotate(*point, anchor, viewport, angle);
        let offset = difference(point, anchor);
        let x = f64::from(offset.x) * f64::from(viewport.width);
        let y = f64::from(offset.y) * f64::from(viewport.height);
        let radius = x.hypot(y);
        if radius <= f64::EPSILON {
            continue;
        }
        let bearing = y.atan2(x);
        for (axis, value, center, size, grid) in [
            (
                'x',
                point.x,
                anchor.x,
                viewport.width,
                snap.grid.map(|p| p.x),
            ),
            (
                'y',
                point.y,
                anchor.y,
                viewport.height,
                snap.grid.map(|p| p.y),
            ),
        ] {
            let grid_line = grid
                .filter(|step| *step > 0.0)
                .map(|step| (value / step).round() * step);
            let lines = stationary
                .iter()
                .map(|point| if axis == 'x' { point.x } else { point.y });
            for line in lines.chain(grid_line) {
                if (line - value).abs() * size > snap.tolerance {
                    continue;
                }
                let ratio = f64::from(line - center) * f64::from(size) / radius;
                if !(-1.0..=1.0).contains(&ratio) {
                    continue;
                }
                let bearings = if axis == 'x' {
                    [ratio.acos(), -ratio.acos()]
                } else {
                    [ratio.asin(), std::f64::consts::PI - ratio.asin()]
                };
                for target in bearings {
                    let delta = shortest_angle(target - bearing);
                    let travel = 2.0 * radius * (delta / 2.0).sin().abs();
                    if travel <= f64::from(snap.tolerance)
                        && best
                            .as_ref()
                            .is_none_or(|(previous, _)| delta.abs() < previous.abs())
                    {
                        best = Some((delta, MappingGuide { axis, value: line }));
                    }
                }
            }
        }
    }
    best
}

/// The turn that puts what is rotated at a whole step of `ROTATION_STEP`: an edge of the selection when it has two
/// points or more (so a slice already tilted snaps its edges to the horizontal, the vertical and the diagonals).
/// A lone vertex has no orientation and keeps to the shapes and the grid. Only when the farthest point travels at
/// most `tolerance` pixels.
fn snap_rotation_angle(
    selected: &[Point],
    anchor: Point,
    viewport: Size,
    angle: f64,
    tolerance: f32,
) -> Option<f64> {
    let pixels = |from: Point, to: Point| {
        let offset = difference(to, from);
        (
            f64::from(offset.x) * f64::from(viewport.width),
            f64::from(offset.y) * f64::from(viewport.height),
        )
    };
    let [first, second, ..] = selected else {
        return None;
    };
    let (x, y) = pixels(*first, *second);
    let radius = selected
        .iter()
        .map(|point| {
            let (x, y) = pixels(anchor, *point);
            x.hypot(y)
        })
        .fold(0.0, f64::max);
    if radius <= f64::EPSILON {
        return None;
    }
    let step = ROTATION_STEP.to_radians();
    let current = y.atan2(x) + angle;
    let delta = shortest_angle((current / step).round() * step - current);
    (2.0 * radius * (delta / 2.0).sin().abs() <= f64::from(tolerance)).then_some(delta)
}

fn snap_rotation_segment(
    selected: &[Point],
    segments: &[Segment],
    anchor: Point,
    viewport: Size,
    angle: f64,
    tolerance: f32,
) -> Option<(f64, Segment)> {
    let pixels = |point: Point| {
        let offset = difference(point, anchor);
        (
            f64::from(offset.x) * f64::from(viewport.width),
            f64::from(offset.y) * f64::from(viewport.height),
        )
    };
    let mut best: Option<(f64, Segment)> = None;
    for &point in selected {
        let (x, y) = pixels(point);
        let radius = x.hypot(y);
        if radius <= f64::EPSILON {
            continue;
        }
        let bearing = y.atan2(x) + angle;
        let (sin, cos) = bearing.sin_cos();
        let (current_x, current_y) = (radius * cos, radius * sin);
        for &segment in segments {
            let (ax, ay) = pixels(segment.from);
            let (bx, by) = pixels(segment.to);
            let (dx, dy) = (bx - ax, by - ay);
            let tolerance = f64::from(tolerance);
            if current_x < ax.min(bx) - tolerance
                || current_x > ax.max(bx) + tolerance
                || current_y < ay.min(by) - tolerance
                || current_y > ay.max(by) + tolerance
            {
                continue;
            }
            let length_sq = dx * dx + dy * dy;
            if length_sq <= f64::EPSILON {
                continue;
            }
            let closest = -(ax * dx + ay * dy) / length_sq;
            let perpendicular_sq = (ax + dx * closest).powi(2) + (ay + dy * closest).powi(2);
            if perpendicular_sq > radius * radius {
                continue;
            }
            let span = ((radius * radius - perpendicular_sq) / length_sq).sqrt();
            for t in [closest - span, closest + span] {
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }
                let delta = shortest_angle((ay + dy * t).atan2(ax + dx * t) - bearing);
                if 2.0 * radius * (delta / 2.0).sin().abs() <= tolerance
                    && best.is_none_or(|(old, _)| delta.abs() < old.abs())
                {
                    best = Some((delta, segment));
                }
            }
        }
    }
    best
}

/// Scales a turned rectangle that is part of a group: its middle goes with the group, and each side grows as a line in
/// its direction does, so it stays a rectangle with the same turn.
fn scale_turned(
    points: &mut [Point],
    turn: f64,
    (x, y): (f32, f32),
    anchor: Point,
    viewport: Size,
) {
    let middle = average(points);
    let offset = difference(middle, anchor);
    let moved = Point {
        x: offset.x * x - offset.x,
        y: offset.y * y - offset.y,
    };
    let (sin, cos) = turn.sin_cos();
    let (x, y) = (f64::from(x), f64::from(y));
    let (along, across) = ((x * cos).hypot(y * sin), (x * sin).hypot(y * cos));
    for point in points {
        let local = difference(rotate(*point, middle, viewport, -turn), middle);
        let sized = Point {
            x: local.x * along as f32,
            y: local.y * across as f32,
        };
        let turned = rotate(translated(middle, sized), middle, viewport, turn);
        *point = translated(turned, moved);
    }
}

// Limit everyone by the same fraction of the gesture to keep their relative arrangement. What is already past a limit
// can stay there or come back.
fn limit(before: f32, after: f32, min: f32, max: f32) -> f32 {
    let (min, max) = (min.min(before), max.max(before));
    if after < min {
        (min - before) / (after - before)
    } else if after > max {
        (max - before) / (after - before)
    } else {
        1.0
    }
}

/// Calculates the geometry and guides shown during a gesture and committed on release.
pub fn preview_mapping_transform(
    screen: &VideoScreen,
    transform: &MappingTransform,
) -> Result<MappingPreview> {
    validate(&screen.slices)?;
    validate_masks(&screen.masks)?;
    let MappingTransform {
        targets,
        gesture,
        viewport,
        snap,
    } = transform;
    if targets.is_empty() || targets.len() > MAX_SLICES + MAX_MASKS {
        return Err(invalid("invalid number of targets"));
    }
    let input = targets[0].kind == Kind::SliceInput;
    let (from, mut to, anchor) = match *gesture {
        Gesture::Move { from, to } => (from, to, None),
        Gesture::Scale { from, to, anchor } | Gesture::Rotate { from, to, anchor } => {
            (from, to, anchor)
        }
    };
    let valid_point = |p: Point| {
        [p.x, p.y]
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= 10_000.0)
    };
    if !valid_point(from)
        || !valid_point(to)
        || anchor.is_some_and(|p| !valid_point(p))
        || ![viewport.width, viewport.height]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.0)
        || snap.as_ref().is_some_and(|s| {
            !s.tolerance.is_finite()
                || s.tolerance < 0.0
                || s.grid
                    .is_some_and(|p| !valid_point(p) || p.x < 0.0 || p.y < 0.0)
        })
    {
        return Err(invalid("invalid pointer, viewport or snapping settings"));
    }
    let mut shapes = Vec::with_capacity(targets.len());
    for (index, target) in targets.iter().enumerate() {
        if input != (target.kind == Kind::SliceInput)
            || targets[..index]
                .iter()
                .any(|t| t.kind == target.kind && t.id == target.id)
        {
            return Err(invalid("repeated target or mixed stages"));
        }
        shapes.push(Shape::read(screen, target, *viewport)?);
    }
    let selected: Vec<_> = shapes
        .iter()
        .flat_map(|shape| shape.selected.iter().map(|&i| shape.original[i]))
        .collect();
    let anchor = anchor.unwrap_or_else(|| {
        if selected.len() == 1 {
            center(&shapes[0].original)
        } else if matches!(gesture, Gesture::Rotate { .. }) {
            // Unlike the middle of the box round them, it stays put while they turn.
            average(&selected)
        } else {
            center(&selected)
        }
    });
    // A turned rectangle scales along its own sides: it is scaled as if it were upright, and turned again.
    let turn = match (gesture, shapes.as_slice()) {
        (Gesture::Scale { .. }, [shape]) if shape.whole() => shape.turn,
        _ => 0.0,
    };
    let along = |point: Point, angle: f64| {
        if angle == 0.0 {
            point
        } else {
            rotate(point, anchor, *viewport, angle)
        }
    };
    let (stationary, stationary_segments) = if snap.as_ref().is_some_and(|s| s.geometry) {
        stationary_geometry(screen, &shapes, input, *viewport)
    } else {
        (Vec::new(), Vec::new())
    };
    let moving = match gesture {
        Gesture::Move { .. } => selected
            .iter()
            .copied()
            .chain([center(&selected)])
            .map(|point| translated(point, difference(to, from)))
            .collect(),
        Gesture::Scale { .. } => vec![to],
        Gesture::Rotate { .. } => Vec::new(),
    };
    let (mut correction, mut guides) = snapped(&moving, &stationary, *viewport, snap.as_ref());
    let mut segments = Vec::new();
    let mut start = difference(along(from, -turn), anchor);
    if turn != 0.0 {
        // What the turn leaves of 0 at the middle of a side.
        let (x, y) = (start.x * viewport.width, start.y * viewport.height);
        let none = x.hypot(y) * 1e-3;
        if x.abs() < none {
            start.x = 0.0;
        }
        if y.abs() < none {
            start.y = 0.0;
        }
        if start.x == 0.0 || start.y == 0.0 {
            // The pull goes along the side only, so nothing lands where it would snap.
            correction = Point { x: 0.0, y: 0.0 };
            guides.clear();
        }
    }
    if matches!(gesture, Gesture::Scale { .. }) {
        if start.x.abs() < f32::EPSILON {
            correction.x = 0.0;
            guides.retain(|guide| guide.axis != 'x');
        }
        if start.y.abs() < f32::EPSILON {
            correction.y = 0.0;
            guides.retain(|guide| guide.axis != 'y');
        }
    }
    let free_axes = !matches!(gesture, Gesture::Scale { .. })
        || (start.x.abs() >= f32::EPSILON && start.y.abs() >= f32::EPSILON);
    if free_axes
        && let Some((delta, segment, distance)) = snap
            .as_ref()
            .and_then(|snap| segment_snap(&moving, &stationary_segments, *viewport, snap.tolerance))
        && (guides.is_empty()
            || distance < (correction.x * viewport.width).hypot(correction.y * viewport.height))
    {
        correction = delta;
        guides.clear();
        segments.push(segment);
    }
    to = translated(to, correction);
    let end = difference(along(to, -turn), anchor);
    let angle = |p: Point| {
        (f64::from(p.y) * f64::from(viewport.height))
            .atan2(f64::from(p.x) * f64::from(viewport.width))
    };
    let mut rotation = shortest_angle(angle(end) - angle(start));
    if matches!(gesture, Gesture::Rotate { .. }) {
        if let Some(snap) = snap {
            let axis = snap_rotation(&selected, &stationary, anchor, *viewport, rotation, snap);
            let segment = snap_rotation_segment(
                &selected,
                &stationary_segments,
                anchor,
                *viewport,
                rotation,
                snap.tolerance,
            );
            let step = snap_rotation_angle(&selected, anchor, *viewport, rotation, snap.tolerance);
            let nearest = |other: Option<f64>| {
                step.is_some_and(|step| other.is_none_or(|delta| step.abs() < delta.abs()))
            };
            if nearest(
                segment
                    .as_ref()
                    .map(|(c, _)| *c)
                    .into_iter()
                    .chain(axis.as_ref().map(|(c, _)| *c))
                    .min_by(|a, b| a.abs().total_cmp(&b.abs())),
            ) {
                rotation = shortest_angle(rotation + step.unwrap_or_default());
            } else if let Some((correction, segment)) = segment
                && axis
                    .as_ref()
                    .is_none_or(|(delta, _)| correction.abs() < delta.abs())
            {
                rotation = shortest_angle(rotation + correction);
                segments.push(segment);
            } else if let Some((correction, guide)) = axis {
                rotation = shortest_angle(rotation + correction);
                guides.push(guide);
            }
        }
        let inside = |angle| {
            shapes.iter().all(|shape| {
                let range = shape.range();
                let turned: Vec<_> = shape
                    .selected
                    .iter()
                    .map(|&index| rotate(shape.original[index], anchor, *viewport, angle))
                    .collect();
                // The upright rectangle, which is what is saved, keeps within reach as well.
                let upright = shape
                    .part()
                    .then(|| rect_corners(input_rect(&turned, *viewport).0));
                turned
                    .iter()
                    .chain(upright.iter().flatten())
                    .all(|point| range.contains(&point.x) && range.contains(&point.y))
            })
        };
        if !inside(rotation) {
            let mut lower = 0.0;
            let mut upper = 1.0;
            for _ in 0..24 {
                let middle = (lower + upper) / 2.0;
                if inside(rotation * middle) {
                    lower = middle;
                } else {
                    upper = middle;
                }
            }
            rotation *= lower;
            guides.clear();
            segments.clear();
        }
    }
    let factor = |from: f32, to: f32| {
        if from.abs() < f32::EPSILON {
            1.0
        } else {
            (to / from).max(0.001)
        }
    };
    let changed: Vec<_> = shapes
        .iter()
        .map(|shape| {
            let mut after = shape.original.clone();
            if matches!(gesture, Gesture::Scale { .. })
                && shapes.len() > 1
                && shape.turn != 0.0
                && shape.whole()
            {
                let by = (factor(start.x, end.x), factor(start.y, end.y));
                scale_turned(&mut after, shape.turn, by, anchor, *viewport);
                return after;
            }
            for &index in &shape.selected {
                let before = after[index];
                let offset = difference(along(before, -turn), anchor);
                after[index] = match gesture {
                    Gesture::Move { .. } => translated(before, difference(to, from)),
                    Gesture::Scale { .. } => along(
                        translated(
                            anchor,
                            Point {
                                x: offset.x * factor(start.x, end.x),
                                y: offset.y * factor(start.y, end.y),
                            },
                        ),
                        turn,
                    ),
                    Gesture::Rotate { .. } => rotate(before, anchor, *viewport, rotation),
                };
            }
            if let (true, Gesture::Move { .. }, [index]) =
                (shape.linked(), gesture, shape.selected.as_slice())
            {
                // Corners run clockwise from the top left: `^ 1` shares the horizontal edge, `3 - i` the vertical.
                if shape.turn == 0.0 {
                    let delta = difference(to, from);
                    after[index ^ 1].y = shape.original[index ^ 1].y + delta.y;
                    after[3 - index].x = shape.original[3 - index].x + delta.x;
                } else {
                    // The same along the sides of the turned rectangle.
                    let origin = shape.original[*index];
                    let turned = |point, angle| rotate(point, origin, *viewport, angle);
                    let delta = difference(turned(after[*index], -shape.turn), origin);
                    let pull = |x, y| {
                        difference(
                            turned(translated(origin, Point { x, y }), shape.turn),
                            origin,
                        )
                    };
                    after[index ^ 1] = translated(shape.original[index ^ 1], pull(0.0, delta.y));
                    after[3 - index] = translated(shape.original[3 - index], pull(delta.x, 0.0));
                }
            }
            after
        })
        .collect();
    let mut fraction = Point { x: 1.0, y: 1.0 };
    for (shape, after) in shapes.iter().zip(&changed) {
        for (before, point) in shape.original.iter().zip(after) {
            if !point.x.is_finite() || !point.y.is_finite() {
                return Err(invalid("transformed point out of range"));
            }
            fraction.x = fraction
                .x
                .min(limit(before.x, point.x, *REACH.start(), *REACH.end()));
            fraction.y = fraction
                .y
                .min(limit(before.y, point.y, *REACH.start(), *REACH.end()));
        }
        if shape.part() && shape.turn != 0.0 {
            // The upright rectangle, which is what is saved, keeps within reach as well.
            let (before, _) = input_rect(&shape.original, *viewport);
            let (after, _) = input_rect(after, *viewport);
            for (from, to) in rect_corners(before).into_iter().zip(rect_corners(after)) {
                fraction.x = fraction
                    .x
                    .min(limit(from.x, to.x, *REACH.start(), *REACH.end()));
                fraction.y = fraction
                    .y
                    .min(limit(from.y, to.y, *REACH.start(), *REACH.end()));
            }
        }
        if shape.part() && shape.turn == 0.0 && !matches!(gesture, Gesture::Rotate { .. }) {
            let before = difference(shape.original[2], shape.original[0]);
            let size = difference(after[2], after[0]);
            fraction.x = fraction.x.min(limit(before.x, size.x, MIN_SIDE, f32::MAX));
            fraction.y = fraction.y.min(limit(before.y, size.y, MIN_SIDE, f32::MAX));
        }
    }
    if matches!(gesture, Gesture::Rotate { .. }) {
        // Held back as an angle above; along a straight line it would shrink.
        fraction = Point { x: 1.0, y: 1.0 };
    } else if shapes.iter().any(|shape| shape.turn != 0.0) {
        // Held back on one axis alone, a turned rectangle would lean.
        let least = fraction.x.min(fraction.y);
        fraction = Point { x: least, y: least };
    }
    guides.retain(|guide| {
        if guide.axis == 'x' {
            fraction.x == 1.0
        } else {
            fraction.y == 1.0
        }
    });
    if fraction.x < 1.0 || fraction.y < 1.0 {
        segments.clear();
    }
    let x = fraction.x.clamp(0.0, 1.0);
    let y = fraction.y.clamp(0.0, 1.0);
    let edits = shapes
        .into_iter()
        .zip(changed)
        .map(|(shape, mut after)| {
            for (point, before) in after.iter_mut().zip(&shape.original) {
                point.x = before.x + (point.x - before.x) * x;
                point.y = before.y + (point.y - before.y) * y;
                let range = shape.range();
                point.x = point.x.clamp(*range.start(), *range.end());
                point.y = point.y.clamp(*range.start(), *range.end());
            }
            shape.geometry_edit(after)
        })
        .collect::<Result<_>>()?;
    Ok(MappingPreview {
        edits,
        guides,
        segments,
    })
}

/// Applies the same gesture as the preview to the current screen.
pub fn apply_mapping_transform(
    screen: &mut VideoScreen,
    transform: &MappingTransform,
) -> Result<()> {
    let preview = preview_mapping_transform(screen, transform)?;
    for edit in preview.edits {
        match edit {
            MappingGeometryEdit::SliceInput {
                id,
                input,
                rotation,
            } => {
                apply(
                    &mut screen.slices,
                    MappingOp::SetInput {
                        id,
                        input,
                        rotation: Some(rotation),
                    },
                    String::new,
                )?;
            }
            MappingGeometryEdit::SliceInputPoints { id, points } => {
                apply(
                    &mut screen.slices,
                    MappingOp::SetInputPoints {
                        id,
                        points,
                        size: transform.viewport,
                    },
                    String::new,
                )?;
            }
            MappingGeometryEdit::SliceOutput { id, points } => {
                apply(
                    &mut screen.slices,
                    MappingOp::SetOutputPoints { id, points },
                    String::new,
                )?;
            }
            MappingGeometryEdit::Mask { id, points } => {
                edit_masks(
                    &mut screen.masks,
                    MaskOp::SetPoints { id, points },
                    String::new,
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn screen() -> VideoScreen {
        let mut screen = screens(&[]).remove(0);
        screen.slices = added();
        screen.slices[0].id = "slice".into();
        edit_masks(&mut screen.masks, MaskOp::Add, || "mask".into()).unwrap();
        screen
    }

    #[test]
    fn preview_and_commit_match_for_mixed_geometry() {
        let mut screen = screen();
        let transform = serde_json::from_value(json!({
            "targets": [
                {"kind": "sliceOutput", "id": "slice", "points": [2]},
                {"kind": "mask", "id": "mask"}
            ],
            "gesture": {"kind": "move", "from": {"x": 0.0, "y": 0.0}, "to": {"x": 0.09, "y": 0.0}},
            "viewport": {"width": 100, "height": 100},
            "snap": {"grid": {"x": 0.5, "y": 0.0}, "tolerance": 2}
        }))
        .unwrap();
        let preview = preview_mapping_transform(&screen, &transform).unwrap();
        assert_eq!(
            serde_json::to_value(&preview.guides).unwrap(),
            json!([{"axis": "x", "value": 0.5}])
        );
        apply_mapping_transform(&mut screen, &transform).unwrap();
        assert_eq!(
            preview.edits,
            [
                MappingGeometryEdit::SliceOutput {
                    id: "slice".into(),
                    points: screen.slices[0].corners.to_vec()
                },
                MappingGeometryEdit::Mask {
                    id: "mask".into(),
                    points: screen.masks[0].points.clone()
                },
            ]
        );
        assert_eq!(screen.slices[0].corners[0], FULL_CORNERS[0]);
        assert!((screen.slices[0].corners[2].x - 1.1).abs() < 0.0001);
    }

    #[test]
    fn a_drag_should_move_one_point_of_a_mesh_even_with_linked_corners() {
        let mut screen = screen();
        let id = "slice".to_owned();
        let mesh = MappingOp::SetMesh {
            id,
            columns: 2,
            rows: 2,
        };
        apply(&mut screen.slices, mesh, String::new).unwrap();
        let before = screen.slices[0].clone();
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceOutput", "id": "slice", "points": [4], "linked": true}],
            "gesture": {"kind": "move", "from": {"x": 0.5, "y": 0.5}, "to": {"x": 0.6, "y": 0.7}},
            "viewport": {"width": 100, "height": 100},
        }))
        .unwrap();
        apply_mapping_transform(&mut screen, &transform).unwrap();
        let after = &screen.slices[0];
        assert_eq!(after.corners, before.corners);
        for (at, (a, b)) in after
            .output_points()
            .iter()
            .zip(before.output_points())
            .enumerate()
        {
            assert_eq!(*a != b, at == 4, "point {at}");
        }
    }

    #[test]
    fn a_linked_corner_drags_the_corners_on_its_edges() {
        let screen = screen();
        let go = |linked: bool| {
            let transform = serde_json::from_value(json!({
                "targets": [{"kind": "sliceOutput", "id": "slice", "points": [2], "linked": linked}],
                "gesture": {"kind": "move", "from": {"x": 1.0, "y": 1.0}, "to": {"x": 0.9, "y": 0.8}},
                "viewport": {"width": 100, "height": 100},
            }))
            .unwrap();
            let MappingGeometryEdit::SliceOutput { points, .. } =
                preview_mapping_transform(&screen, &transform)
                    .unwrap()
                    .edits
                    .remove(0)
            else {
                unreachable!()
            };
            points
        };
        let free = go(false);
        assert_eq!(free[3], FULL_CORNERS[3]);
        assert_eq!(free[1], FULL_CORNERS[1]);
        let linked = go(true);
        assert!((linked[3].y - 0.8).abs() < 1e-5 && linked[3].x == 0.0);
        assert!((linked[1].x - 0.9).abs() < 1e-5 && linked[1].y == 0.0);
        assert_eq!(linked[0], FULL_CORNERS[0]);
        assert_eq!(linked[2], free[2]);
    }

    #[test]
    fn the_points_of_a_shape_move_on_either_stage_and_drag_no_neighbour() {
        let mut screen = screen();
        let size = Size {
            width: 100.0,
            height: 100.0,
        };
        screen.slices[0].set_shape(MaskShape::Diamond, size);
        let before = screen.slices[0].clone();
        for kind in ["sliceInput", "sliceOutput"] {
            let transform = serde_json::from_value(json!({
                "targets": [{"kind": kind, "id": "slice", "points": [0], "linked": true}],
                "gesture": {"kind": "move", "from": {"x": 0.5, "y": 0.0}, "to": {"x": 0.6, "y": 0.1}},
                "viewport": {"width": 100, "height": 100},
            }))
            .unwrap();
            apply_mapping_transform(&mut screen, &transform).unwrap();
        }
        let after = &screen.slices[0];
        for (was, is) in [
            (before.input_points(1.0), after.input_points(1.0)),
            (before.output_points(), after.output_points()),
        ] {
            assert!((is[0].x - 0.6).abs() < 1e-4 && (is[0].y - 0.1).abs() < 1e-4);
            for (a, b) in was.iter().zip(&is).skip(1) {
                assert!((a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
            }
        }
        // The rectangle of the part is the box round the shape.
        assert!((after.input.y - 0.1).abs() < 1e-4 && (after.input.height - 0.9).abs() < 1e-4);
    }

    #[test]
    fn a_stale_vertex_rejects_the_entire_selection() {
        let mut screen = screen();
        let original = screen.clone();
        let transform = serde_json::from_value(json!({
            "targets": [
                {"kind": "sliceOutput", "id": "slice"},
                {"kind": "mask", "id": "mask", "points": [4]}
            ],
            "gesture": {"kind": "move", "from": {"x": 0.0, "y": 0.0}, "to": {"x": 0.1, "y": 0.1}},
            "viewport": {"width": 100, "height": 100}
        }))
        .unwrap();
        assert!(apply_mapping_transform(&mut screen, &transform).is_err());
        assert_eq!(screen, original);
    }

    #[test]
    fn input_rectangles_scale_together_and_stay_within_reach() {
        let mut screen = screen();
        let input = Rect {
            x: 0.25,
            y: 0.25,
            width: 0.25,
            height: 0.25,
        };
        screen.slices[0].input = input;
        let mut other = screen.slices[0].clone();
        other.id = "other".into();
        other.input.x = 0.5;
        screen.slices.push(other);
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceInput", "id": "slice"}, {"kind": "sliceInput", "id": "other"}],
            "gesture": {
                "kind": "scale", "from": {"x": 0.75, "y": 0.25}, "to": {"x": 3.25, "y": 0.25},
                "anchor": {"x": 0.25, "y": 0.25}
            },
            "viewport": {"width": 100, "height": 100}
        })).unwrap();
        apply_mapping_transform(&mut screen, &transform).unwrap();
        assert_eq!(
            screen.slices[0].input,
            Rect {
                width: 0.875,
                ..input
            }
        );
        assert_eq!(
            screen.slices[1].input,
            Rect {
                x: 1.125,
                width: 0.875,
                ..input
            }
        );
    }

    #[test]
    fn rotation_snaps_the_vertex_without_changing_its_pixel_radius() {
        let mut screen = screen();
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "mask", "id": "mask", "points": [0]}],
            "gesture": {
                "kind": "rotate", "from": {"x": 0.4, "y": 0.4}, "to": {"x": 0.553, "y": 0.306},
                "anchor": {"x": 0.5, "y": 0.5}
            },
            "viewport": {"width": 200, "height": 100},
            "snap": {"grid": {"x": 0.55, "y": 0.0}, "tolerance": 3}
        }))
        .unwrap();
        let preview = preview_mapping_transform(&screen, &transform).unwrap();
        assert_eq!(preview.guides[0].axis, 'x');
        apply_mapping_transform(&mut screen, &transform).unwrap();
        let point = screen.masks[0].points[0];
        assert!((point.x - 0.55).abs() < 0.0001);
        let radius = |point: Point| ((point.x - 0.5) * 200.0).hypot((point.y - 0.5) * 100.0);
        assert!((radius(point) - radius(Point { x: 0.4, y: 0.4 })).abs() < 0.0001);
    }

    #[test]
    fn rotating_a_slice_snaps_its_edge_to_a_step_of_fifteen_degrees() {
        let mut screen = screen();
        screen.slices[0].corners = [
            Point { x: 0.4, y: 0.4 },
            Point { x: 0.6, y: 0.4 },
            Point { x: 0.6, y: 0.6 },
            Point { x: 0.4, y: 0.6 },
        ];
        let target = json!([{"kind": "sliceOutput", "id": "slice", "points": [0, 1, 2, 3]}]);
        // The pointer turns the slice 14.2 degrees about its centre, at 100 x 100 pixels.
        let turned = 14.2_f64.to_radians();
        let to = json!({"x": 0.5 + 0.1 * turned.cos(), "y": 0.5 + 0.1 * turned.sin()});
        let edge = |snap: Option<f64>| {
            let mut screen = screen.clone();
            let transform = serde_json::from_value(json!({
                "targets": target,
                "gesture": {"kind": "rotate", "from": {"x": 0.6, "y": 0.5}, "to": to,
                            "anchor": {"x": 0.5, "y": 0.5}},
                "viewport": {"width": 100, "height": 100},
                "snap": snap.map(|tolerance| json!({"tolerance": tolerance})),
            }))
            .unwrap();
            apply_mapping_transform(&mut screen, &transform).unwrap();
            let [a, b, ..] = screen.slices[0].corners;
            f64::from(b.y - a.y)
                .atan2(f64::from(b.x - a.x))
                .to_degrees()
        };
        assert!((edge(None) - 14.2).abs() < 0.01);
        assert!((edge(Some(4.0)) - 15.0).abs() < 0.01);
        assert!((edge(Some(0.1)) - 14.2).abs() < 0.01);
    }

    #[test]
    fn an_input_rectangle_can_be_rotated_moved_and_scaled_and_stays_a_rectangle() {
        let mut screen = screen();
        let run = |screen: &mut VideoScreen, gesture: serde_json::Value| {
            let transform = serde_json::from_value(json!({
                "targets": [{"kind": "sliceInput", "id": "slice"}],
                "gesture": gesture,
                "viewport": {"width": 200, "height": 100},
                "snap": null,
            }))
            .unwrap();
            apply_mapping_transform(screen, &transform).unwrap();
        };
        screen.slices[0].input = Rect {
            x: 0.25,
            y: 0.25,
            width: 0.5,
            height: 0.5,
        };
        // A quarter turn about the middle: 0.5 x 0.5 of a 200 x 100 picture is 100 x 50 pixels, then 50 x 100.
        run(
            &mut screen,
            json!({"kind": "rotate", "from": {"x": 0.75, "y": 0.5}, "to": {"x": 0.5, "y": 0.75},
                   "anchor": {"x": 0.5, "y": 0.5}}),
        );
        let slice = &screen.slices[0];
        assert!((slice.rotation - 90.0).abs() < 0.01, "{}", slice.rotation);
        assert!((slice.input.width - 0.5).abs() < 1e-3 && (slice.input.height - 0.5).abs() < 1e-3);
        assert!(validate(&screen.slices).is_ok());
        // Moving it keeps the turn.
        run(
            &mut screen,
            json!({"kind": "move", "from": {"x": 0.0, "y": 0.0}, "to": {"x": 0.1, "y": 0.0}}),
        );
        let slice = &screen.slices[0];
        assert!((slice.rotation - 90.0).abs() < 0.01);
        assert!((slice.input.x + slice.input.width / 2.0 - 0.6).abs() < 1e-3);
        // It can hang off the picture, as far as its upright rectangle is within reach.
        let mut pushed = screen.clone();
        run(
            &mut pushed,
            json!({"kind": "move", "from": {"x": 0.0, "y": 0.0}, "to": {"x": 3.0, "y": 0.0}}),
        );
        let r = pushed.slices[0].input;
        assert!((r.x + r.width - 2.0).abs() < 1e-3, "{r:?}");
        assert!(validate(&pushed.slices).is_ok());
        // Turning it back to upright goes back to the plain rectangle.
        run(
            &mut screen,
            json!({"kind": "rotate", "from": {"x": 0.6, "y": 0.75}, "to": {"x": 0.85, "y": 0.5},
                   "anchor": {"x": 0.6, "y": 0.5}}),
        );
        assert!(
            screen.slices[0].rotation.abs() < 0.01,
            "{}",
            screen.slices[0].rotation
        );
    }

    #[test]
    fn moving_a_vertex_can_snap_onto_an_inclined_mask_edge() {
        let mut screen = screen();
        let from = Point { x: 0.2, y: 0.2 };
        let to = Point { x: 0.9, y: 0.4 };
        screen.masks[0].points = vec![from, to, Point { x: 0.3, y: 0.8 }];
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceOutput", "id": "slice", "points": [0]}],
            "gesture": {"kind": "move", "from": {"x": 0.0, "y": 0.0}, "to": {"x": 0.74, "y": 0.36}},
            "viewport": {"width": 200, "height": 100},
            "snap": {"geometry": true, "tolerance": 3}
        }))
        .unwrap();
        let preview = preview_mapping_transform(&screen, &transform).unwrap();
        assert_eq!(preview.segments, [Segment { from, to }]);
        apply_mapping_transform(&mut screen, &transform).unwrap();
        let point = difference(screen.slices[0].corners[0], from);
        let edge = difference(to, from);
        assert!((point.x * edge.y - point.y * edge.x).abs() < 0.0001);
    }

    #[test]
    fn rotating_a_vertex_can_snap_onto_an_inclined_mask_edge() {
        let mut screen = screen();
        let from = Point { x: 0.2, y: 0.2 };
        let to = Point { x: 0.9, y: 0.4 };
        screen.masks[0].points = vec![from, to, Point { x: 0.3, y: 0.8 }];
        screen.slices[0].corners[0] = Point { x: 0.7, y: 0.35 };
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceOutput", "id": "slice", "points": [0]}],
            "gesture": {
                "kind": "rotate", "from": {"x": 0.7, "y": 0.35}, "to": {"x": 0.7, "y": 0.3575},
                "anchor": {"x": 0.5, "y": 0.35}
            },
            "viewport": {"width": 200, "height": 100},
            "snap": {"geometry": true, "tolerance": 3}
        }))
        .unwrap();
        let preview = preview_mapping_transform(&screen, &transform).unwrap();
        assert_eq!(preview.segments, [Segment { from, to }]);
        apply_mapping_transform(&mut screen, &transform).unwrap();
        let point = difference(screen.slices[0].corners[0], from);
        let edge = difference(to, from);
        assert!((point.x * edge.y - point.y * edge.x).abs() < 0.0001);
    }

    /// A rectangle of 80 x 40 pixels in the middle of a screen of 200 x 100, turned `degrees`.
    fn turned_screen(degrees: f32) -> VideoScreen {
        let mut screen = screen();
        let upright = Rect {
            x: 0.3,
            y: 0.3,
            width: 0.4,
            height: 0.4,
        };
        screen.slices[0].corners = upright.turned_corners(degrees, 2.0);
        screen
    }

    fn drag(screen: &mut VideoScreen, points: Option<Vec<usize>>, gesture: serde_json::Value) {
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceOutput", "id": "slice", "points": points, "linked": true}],
            "gesture": gesture,
            "viewport": {"width": 200, "height": 100},
        }))
        .unwrap();
        apply_mapping_transform(screen, &transform).unwrap();
    }

    /// The width, the height and the turn in degrees of the slice, which must be a rectangle.
    fn measured(screen: &VideoScreen) -> [f32; 3] {
        let corners = screen.slices[0].corners;
        let side = |from: Point, to: Point| {
            let d = difference(to, from);
            (d.x * 200.0).hypot(d.y * 100.0)
        };
        let [a, b, c, d] = corners;
        assert!((side(a, b) - side(d, c)).abs() < 0.01, "{corners:?}");
        assert!((side(b, c) - side(a, d)).abs() < 0.01, "{corners:?}");
        assert!(
            (side(a, c) - side(b, d)).abs() < 0.01,
            "it leans: {corners:?}"
        );
        let turn = turn_of(&corners, 2.0).to_degrees() as f32;
        [side(a, b), side(a, d), turn]
    }

    fn assert_near(is: [f32; 3], should: [f32; 3]) {
        let near = is.iter().zip(should).all(|(a, b)| (a - b).abs() < 0.02);
        assert!(near, "{is:?} is not {should:?}");
    }

    #[test]
    fn scaling_a_turned_slice_keeps_it_a_rectangle() {
        for degrees in [30.0, 90.0, 130.0, -45.0] {
            let screen = turned_screen(degrees);
            let [a, b, c, d] = screen.slices[0].corners;
            // The corner goes along the diagonal: both sides grow by half.
            let mut both = screen.clone();
            let to = json!({"x": a.x + (c.x - a.x) * 1.5, "y": a.y + (c.y - a.y) * 1.5});
            drag(
                &mut both,
                None,
                json!({"kind": "scale", "from": c, "to": to, "anchor": a}),
            );
            assert_near(measured(&both), [120.0, 60.0, degrees]);
            // The middle of a side changes one of them, wherever the pointer strays to across it.
            let middle = |p: Point, q: Point| center(&[p, q]);
            let (from, anchor) = (middle(b, c), middle(a, d));
            let along = difference(from, anchor);
            let across = difference(d, a);
            let to = translated(from, translated(along, across));
            let mut one = screen.clone();
            drag(
                &mut one,
                None,
                json!({"kind": "scale", "from": from, "to": to, "anchor": anchor}),
            );
            assert_near(measured(&one), [160.0, 40.0, degrees]);
        }
    }

    #[test]
    fn a_linked_corner_of_a_turned_slice_keeps_it_a_rectangle() {
        for degrees in [30.0, 90.0, 180.0, -100.0] {
            for corner in 0..4 {
                let mut screen = turned_screen(degrees);
                let before = screen.slices[0].corners;
                let (from, stays) = (before[corner], before[(corner + 2) % 4]);
                let out = difference(from, stays);
                let to = translated(
                    from,
                    Point {
                        x: out.x * 0.25,
                        y: out.y * 0.25,
                    },
                );
                drag(
                    &mut screen,
                    Some(vec![corner]),
                    json!({"kind": "move", "from": from, "to": to}),
                );
                assert_near(measured(&screen), [100.0, 50.0, degrees]);
                let after = screen.slices[0].corners[(corner + 2) % 4];
                assert!((after.x - stays.x).hypot(after.y - stays.y) < 1e-4);
            }
        }
    }

    #[test]
    fn turning_a_warped_slice_again_and_again_leaves_it_in_its_place() {
        let mut screen = turned_screen(0.0);
        screen.slices[0].corners[2] = Point { x: 0.9, y: 0.95 };
        let before = screen.slices[0].corners;
        let middle = average(&before);
        let to = Point {
            x: middle.x,
            y: middle.y + 0.2,
        };
        let from = Point {
            x: middle.x + 0.1,
            y: middle.y,
        };
        for _ in 0..4 {
            drag(
                &mut screen,
                None,
                json!({"kind": "rotate", "from": from, "to": to}),
            );
        }
        for (a, b) in screen.slices[0].corners.iter().zip(before) {
            assert!((a.x - b.x).hypot(a.y - b.y) < 1e-4, "{a:?} {b:?}");
        }
    }

    /// Every gesture on turned rectangles, on their own and in a group, in both stages: they stay rectangles inside the
    /// picture, and only a rotation changes their turn.
    #[test]
    fn no_gesture_bends_a_turned_rectangle() {
        const VIEW: Size = Size {
            width: 160.0,
            height: 90.0,
        };
        let aspect = VIEW.width / VIEW.height;
        let place = |x: f32, y: f32| Rect {
            x,
            y,
            width: 0.2,
            height: 0.2,
        };
        let pull = [-2.5, -0.3, -0.06, 0.06, 0.3, 0.9];
        let mut checked = 0;
        for kind in ["sliceInput", "sliceOutput"] {
            for degrees in [-170.0_f32, -90.0, -37.0, 12.0, 45.0, 90.0, 141.0] {
                let mut start = screen();
                let second = start.slices[0].clone();
                start.slices.push(second);
                for (slice, (id, x, turn)) in start
                    .slices
                    .iter_mut()
                    .zip([("one", 0.15, degrees), ("two", 0.6, degrees / 2.0)])
                {
                    slice.id = id.into();
                    slice.input = place(x, 0.4);
                    slice.rotation = turn;
                    slice.corners = slice.input.turned_corners(turn, aspect);
                }
                let input = kind == "sliceInput";
                let shape = |slice: &Slice| {
                    if input {
                        (input_corners(slice, VIEW), slice.rotation)
                    } else {
                        let turn = turn_of(&slice.corners, aspect).to_degrees() as f32;
                        (slice.corners, turn)
                    }
                };
                for ids in [&["one"][..], &["one", "two"][..]] {
                    for name in ["move", "scale", "rotate"] {
                        for (dx, dy) in pull.iter().flat_map(|x| pull.map(|y| (*x, y))) {
                            let from = Point { x: 0.4, y: 0.62 };
                            let to = translated(from, Point { x: dx, y: dy });
                            let targets: Vec<_> = ids
                                .iter()
                                .map(|id| json!({"kind": kind, "id": id}))
                                .collect();
                            let transform = serde_json::from_value(json!({
                                "targets": targets,
                                "gesture": {"kind": name, "from": from, "to": to},
                                "viewport": {"width": VIEW.width, "height": VIEW.height},
                                // Every other drag snaps.
                                "snap": (checked % 4 == 0).then(|| json!({
                                    "grid": {"x": 0.05, "y": 0.1}, "geometry": true, "tolerance": 8,
                                })),
                            }))
                            .unwrap();
                            let mut after = start.clone();
                            apply_mapping_transform(&mut after, &transform).unwrap();
                            validate(&after.slices).unwrap();
                            let what = format!("{kind} {name} {ids:?} {degrees} {dx} {dy}");
                            for (old, new) in start.slices.iter().zip(&after.slices) {
                                let ((was, turn), (is, now)) = (shape(old), shape(new));
                                let side = |p: [Point; 4], a: usize, b: usize| {
                                    let d = difference(p[b], p[a]);
                                    (d.x * VIEW.width).hypot(d.y * VIEW.height)
                                };
                                let near = |a: f32, b: f32| (a - b).abs() < 0.05;
                                assert!(near(side(is, 0, 2), side(is, 1, 3)), "{what}: leans");
                                if name != "scale" {
                                    assert!(near(side(is, 0, 1), side(was, 0, 1)), "{what}: width");
                                    assert!(
                                        near(side(is, 1, 2), side(was, 1, 2)),
                                        "{what}: height"
                                    );
                                }
                                // Too thin a rectangle has no direction to measure on the output.
                                let thin = side(is, 0, 1).min(side(is, 1, 2)) < 3.0;
                                if name != "rotate" && (input || !thin) {
                                    let off = (now - turn + 180.0).rem_euclid(360.0) - 180.0;
                                    assert!(off.abs() < 0.2, "{what}: turned {off}");
                                }
                                if input {
                                    assert!(
                                        is.iter().all(|p| (-1.001..=2.001).contains(&p.x)
                                            && (-1.001..=2.001).contains(&p.y)),
                                        "{what}: too far {is:?}"
                                    );
                                }
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 2 * 7 * 2 * 3 * 36 * 2);
    }

    #[test]
    fn a_handle_of_a_turned_input_follows_the_pointer() {
        let mut screen = screen();
        screen.slices[0].input = Rect {
            x: 0.4,
            y: 0.4,
            width: 0.2,
            height: 0.2,
        };
        screen.slices[0].rotation = 30.0;
        let viewport = Size {
            width: 200.0,
            height: 100.0,
        };
        let [a, _, c, _] = input_corners(&screen.slices[0], viewport);
        let to = translated(c, Point { x: 0.05, y: 0.1 });
        let transform = serde_json::from_value(json!({
            "targets": [{"kind": "sliceInput", "id": "slice"}],
            "gesture": {"kind": "scale", "from": c, "to": to, "anchor": a},
            "viewport": {"width": 200, "height": 100},
        }))
        .unwrap();
        apply_mapping_transform(&mut screen, &transform).unwrap();
        assert!((screen.slices[0].rotation - 30.0).abs() < 0.01);
        let [still, _, moved, _] = input_corners(&screen.slices[0], viewport);
        for (is, should) in [(still, a), (moved, to)] {
            let off = difference(is, should);
            assert!(off.x.hypot(off.y) < 1e-4, "{is:?} {should:?}");
        }
    }
}
