//! What the middle of the Advanced Output draws, in fractions of the picture (0 to 1 from the top left), and what a
//! press on it lands on: the shapes of a screen, the handles of what is picked, the box round the picked shapes, the
//! guides of a snap and the grid.

use std::borrow::Cow;

use xhape_project::mapping::{FULL_CORNERS, Point, Rect, Slice, VideoScreen, turn_of};

use super::gesture::{Draft, Guide, Segment};
use super::select::{Kind, Selection, Surface};
use super::tools::{Mode, Stage, Tools};

/// The sides of the handles, in pixels: a square is centred on its point, as a ring (rotate) is, which takes hold
/// between its inner and its outer radius so that a corner inside it stays a corner.
const SCALE_SIDE: f32 = 10.0;
const CORNER_SIDE: f32 = 10.0;
const POINT_SIDE: f32 = 8.0;
const RING_OUTER: f32 = 12.0;
const RING_INNER: f32 = 6.5;

/// A slice on the picture, as the rectangle or the free-form shape it takes (the input stage).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub id: String,
    pub name: String,
    pub rect: Rect,
    /// Degrees it is turned clockwise about its middle (in pixels).
    pub rotation: f32,
    /// Its edge; not the rectangle's when it is `shaped`.
    pub outline: Vec<Point>,
    pub shaped: bool,
    pub selected: bool,
    pub hidden: bool,
    /// It lights LEDs, so they can be shown over it.
    pub leds: bool,
}

/// A slice's corners or a mask's points on a screen (the output stage).
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub surface: Surface,
    pub name: String,
    pub points: Vec<Point>,
    /// What is drawn and picked: the points, or the curve through them of a smooth mask.
    pub outline: Vec<Point>,
    /// The lines between the cells of a slice's mesh.
    pub lines: Vec<Vec<Point>>,
    pub selected: bool,
    pub hidden: bool,
    pub invert: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// A corner (0 to 3, from the top left clockwise) or the middle of an edge (4 to 7, top, right, bottom, left) of
    /// the box round what is picked.
    Scale(usize),
    /// The ring round a corner of the box (0 to 3), which turns what is picked about its middle.
    Rotate(usize),
    /// A corner or a point of the slice that is alone, or a point of the mask that is.
    Point(usize),
}

/// A handle: its place, which it is drawn centred on, and its side (a ring's, its diameter) in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grip {
    pub handle: Handle,
    pub at: Point,
    pub side: f32,
    pub selected: bool,
    /// The first corner of a slice, which is drawn filled.
    pub first: bool,
    pub mask: bool,
    /// The lines curve through it.
    pub curved: bool,
}

/// The middle of what is picked, with its name when it has one to show there.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub at: Point,
    pub name: String,
}

/// What a press lands on.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Nothing,
    Surface(Surface),
    /// A point of the surface that is alone.
    Point(Surface, usize),
    /// A scale handle or the rotate one, with where it takes hold and the point that stays (a rotation has none).
    Grip(Handle, Point, Option<Point>),
}

#[derive(Debug, Clone, Default)]
pub struct Canvas {
    pub blocks: Vec<Block>,
    pub shapes: Vec<Shape>,
    pub grips: Vec<Grip>,
    pub marks: Vec<Mark>,
    /// The box round what is picked, clockwise from its top left; turned with a slice or a mask that is a turned
    /// rectangle.
    pub frame: Option<[Point; 4]>,
    pub guides: Vec<Guide>,
    pub segments: Vec<Segment>,
    /// A grid cell, as fractions of the picture, when the grid is on.
    pub grid: Option<(f32, f32)>,
}

