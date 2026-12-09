//! What the middle of the Advanced Output draws, in fractions of the picture (0 to 1 from the top left), and what a
//! press on it lands on: the shapes of a screen, the handles of what is picked, the box round the picked shapes, the
//! guides of a snap and the grid.

use std::borrow::Cow;

use xhape_project::mapping::{Point, Rect, VideoScreen};

use super::gesture::{Draft, Guide, Segment};
use super::select::{Kind, Selection, Surface};
use super::tools::{Stage, Tools};

/// How far a scale handle sits from the corner of the box, and its side, in pixels.
const SCALE_SIDE: f32 = 10.0;
/// The rotate handle: its side and how far above the box its top is.
const ROTATE_SIDE: f32 = 10.0;
const ROTATE_RISE: f32 = 20.0;
/// The handles of a corner of a slice and of a point of a mask.
const CORNER_SIDE: f32 = 12.0;
const POINT_SIDE: f32 = 10.0;

/// A slice on the picture, as the rectangle it takes (the input stage).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub id: String,
    pub name: String,
    pub rect: Rect,
    pub selected: bool,
    pub hidden: bool,
}

/// A slice's corners or a mask's points on a screen (the output stage).
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub surface: Surface,
    pub points: Vec<Point>,
    pub selected: bool,
    pub hidden: bool,
    pub invert: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// A corner of the box round what is picked, from the top left clockwise.
    Scale(usize),
    Rotate,
    /// A corner of the slice that is alone, or a point of the mask that is.
    Point(usize),
}

/// A handle: its place, and the box it is drawn in, which is a number of pixels away from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grip {
    pub handle: Handle,
    pub at: Point,
    /// The top left of the box from `at`, and its side, in pixels.
    pub dx: f32,
    pub dy: f32,
    pub side: f32,
    pub selected: bool,
    /// The first corner of a slice, which is drawn filled.
    pub first: bool,
    pub mask: bool,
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
    pub bounds: Option<Rect>,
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

fn in_rect(rect: Rect, p: Point) -> bool {
    p.x >= rect.x && p.x <= rect.x + rect.width && p.y >= rect.y && p.y <= rect.y + rect.height
}

const BOX_CORNERS: [(f32, f32); 4] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

impl Canvas {
    /// The canvas of `screen` for the stage, with the shapes where the draft has them. `size` is the picture's
    /// size in pixels, which the grid is counted in.
    pub fn of(
        screen: &VideoScreen,
        stage: Stage,
        selection: &Selection,
        tools: &Tools,
        size: (f32, f32),
        draft: Option<&Draft>,
    ) -> Self {
        let screen: Cow<'_, VideoScreen> = match draft {
            Some(draft) => Cow::Owned(draft.applied(screen)),
            None => Cow::Borrowed(screen),
        };
        let on = |surface: &Surface| selection.has(surface);
        let mut canvas = Self {
            grid: tools.grid.then(|| {
                (
                    tools.grid_width as f32 / size.0,
                    tools.grid_height as f32 / size.1,
                )
            }),
            ..Self::default()
        };
        if let Some(draft) = draft.filter(|_| tools.guides) {
            canvas.guides.clone_from(&draft.guides);
            canvas.segments.clone_from(&draft.segments);
        }
        let single = selection.single();
        let mut bounds: Vec<Point> = Vec::new();
        if stage == Stage::Input {
            for slice in &screen.slices {
                let selected = on(&Surface::slice(&slice.id));
                if selected {
                    let r = slice.input;
                    bounds.push(Point { x: r.x, y: r.y });
                    bounds.push(Point {
                        x: r.x + r.width,
                        y: r.y + r.height,
                    });
                }
                canvas.blocks.push(Block {
                    id: slice.id.clone(),
                    name: slice.name.clone(),
                    rect: slice.input,
                    selected,
                    hidden: slice.hidden,
                });
            }
            // A selected one is above the others.
            canvas.blocks.sort_by_key(|b| b.selected);
        } else {
            for slice in &screen.slices {
                canvas.shapes.push(Shape {
                    surface: Surface::slice(&slice.id),
                    points: slice.corners.to_vec(),
                    selected: on(&Surface::slice(&slice.id)),
                    hidden: slice.hidden,
                    invert: false,
                });
            }
            for mask in &screen.masks {
                canvas.shapes.push(Shape {
                    surface: Surface::mask(&mask.id),
                    points: mask.points.clone(),
                    selected: on(&Surface::mask(&mask.id)),
                    hidden: mask.hidden,
                    invert: mask.invert,
                });
            }
            let alone = single.and_then(|s| canvas.shapes.iter().find(|shape| shape.surface == *s));
            if let Some(shape) = alone {
                let mask = shape.surface.kind == Kind::Mask;
                for (index, &at) in shape.points.iter().enumerate() {
                    let side = if mask { POINT_SIDE } else { CORNER_SIDE };
                    canvas.grips.push(Grip {
                        handle: Handle::Point(index),
                        at,
                        dx: -side / 2.0,
                        dy: -side / 2.0,
                        side,
                        selected: selection.points.contains(&index),
                        first: !mask && index == 0,
                        mask,
                    });
                }
            }
            bounds = match alone {
                Some(shape) if !selection.points.is_empty() => shape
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
        }
        canvas.bounds = visible_bounds(&bounds);
        if let Some(b) = canvas.bounds {
            let offsets = [
                (-SCALE_SIDE, -SCALE_SIDE),
                (0.0, -SCALE_SIDE),
                (0.0, 0.0),
                (-SCALE_SIDE, 0.0),
            ];
            for (index, (cx, cy)) in BOX_CORNERS.into_iter().enumerate() {
                canvas.grips.push(Grip {
                    handle: Handle::Scale(index),
                    at: Point {
                        x: b.x + cx * b.width,
                        y: b.y + cy * b.height,
                    },
                    dx: offsets[index].0,
                    dy: offsets[index].1,
                    side: SCALE_SIDE,
                    selected: false,
                    first: false,
                    mask: false,
                });
            }
            if stage == Stage::Output {
                canvas.grips.push(Grip {
                    handle: Handle::Rotate,
                    at: Point {
                        x: b.x + b.width / 2.0,
                        y: b.y,
                    },
                    dx: -ROTATE_SIDE / 2.0,
                    dy: -ROTATE_RISE,
                    side: ROTATE_SIDE,
                    selected: false,
                    first: false,
                    mask: false,
                });
            }
        }
        canvas
    }