/// The box round points, when there are two or more.
pub fn visible_bounds(points: &[Point]) -> Option<Rect> {
    if points.len() < 2 {
        return None;
    }
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in points {
        left = left.min(p.x);
        right = right.max(p.x);
        top = top.min(p.y);
        bottom = bottom.max(p.y);
    }
    Some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// The box round points, turned by `turn` radians in a picture `aspect` times as wide as it is high.
fn frame(points: &[Point], turn: f64, aspect: f32) -> Option<[Point; 4]> {
    let spin = |p: Point, angle: f64| {
        if angle == 0.0 {
            return p;
        }
        let (sin, cos) = angle.sin_cos();
        let aspect = f64::from(aspect);
        let (x, y) = (f64::from(p.x) * aspect, f64::from(p.y));
        Point {
            x: ((x * cos - y * sin) / aspect) as f32,
            y: (x * sin + y * cos) as f32,
        }
    };
    let upright: Vec<Point> = points.iter().map(|p| spin(*p, -turn)).collect();
    let b = visible_bounds(&upright)?;
    Some(FULL_CORNERS.map(|p| {
        let corner = Point {
            x: b.x + p.x * b.width,
            y: b.y + p.y * b.height,
        };
        spin(corner, turn)
    }))
}

/// The point of a box at these fractions of its top and left sides.
fn place([origin, right, _, down]: [Point; 4], (fx, fy): (f32, f32)) -> Point {
    Point {
        x: origin.x + fx * (right.x - origin.x) + fy * (down.x - origin.x),
        y: origin.y + fx * (right.y - origin.y) + fy * (down.y - origin.y),
    }
}

/// Whether `p` is inside the polygon `points` (even-odd).
pub fn in_polygon(points: &[Point], p: Point) -> bool {
    let mut inside = false;
    let mut before = match points.last() {
        Some(last) => *last,
        None => return false,
    };
    for &now in points {
        if (now.y > p.y) != (before.y > p.y)
            && p.x < (before.x - now.x) * (p.y - now.y) / (before.y - now.y) + now.x
        {
            inside = !inside;
        }
        before = now;
    }
    inside
}

/// Where the handles of the box lie, as fractions of it: the corners, then the middles of the edges.
const BOX_PLACES: [(f32, f32); 8] = [
    (0.0, 0.0),
    (1.0, 0.0),
    (1.0, 1.0),
    (0.0, 1.0),
    (0.5, 0.0),
    (1.0, 0.5),
    (0.5, 1.0),
    (0.0, 0.5),
];

/// The middle of some points.
fn middle(points: &[Point]) -> Option<Point> {
    let n = points.len() as f32;
    (n > 0.0).then(|| Point {
        x: points.iter().map(|p| p.x).sum::<f32>() / n,
        y: points.iter().map(|p| p.y).sum::<f32>() / n,
    })
}

impl Canvas {
    /// The canvas of `screen` for the stage, with the shapes where the draft has them. `size` is the picture's
    /// size in pixels, which the grid is counted in.
    pub fn of(
        screen: &VideoScreen,
        stage: Stage,
        selection: &Selection,
        tools: &Tools,
        mode: Mode,
        size: (f32, f32),
        draft: Option<&Draft>,
    ) -> Self {
        let screen: Cow<'_, VideoScreen> = match draft {
            Some(draft) => Cow::Owned(draft.applied(screen)),
            None => Cow::Borrowed(screen),
        };
        let on = |surface: &Surface| selection.has(surface);
        let mut canvas = Self {
            grid: tools.grid.then_some((
                tools.grid_width as f32 / size.0,
                tools.grid_height as f32 / size.1,
            )),
            ..Self::default()
        };
        if let Some(draft) = draft.filter(|_| tools.guides) {
            canvas.guides.clone_from(&draft.guides);
            canvas.segments.clone_from(&draft.segments);
        }
        let single = selection.single();
        let aspect = size.0 / size.1.max(1.0);
        let mut turn = 0.0;
        let mut bounds: Vec<Point> = Vec::new();
        if stage == Stage::Input {
            for slice in &screen.slices {
                let selected = on(&Surface::slice(&slice.id));
                let points = slice.input_points(aspect);
                if selected && selection.surfaces.len() == 1 {
                    canvas.point_grips(&points, slice, selection);
                }
                if selected {
                    let r = slice.input;
                    canvas.marks.push(Mark {
                        at: Point {
                            x: r.x + r.width / 2.0,
                            y: r.y + r.height / 2.0,
                        },
                        name: String::new(),
                    });
                    let some = selection.points.len();
                    if (1..points.len()).contains(&some) {
                        bounds.extend(selection.points.iter().filter_map(|at| points.get(*at)));
                    } else {
                        // One turned slice has a turned box; several have an upright one.
                        if selection.surfaces.len() == 1 {
                            turn = f64::from(slice.rotation).to_radians();
                        }
                        bounds.extend(r.turned_corners(slice.rotation, aspect));
                    }
                }
                canvas.blocks.push(Block {
                    id: slice.id.clone(),
                    name: slice.name.clone(),
                    rect: slice.input,
                    rotation: slice.rotation,
                    outline: slice.input_outline(aspect),
                    shaped: slice.shape.is_some(),
                    selected,
                    hidden: slice.hidden,
                    leds: slice.pixels.is_some() && !slice.hidden,
                });
            }
            // A selected one is above the others.
            canvas.blocks.sort_by_key(|b| b.selected);
        } else {
            for slice in &screen.slices {
                canvas.shapes.push(Shape {
                    surface: Surface::slice(&slice.id),
                    name: slice.name.clone(),
                    points: slice.output_points(),
                    outline: slice.output_outline(),
                    lines: slice
                        .mesh
                        .as_ref()
                        .map_or_else(Vec::new, |mesh| mesh.inner_lines()),
                    selected: on(&Surface::slice(&slice.id)),
                    hidden: slice.hidden,
                    invert: false,
                });
            }
            for mask in &screen.masks {
                canvas.shapes.push(Shape {
                    surface: Surface::mask(&mask.id),
                    name: mask.name.clone(),
                    points: mask.points.clone(),
                    outline: mask.outline(),
                    lines: Vec::new(),
                    selected: on(&Surface::mask(&mask.id)),
                    hidden: mask.hidden,
                    invert: mask.invert,
                });
            }
            let alone = single.and_then(|s| canvas.shapes.iter().find(|shape| shape.surface == *s));
            // Some of its points have no turn of their own.
            let whole = |shape: &Shape| {
                selection.points.is_empty() || selection.points.len() == shape.points.len()
            };
            if let Some(shape) = alone.filter(|shape| whole(shape)) {
                turn = match screen.slices.iter().find(|s| *shape.surface.id == s.id) {
                    Some(slice) if shape.surface.kind == Kind::Slice && slice.shape.is_none() => {
                        turn_of(&slice.corners, aspect)
                    }
                    _ => turn_of(&shape.points, aspect),
                };
            }
            bounds = match alone {
                Some(shape) if !whole(shape) => shape
                    .points
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| selection.points.contains(index))
                    .map(|(_, p)| *p)
                    .collect(),
                _ => canvas
                    .shapes
                    .iter()
                    .filter(|shape| shape.selected)
                    .flat_map(|shape| shape.points.iter().copied())
                    .collect(),
            };
            let (points, kind) = match alone {
                Some(shape) => (shape.points.clone(), shape.surface.kind),
                None => (Vec::new(), Kind::Mask),
            };
            match screen
                .slices
                .iter()
                .find(|s| single.is_some_and(|one| one.id == s.id))
            {
                Some(slice) if kind == Kind::Slice => canvas.point_grips(&points, slice, selection),
                _ => {
                    let grips = points.iter().enumerate().map(|(index, &at)| Grip {
                        handle: Handle::Point(index),
                        at,
                        side: POINT_SIDE,
                        selected: selection.points.contains(&index),
                        first: false,
                        mask: true,
                        curved: false,
                    });
                    canvas.grips.extend(grips);
                }
            }
        }
        for shape in canvas.shapes.iter().filter(|shape| shape.selected) {
            if let Some(at) = middle(&shape.points) {
                canvas.marks.push(Mark {
                    at,
                    name: shape.name.clone(),
                });
            }
        }
        canvas.frame = frame(&bounds, turn, aspect);
        if let Some(frame) = canvas.frame {
            let grip = |handle, at, side| Grip {
                handle,
                at,
                side,
                selected: false,
                first: false,
                mask: false,
                curved: false,
            };
            // The scale handles are the ones of Scale, and of Move where there are no points to take instead.
            let points = canvas
                .grips
                .iter()
                .any(|g| matches!(g.handle, Handle::Point(_)));
            if mode == Mode::Scale || (mode == Mode::Move && !points) {
                for (index, &fraction) in BOX_PLACES.iter().enumerate() {
                    canvas.grips.push(grip(
                        Handle::Scale(index),
                        place(frame, fraction),
                        SCALE_SIDE,
                    ));
                }
            }
            if mode == Mode::Rotate {
                for (index, &fraction) in BOX_PLACES[..4].iter().enumerate() {
                    canvas.grips.push(grip(
                        Handle::Rotate(index),
                        place(frame, fraction),
                        RING_OUTER * 2.0,
                    ));
                }
            }
        }
        canvas
    }

    /// The handles of the points of `slice`, which are at `points` on the stage.
    fn point_grips(&mut self, points: &[Point], slice: &Slice, selection: &Selection) {
        let curved = |index: usize| {
            let shape = slice.shape.as_ref();
            shape.is_some_and(|shape| shape.points.get(index).is_some_and(|p| p.curved))
        };
        self.grips
            .extend(points.iter().enumerate().map(|(index, &at)| Grip {
                handle: Handle::Point(index),
                at,
                side: CORNER_SIDE,
                selected: selection.points.contains(&index),
                first: index == 0,
                mask: false,
                curved: curved(index),
            }));
    }

    /// What a press at `at` lands on, with the picture drawn `viewport` pixels large: a handle first (the box's
    /// above the points), then the shape on top.
    pub fn hit(&self, at: Point, viewport: (f32, f32)) -> Hit {
        let (px, py) = (at.x * viewport.0, at.y * viewport.1);
        let over = |g: &Grip| {
            let (dx, dy) = (px - g.at.x * viewport.0, py - g.at.y * viewport.1);
            match g.handle {
                Handle::Rotate(_) => (RING_INNER..=g.side / 2.0).contains(&dx.hypot(dy)),
                _ => dx.abs() <= g.side / 2.0 && dy.abs() <= g.side / 2.0,
            }
        };
        // The box's handles are drawn over the points, and a later point over an earlier one.
        let boxed = self
            .grips
            .iter()
            .rev()
            .filter(|g| !matches!(g.handle, Handle::Point(_)));
        for grip in boxed {
            if over(grip) {
                let from = grip.at;
                return match (grip.handle, self.frame) {
                    (Handle::Scale(index), Some(frame)) => {
                        let (fx, fy) = BOX_PLACES[index];
                        Hit::Grip(grip.handle, from, Some(place(frame, (1.0 - fx, 1.0 - fy))))
                    }
                    _ => Hit::Grip(grip.handle, from, None),
                };
            }
        }
        let shape = self.shapes.iter().find(|shape| shape.selected);
        let block = self.blocks.iter().find(|block| block.selected);
        let alone = shape
            .map(|shape| shape.surface.clone())
            .or_else(|| block.map(|block| Surface::slice(&block.id)));
        for grip in self.grips.iter().rev() {
            if let (Handle::Point(index), true, Some(surface)) = (grip.handle, over(grip), &alone) {
                return Hit::Point(surface.clone(), index);
            }
        }
        // The masks are drawn after the slices, so they are above them; the last of each is on top.
        for shape in self.shapes.iter().rev() {
            if in_polygon(&shape.outline, at) {
                return Hit::Surface(shape.surface.clone());
            }
        }
        for block in self.blocks.iter().rev() {
            if in_polygon(&block.outline, at) {
                return Hit::Surface(Surface::slice(&block.id));
            }
        }
        Hit::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::mapping::{Mask, MaskShape, VideoScreen};

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn screen() -> VideoScreen {
        let mut screen = VideoScreen {
            transparent: false,
            id: "main".into(),
            name: "Screen 1".into(),
            display: None,
            fullscreen: None,
            slices: Vec::new(),
            masks: Vec::new(),
            enabled: true,
        };
        let slice: Slice = serde_json::from_value(serde_json::json!({
            "id": "a", "name": "Slice 1",
            "input": { "x": 0.1, "y": 0.1, "width": 0.4, "height": 0.4 },
            "corners": [{"x":0.0,"y":0.0},{"x":0.5,"y":0.0},{"x":0.5,"y":0.5},{"x":0.0,"y":0.5}],
        }))
        .unwrap();
        screen.slices.push(slice);
        screen.masks.push(Mask {
            id: "m".into(),
            name: "Mask 1".into(),
            points: vec![pt(0.4, 0.4), pt(0.9, 0.4), pt(0.9, 0.9), pt(0.4, 0.9)],
            invert: false,
            hidden: false,
            smooth: false,
            spans: Vec::new(),
        });
        screen
    }

    fn of(stage: Stage, selection: &Selection) -> Canvas {
        in_mode(stage, selection, Mode::Move)
    }

    fn in_mode(stage: Stage, selection: &Selection, mode: Mode) -> Canvas {
        Canvas::of(
            &screen(),
            stage,
            selection,
            &Tools::default(),
            mode,
            (1920.0, 1080.0),
            None,
        )
    }

    #[test]
    fn bounds_need_two_points() {
        assert_eq!(visible_bounds(&[pt(0.1, 0.1)]), None);
        let b = visible_bounds(&[pt(0.2, 0.5), pt(0.6, 0.1)]).unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(near(b.x, 0.2) && near(b.y, 0.1) && near(b.width, 0.4) && near(b.height, 0.4));
    }

    #[test]
    fn a_point_is_in_a_polygon_by_even_odd() {
        let square = [pt(0.0, 0.0), pt(1.0, 0.0), pt(1.0, 1.0), pt(0.0, 1.0)];
        assert!(in_polygon(&square, pt(0.5, 0.5)));
        assert!(!in_polygon(&square, pt(1.5, 0.5)));
        assert!(!in_polygon(&[], pt(0.0, 0.0)));
    }

    #[test]
    fn a_press_lands_on_the_slice_rectangle_in_the_input_stage_and_on_nothing_outside() {
        let canvas = of(Stage::Input, &Selection::default());
        assert_eq!(
            canvas.hit(pt(0.3, 0.3), (800.0, 450.0)),
            Hit::Surface(Surface::slice("a"))
        );
        assert_eq!(canvas.hit(pt(0.8, 0.8), (800.0, 450.0)), Hit::Nothing);
    }

    #[test]
    fn a_mask_is_above_the_slice_where_they_overlap() {
        let canvas = of(Stage::Output, &Selection::default());
        assert_eq!(
            canvas.hit(pt(0.45, 0.45), (800.0, 450.0)),
            Hit::Surface(Surface::mask("m"))
        );
        assert_eq!(
            canvas.hit(pt(0.2, 0.2), (800.0, 450.0)),
            Hit::Surface(Surface::slice("a"))
        );
    }

    const VIEW: (f32, f32) = (800.0, 450.0);

    fn alone() -> Selection {
        Selection::default().pick_surface(&Surface::slice("a"), false, false)
    }

    #[test]
    fn a_slice_that_is_alone_has_its_corners_to_grab_centred_on_them() {
        let canvas = of(Stage::Output, &alone());
        // Move mode: the four corners and nothing round the box.
        assert_eq!(canvas.grips.len(), 4);
        // On the second corner, and 4 px off it still (the square is 10 px).
        assert_eq!(
            canvas.hit(pt(0.5, 0.0), VIEW),
            Hit::Point(Surface::slice("a"), 1)
        );
        assert_eq!(
            canvas.hit(pt(0.5 + 4.0 / 800.0, -4.0 / 450.0), VIEW),
            Hit::Point(Surface::slice("a"), 1)
        );
        // 8 px away, inside the slice, is no longer on it.
        assert_eq!(
            canvas.hit(pt(0.5 - 8.0 / 800.0, 4.0 / 450.0), VIEW),
            Hit::Surface(Surface::slice("a"))
        );
        // The body moves.
        assert_eq!(
            canvas.hit(pt(0.25, 0.25), VIEW),
            Hit::Surface(Surface::slice("a"))
        );
        // The middle of the slice is marked with its name.
        assert_eq!(
            canvas.marks,
            vec![Mark {
                at: pt(0.25, 0.25),
                name: "Slice 1".into()
            }]
        );
    }

    #[test]
    fn scale_has_a_square_on_each_corner_and_each_edge_middle() {
        let canvas = in_mode(Stage::Output, &alone(), Mode::Scale);
        assert_eq!(canvas.grips.len(), 4 + 8);
        // On the corner, the point that stays is the opposite one.
        assert_eq!(
            canvas.hit(pt(0.5, 0.0), VIEW),
            Hit::Grip(Handle::Scale(1), pt(0.5, 0.0), Some(pt(0.0, 0.5)))
        );
        // On the middle of the top edge: the bottom edge's middle stays, so only the height changes.
        assert_eq!(
            canvas.hit(pt(0.25, 0.0), VIEW),
            Hit::Grip(Handle::Scale(4), pt(0.25, 0.0), Some(pt(0.25, 0.5)))
        );
        // The middle of the left edge.
        assert_eq!(
            canvas.hit(pt(0.0, 0.25 + 3.0 / 450.0), VIEW),
            Hit::Grip(Handle::Scale(7), pt(0.0, 0.25), Some(pt(0.5, 0.25)))
        );
    }

    #[test]
    fn a_handle_on_the_edge_of_the_picture_reaches_outside_it() {
        let canvas = in_mode(Stage::Output, &alone(), Mode::Scale);
        let hit = canvas.hit(pt(-4.0 / 800.0, -4.0 / 450.0), VIEW);
        assert_eq!(
            hit,
            Hit::Grip(Handle::Scale(0), pt(0.0, 0.0), Some(pt(0.5, 0.5)))
        );
    }

    #[test]
    fn rotate_has_a_ring_round_each_corner_and_the_corner_stays_a_corner() {
        let canvas = in_mode(Stage::Output, &alone(), Mode::Rotate);
        assert_eq!(canvas.grips.len(), 4 + 4);
        // 9 px from the top right corner: on its ring.
        let hit = canvas.hit(pt(0.5 + 9.0 / 800.0, 0.0), VIEW);
        assert_eq!(hit, Hit::Grip(Handle::Rotate(1), pt(0.5, 0.0), None));
        // On the corner itself, inside the ring: the corner.
        assert_eq!(
            canvas.hit(pt(0.5, 0.0), VIEW),
            Hit::Point(Surface::slice("a"), 1)
        );
        // Past the ring, off the slice: nothing to take.
        assert_eq!(canvas.hit(pt(0.5 + 16.0 / 800.0, 0.0), VIEW), Hit::Nothing);
    }

    #[test]
    fn the_input_stage_has_scale_handles_in_move_and_rings_in_rotate() {
        let canvas = of(Stage::Input, &alone());
        assert_eq!(canvas.grips.len(), 8);
        assert!(
            canvas
                .grips
                .iter()
                .all(|g| matches!(g.handle, Handle::Scale(_)))
        );
        assert!(canvas.frame.is_some());
        let canvas = in_mode(Stage::Input, &alone(), Mode::Rotate);
        let rings = canvas
            .grips
            .iter()
            .filter(|g| matches!(g.handle, Handle::Rotate(_)))
            .count();
        assert_eq!(rings, 4, "the input stage rotates too");
        // The rectangle's body, and the diamond at its middle.
        assert_eq!(
            canvas.hit(pt(0.3, 0.3), VIEW),
            Hit::Surface(Surface::slice("a"))
        );
        assert_eq!(canvas.marks.len(), 1);
    }

    #[test]
    fn the_box_of_a_turned_input_is_its_outline() {
        let mut turned = screen();
        turned.slices[0].rotation = 30.0;
        let size = (1920.0, 1080.0);
        let tools = Tools::default();
        let canvas = Canvas::of(
            &turned,
            Stage::Input,
            &alone(),
            &tools,
            Mode::Move,
            size,
            None,
        );
        let corners = turned.slices[0].input.turned_corners(30.0, size.0 / size.1);
        for (a, b) in canvas.frame.unwrap().iter().zip(corners) {
            assert!((a.x - b.x).hypot(a.y - b.y) < 1e-5, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_shape_has_its_points_to_grab_on_both_stages_and_is_taken_by_its_inside() {
        let mut shaped = screen();
        shaped.masks.clear();
        let set = xhape_project::mapping::MappingOp::SetShape {
            id: "a".into(),
            shape: MaskShape::Ellipse,
            size: xhape_project::mapping::Size {
                width: 1920.0,
                height: 1080.0,
            },
        };
        xhape_project::mapping::apply(&mut shaped.slices, set, String::new).unwrap();
        let tools = Tools::default();
        let of = |stage, selection: &Selection| {
            let size = (1920.0, 1080.0);
            Canvas::of(&shaped, stage, selection, &tools, Mode::Move, size, None)
        };
        for (stage, corner, top, middle) in [
            (Stage::Input, pt(0.11, 0.11), pt(0.3, 0.1), pt(0.3, 0.3)),
            (Stage::Output, pt(0.01, 0.01), pt(0.25, 0.0), pt(0.25, 0.25)),
        ] {
            let canvas = of(stage, &alone());
            assert_eq!(canvas.grips.len(), 4);
            assert!(canvas.grips.iter().all(|g| g.curved && !g.mask));
            assert_eq!(canvas.hit(top, VIEW), Hit::Point(Surface::slice("a"), 0));
            assert_eq!(canvas.hit(middle, VIEW), Hit::Surface(Surface::slice("a")));
            assert_eq!(canvas.hit(corner, VIEW), Hit::Nothing);
            let two = Selection {
                points: vec![0, 1],
                ..alone()
            };
            let b = visible_bounds(&of(stage, &two).frame.unwrap()).unwrap();
            assert!(
                (b.width - 0.2).abs() < 0.06 && (b.height - 0.2).abs() < 0.06,
                "{b:?}"
            );
        }
    }

    #[test]
    fn a_group_gets_one_box_and_no_points_to_grab() {
        let both = alone().pick_surface(&Surface::mask("m"), true, false);
        let canvas = of(Stage::Output, &both);
        let b = visible_bounds(&canvas.frame.unwrap()).unwrap();
        assert_eq!((b.x, b.y), (0.0, 0.0));
        assert!((b.width - 0.9).abs() < 1e-6);
        // Several surfaces have no points to grab, so Move shows the box's handles.
        assert_eq!(canvas.grips.len(), 8);
        assert!(
            canvas
                .grips
                .iter()
                .all(|g| !matches!(g.handle, Handle::Point(_)))
        );
    }

    #[test]
    fn picked_points_alone_are_boxed() {
        let selection = Selection::default().pick_point(&Surface::mask("m"), 0, false);
        let selection = selection.pick_point(&Surface::mask("m"), 2, true);
        let canvas = of(Stage::Output, &selection);
        let b = visible_bounds(&canvas.frame.unwrap()).unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(near(b.x, 0.4) && near(b.y, 0.4) && near(b.width, 0.5) && near(b.height, 0.5));
    }
}