    /// What a press at `at` lands on, with the picture drawn `viewport` pixels large: a handle first (the box's
    /// above the points), then the shape on top.
    pub fn hit(&self, at: Point, viewport: (f32, f32)) -> Hit {
        let (px, py) = (at.x * viewport.0, at.y * viewport.1);
        let over = |g: &Grip| {
            let (x, y) = (g.at.x * viewport.0 + g.dx, g.at.y * viewport.1 + g.dy);
            px >= x && px <= x + g.side && py >= y && py <= y + g.side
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
                return match (grip.handle, self.bounds) {
                    (Handle::Scale(index), Some(b)) => {
                        let (cx, cy) = BOX_CORNERS[index];
                        Hit::Grip(
                            grip.handle,
                            from,
                            Some(Point {
                                x: b.x + (1.0 - cx) * b.width,
                                y: b.y + (1.0 - cy) * b.height,
                            }),
                        )
                    }
                    _ => Hit::Grip(grip.handle, from, None),
                };
            }
        }
        let alone = self.shapes.iter().find(|shape| shape.selected);
        for grip in self.grips.iter().rev() {
            if let (Handle::Point(index), true, Some(shape)) = (grip.handle, over(grip), alone) {
                return Hit::Point(shape.surface.clone(), index);
            }
        }
        // The masks are drawn after the slices, so they are above them; the last of each is on top.
        for shape in self.shapes.iter().rev() {
            if in_polygon(&shape.points, at) {
                return Hit::Surface(shape.surface.clone());
            }
        }
        for block in self.blocks.iter().rev() {
            if in_rect(block.rect, at) {
                return Hit::Surface(Surface::slice(&block.id));
            }
        }
        Hit::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::mapping::{Mask, Slice, VideoScreen};

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn screen() -> VideoScreen {
        let mut screen = VideoScreen {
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
        });
        screen
    }

    fn of(stage: Stage, selection: &Selection) -> Canvas {
        Canvas::of(
            &screen(),
            stage,
            selection,
            &Tools::default(),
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

    #[test]
    fn a_slice_that_is_alone_has_its_corners_to_grab_and_a_box_to_scale_by() {
        let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
        let canvas = of(Stage::Output, &selection);
        assert_eq!(canvas.grips.len(), 4 + 4 + 1);
        // The second corner, 12 px wide and centred on its place.
        let hit = canvas.hit(pt(0.5, 0.0), (800.0, 450.0));
        assert_eq!(
            hit,
            Hit::Grip(Handle::Scale(1), pt(0.5, 0.0), Some(pt(0.0, 0.5)))
        );
        // Away from the box's handle, on the point of the corner at the bottom right.
        let hit = canvas.hit(pt(0.5, 0.5 - 2.0 / 450.0), (800.0, 450.0));
        assert_eq!(hit, Hit::Point(Surface::slice("a"), 2));
        // The rotate handle is above the middle of the top edge.
        let hit = canvas.hit(pt(0.25, -15.0 / 450.0), (800.0, 450.0));
        assert_eq!(hit, Hit::Grip(Handle::Rotate, pt(0.25, 0.0), None));
    }

    #[test]
    fn the_input_stage_has_no_rotate_handle_and_a_group_gets_one_box() {
        let one = Selection::default().pick_surface(&Surface::slice("a"), false, false);
        let canvas = of(Stage::Input, &one);
        assert!(canvas.grips.iter().all(|g| g.handle != Handle::Rotate));
        assert!(canvas.bounds.is_some());
        let both = one.pick_surface(&Surface::mask("m"), true, false);
        let canvas = of(Stage::Output, &both);
        let b = canvas.bounds.unwrap();
        assert_eq!((b.x, b.y), (0.0, 0.0));
        assert!((b.width - 0.9).abs() < 1e-6);
        // Several surfaces have no points to grab.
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
        let b = canvas.bounds.unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(near(b.x, 0.4) && near(b.y, 0.4) && near(b.width, 0.5) && near(b.height, 0.5));
    }
}
