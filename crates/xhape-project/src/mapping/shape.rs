//! The free-form shape of a slice: a polygon cut out of the picture, whose lines can be curved, and where it goes on
//! the output. Each point has a place on both, so the shape lands where the surface is and the picture bends with it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::mask::{curve_at, shape_points, valid_spans};
use super::*;

/// Most points the curves of a shape are flattened into.
const MAX_FLAT: usize = 256;
/// How many pieces the longest side of a shape's box is drawn in, at least.
const PIECES: f64 = 16.0;
/// How far from the slice's part, in its sides, a point of the shape may be: a curve can bulge past the box.
const LOCAL: std::ops::RangeInclusive<f32> = -1000.0..=1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShapePoint {
    /// Where it is in the slice's `input`, from 0 to 1 along its sides, so the shape moves and turns with it.
    pub input: Point,
    /// Where it goes on the output.
    pub output: Point,
    /// The lines that meet here are one curve through the point instead of a corner.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub curved: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliceShape {
    /// The outline, in order; 3 to [`MAX_MASK_POINTS`].
    pub points: Vec<ShapePoint>,
    /// How much of a quarter turn the line from each point stands for, 0 to 1; empty when no point was added to a
    /// curved line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<f32>,
}

/// A corner of a triangle a shape is drawn with: its place on the output and in the slice's part of the picture.
pub type ShapeVertex = (Point, Point);

impl SliceShape {
    /// The four corners of a slice, as a shape.
    pub(super) fn of_corners(corners: [Point; 4]) -> Self {
        let points = FULL_CORNERS.into_iter().zip(corners);
        Self {
            points: points
                .map(|(input, output)| ShapePoint {
                    input,
                    output,
                    curved: false,
                })
                .collect(),
            spans: Vec::new(),
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        (3..=MAX_MASK_POINTS).contains(&self.points.len())
            && valid_spans(&self.spans, self.points.len())
            && self.points.iter().all(|p| {
                LOCAL.contains(&p.input.x)
                    && LOCAL.contains(&p.input.y)
                    && REACH.contains(&p.output.x)
                    && REACH.contains(&p.output.y)
            })
    }

    pub fn inputs(&self) -> Vec<Point> {
        self.points.iter().map(|p| p.input).collect()
    }

    pub fn outputs(&self) -> Vec<Point> {
        self.points.iter().map(|p| p.output).collect()
    }

    fn flat(&self, points: &[Point], most: usize) -> Vec<Point> {
        flatten(points, |i| self.points[i].curved, &self.spans, most)
    }

    /// The edge in the slice's part of the picture, its curves flattened, in `most` points or so.
    pub fn input_outline(&self, most: usize) -> Vec<Point> {
        self.flat(&self.inputs(), most)
    }

    /// The edge on the output, point for point that of [`Self::input_outline`].
    pub fn output_outline(&self, most: usize) -> Vec<Point> {
        self.flat(&self.outputs(), most)
    }

    /// The edge as it is drawn on the picture, for the editor and the generators.
    pub fn drawn_input(&self) -> Vec<Point> {
        self.input_outline(MAX_FLAT)
    }

    pub fn drawn_output(&self) -> Vec<Point> {
        self.output_outline(MAX_FLAT)
    }

    /// Where the place `p` of the slice's part goes on the output, as the shape's points pull it.
    fn place(&self, p: Point) -> Point {
        blend(&self.inputs(), &self.outputs(), p)
    }

    /// The box round the output, clockwise from the top left.
    pub(super) fn output_box(&self) -> [Point; 4] {
        let (x0, y0, x1, y1) = bounds(&self.drawn_output());
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| within_reach(Point { x, y }))
    }

    /// The triangles that draw the shape, three vertices each. They are small, so that the picture bends evenly
    /// across the shape instead of folding where two of them meet; a shape that bends nothing takes as few as it can.
    pub fn triangles(&self) -> Vec<ShapeVertex> {
        let (from, to) = (self.drawn_input(), self.drawn_output());
        if alike(&to, &from, EXACT) {
            let corners = ears(&to).into_iter().flatten();
            return corners.map(|i| (to[i], from[i])).collect();
        }
        let (x0, y0, x1, y1) = bounds(&to);
        let side = f64::from((x1 - x0).max(y1 - y0)) / PIECES;
        let mut small = Vec::new();
        for triangle in ears(&to) {
            split(triangle.map(|i| wide(to[i])), side, &mut small);
        }
        // Each vertex is of several triangles.
        let mut known = HashMap::new();
        small
            .into_iter()
            .map(|(x, y)| {
                let at = Point {
                    x: x as f32,
                    y: y as f32,
                };
                let of = *known
                    .entry((at.x.to_bits(), at.y.to_bits()))
                    .or_insert_with(|| blend(&to, &from, at));
                (at, of)
            })
            .collect()
    }
}

impl Slice {
    /// The slice's shape, made of its corners when it had none.
    pub(super) fn shape_mut(&mut self) -> &mut SliceShape {
        self.mesh = None;
        self.shape
            .get_or_insert_with(|| SliceShape::of_corners(self.corners))
    }

    /// Where a place of its part of the picture goes on the output.
    fn place(&self, p: Point) -> Point {
        match (&self.shape, &self.mesh) {
            (Some(shape), _) => shape.place(p),
            (None, Some(mesh)) => mesh.at(p.x, p.y),
            (None, None) => mesh::perspective(self.corners)(p.x, p.y),
        }
    }

    /// Cuts the slice as a ready-made shape in the middle of its part of the picture, which stays where it is on the
    /// output. All but the rectangle and the ellipse are as wide as they are high, in a picture of `size` pixels.
    pub(super) fn set_shape(&mut self, kind: MaskShape, size: Size) {
        if kind == MaskShape::Rectangle {
            if self.shape.is_some() {
                let corners = FULL_CORNERS.map(|p| tidy(self.place(p)));
                self.shape = None;
                self.corners = corners;
            }
            return;
        }
        let (w, h) = (
            self.input.width * size.width,
            self.input.height * size.height,
        );
        let (mut across, mut down) = (1.0, 1.0);
        if kind != MaskShape::Ellipse && w >= 1.0 && h >= 1.0 {
            // A shape that is nearly as wide as it is high (a pentagon) gives its longest side to the next one, so
            // going through them all does not shrink the slice.
            let even = self.shape.is_some() && w.min(h) > 0.8 * w.max(h);
            let side = if even { w.max(h) } else { w.min(h) };
            (across, down) = (side / w, side / h);
        }
        let curved = matches!(kind, MaskShape::Circle | MaskShape::Ellipse);
        let points = shape_points(kind)
            .into_iter()
            .map(|(u, v)| {
                let input = Point {
                    x: 0.5 + (u - 0.5) * across,
                    y: 0.5 + (v - 0.5) * down,
                };
                ShapePoint {
                    input,
                    output: tidy(self.place(input)),
                    curved,
                }
            })
            .collect();
        self.mesh = None;
        self.shape = Some(SliceShape {
            points,
            spans: Vec::new(),
        });
        self.fit_shape(size.width / size.height.max(1.0));
        if kind == MaskShape::Square {
            // A plain slice: its part of the picture is the square.
            self.set_shape(MaskShape::Rectangle, size);
        }
    }

    /// The ready-made shape the slice has in a picture of `size` pixels, moved, sized or turned or not; none once its
    /// points were moved apart.
    pub fn ready_made(&self, size: Size) -> Option<MaskShape> {
        let (w, h) = (
            self.input.width * size.width,
            self.input.height * size.height,
        );
        let even = (w - h).abs() <= 1.0_f32.max(0.005 * h);
        let Some(shape) = &self.shape else {
            return Some(if even {
                MaskShape::Square
            } else {
                MaskShape::Rectangle
            });
        };
        let inputs = shape.inputs();
        if !alike(&inputs, &shape.outputs(), NEAR) {
            return None;
        }
        let boxed = |points: &[Point]| -> Vec<Point> {
            let (x0, y0, x1, y1) = bounds(points);
            points
                .iter()
                .map(|p| Point {
                    x: (p.x - x0) / (x1 - x0),
                    y: (p.y - y0) / (y1 - y0),
                })
                .collect()
        };
        let drawn = boxed(&inputs);
        let round = if even {
            MaskShape::Circle
        } else {
            MaskShape::Ellipse
        };
        [
            round,
            MaskShape::Triangle,
            MaskShape::Diamond,
            MaskShape::Pentagon,
            MaskShape::Hexagon,
            MaskShape::Octagon,
            MaskShape::Star,
        ]
        .into_iter()
        .find(|&kind| {
            let points: Vec<Point> = shape_points(kind)
                .into_iter()
                .map(|(x, y)| Point { x, y })
                .collect();
            points.len() == drawn.len()
                && shape.points.iter().all(|p| p.curved == (kind == round))
                && boxed(&points)
                    .iter()
                    .zip(&drawn)
                    .all(|(a, b)| near(*a, *b, NEAR))
        })
    }

    /// Puts the slice's part of the picture (`aspect` times as wide as it is high) round its shape, and its corners
    /// round the shape on the output, without moving the shape.
    pub(super) fn fit_shape(&mut self, aspect: f32) {
        let Some(shape) = &mut self.shape else {
            return;
        };
        self.corners = shape.output_box();
        let (x0, y0, x1, y1) = bounds(&shape.drawn_input());
        let old = self.input;
        let middle = on_picture(
            old,
            self.rotation,
            aspect,
            Point {
                x: (x0 + x1) / 2.0,
                y: (y0 + y1) / 2.0,
            },
        );
        let (width, height) = (old.width * (x1 - x0), old.height * (y1 - y0));
        let new = clamp_rect(Rect {
            x: middle.x - width / 2.0,
            y: middle.y - height / 2.0,
            width,
            height,
        });
        for point in &mut shape.points {
            let at = on_picture(old, self.rotation, aspect, point.input);
            point.input = in_part(new, self.rotation, aspect, at);
        }
        self.input = new;
    }

    /// Where the place `p` of its part (0 to 1 along its sides) is on the picture, `aspect` times as wide as it is high.
    pub fn on_picture(&self, aspect: f32, p: Point) -> Point {
        on_picture(self.input, self.rotation, aspect, p)
    }

    /// The edge of the slice on the picture, which is `aspect` times as wide as it is high.
    pub fn input_outline(&self, aspect: f32) -> Vec<Point> {
        match &self.shape {
            Some(shape) => shape
                .drawn_input()
                .into_iter()
                .map(|p| self.on_picture(aspect, p))
                .collect(),
            None => self.input.turned_corners(self.rotation, aspect).to_vec(),
        }
    }

    /// The points of the slice's shape on the picture; none when it is a plain slice.
    pub fn input_points(&self, aspect: f32) -> Vec<Point> {
        self.shape.as_ref().map_or_else(Vec::new, |shape| {
            let on = |p: &ShapePoint| self.on_picture(aspect, p.input);
            shape.points.iter().map(on).collect()
        })
    }

    /// Moves [`Self::input_points`]; there must be as many as before.
    pub fn set_input_points(&mut self, points: &[Point], aspect: f32) -> crate::Result<()> {
        let (input, rotation) = (self.input, self.rotation);
        let shape = self
            .shape
            .as_mut()
            .filter(|shape| shape.points.len() == points.len())
            .ok_or_else(|| crate::ProjectError::Invalid("a slice's points do not match".into()))?;
        for (point, at) in shape.points.iter_mut().zip(points) {
            point.input = in_part(input, rotation, aspect, within_reach(*at));
        }
        self.fit_shape(aspect);
        Ok(())
    }

    /// The edge of the slice on the output.
    pub fn output_outline(&self) -> Vec<Point> {
        match (&self.shape, &self.mesh) {
            (Some(shape), _) => shape.drawn_output(),
            (None, Some(mesh)) => mesh.outline(),
            (None, None) => self.corners.to_vec(),
        }
    }
}

/// Closer than a few pixels of a picture tell apart.
const NEAR: f32 = 2e-3;
/// Closer than what shows on a picture: a part of a pixel.
const EXACT: f32 = 1e-4;

fn near(a: Point, b: Point, within: f32) -> bool {
    (a.x - b.x).abs() < within && (a.y - b.y).abs() < within
}

/// Whether the outline `to` is `from` moved, sized, turned or leaned as a whole, give or take `within`.
fn alike(from: &[Point], to: &[Point], within: f32) -> bool {
    let n = from.len();
    let middle = n / 3;
    let (o, p) = (wide(from[0]), wide(to[0]));
    let (a, b) = (sub(wide(from[middle]), o), sub(wide(from[2 * middle]), o));
    let (c, d) = (sub(wide(to[middle]), p), sub(wide(to[2 * middle]), p));
    let area = cross(a, b);
    from.iter().zip(to).all(|(from, to)| {
        let v = sub(wide(*from), o);
        let (s, t) = (cross(v, b) / area, cross(a, v) / area);
        let at = Point {
            x: (p.0 + s * c.0 + t * d.0) as f32,
            y: (p.1 + s * c.1 + t * d.1) as f32,
        };
        near(at, *to, within)
    })
}

/// A point that is a number, near the output.
fn tidy(p: Point) -> Point {
    within_reach(Point {
        x: finite_or(p.x, 0.5),
        y: finite_or(p.y, 0.5),
    })
}

/// The place `p` (0 to 1 along its sides) of a part of the picture, turned as it is.
fn on_picture(part: Rect, rotation: f32, aspect: f32, p: Point) -> Point {
    let [origin, right, _, below] = part.turned_corners(rotation, aspect);
    Point {
        x: origin.x + p.x * (right.x - origin.x) + p.y * (below.x - origin.x),
        y: origin.y + p.x * (right.y - origin.y) + p.y * (below.y - origin.y),
    }
}

/// [`on_picture`] the other way.
fn in_part(part: Rect, rotation: f32, aspect: f32, p: Point) -> Point {
    let [origin, right, _, below] = part.turned_corners(rotation, aspect).map(wide);
    let (p, a, b) = (sub(wide(p), origin), sub(right, origin), sub(below, origin));
    let area = cross(a, b);
    Point {
        x: (cross(p, b) / area) as f32,
        y: (cross(a, p) / area) as f32,
    }
}

/// The closed outline through `points`, straight where neither end is `curved`, in at most `most` points or so.
pub(super) fn flatten(
    points: &[Point],
    curved: impl Fn(usize) -> bool,
    spans: &[f32],
    most: usize,
) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let steps = (most / n).clamp(1, most.div_ceil(4));
    let mut outline = Vec::with_capacity(n * steps);
    for i in 0..n {
        outline.push(points[i]);
        if curved(i) || curved((i + 1) % n) {
            outline.extend(
                (1..steps).map(|s| curve_at(points, &curved, spans, i, s as f32 / steps as f32)),
            );
        }
    }
    outline
}

/// The line of a closed outline through `points` that is nearest to `at`: the point it starts at, how far along it the
/// nearest place is (0 to 1) and how many pixels away, in a picture drawn `viewport` pixels large.
pub fn nearest_line(
    points: &[Point],
    curved: impl Fn(usize) -> bool,
    spans: &[f32],
    at: Point,
    viewport: (f32, f32),
) -> Option<(usize, f32, f32)> {
    const STEPS: usize = 32;
    let n = points.len();
    let pixels = |p: Point| ((p.x - at.x) * viewport.0, (p.y - at.y) * viewport.1);
    (0..n)
        .flat_map(|i| {
            let steps = if curved(i) || curved((i + 1) % n) {
                STEPS
            } else {
                1
            };
            (0..steps).map(move |step| (i, step, steps))
        })
        .map(|(i, step, steps)| {
            let end = |step: usize| {
                let t = step as f32 / steps as f32;
                pixels(curve_at(points, &curved, spans, i, t))
            };
            let (a, b) = (end(step), end(step + 1));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = -(a.0 * dx + a.1 * dy) / (dx * dx + dy * dy).max(f32::EPSILON);
            let t = t.clamp(0.0, 1.0);
            let far = (a.0 + dx * t).hypot(a.1 + dy * t);
            // A straight line runs slowly at its ends as a curve does, so its place is looked for again.
            let along = if steps == 1 {
                straight(t)
            } else {
                (step as f32 + t) / steps as f32
            };
            (i, along, far)
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// The `t` at which [`curve_at`] is `part` of the way along a line between two corners, where it goes as
/// `3t² - 2t³`.
fn straight(part: f32) -> f32 {
    0.5 - ((1.0 - 2.0 * part).asin() / 3.0).sin()
}

type Wide = (f64, f64);

fn wide(p: Point) -> Wide {
    (f64::from(p.x), f64::from(p.y))
}

fn sub(a: Wide, b: Wide) -> Wide {
    (a.0 - b.0, a.1 - b.1)
}

fn cross(a: Wide, b: Wide) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

/// Left, top, right and bottom.
fn bounds(points: &[Point]) -> (f32, f32, f32, f32) {
    points.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    )
}

/// What `p` is worth when each point of the polygon `cage` is worth its one of `values`, by its mean value
/// coordinates: smooth inside the polygon, straight along its sides, and exact when the two are the same shape moved,
/// sized or turned.
fn blend(cage: &[Point], values: &[Point], p: Point) -> Point {
    let p = wide(p);
    let n = cage.len();
    let corner = |i: usize| {
        let d = sub(wide(cage[i % n]), p);
        (d, d.0.hypot(d.1))
    };
    let mut sum = (0.0, 0.0);
    let mut total = 0.0;
    for i in 0..n {
        let ((a, ra), (b, rb)) = (corner(i), corner(i + 1));
        let (va, vb) = (wide(values[i]), wide(values[(i + 1) % n]));
        if ra < 1e-7 {
            return values[i];
        }
        let (area, dot) = (cross(a, b), a.0 * b.0 + a.1 * b.1);
        if area.abs() < 1e-6 * (ra + rb) && dot < 0.0 {
            // On the side between the two, or as near as 32 bits say it: the angle is useless there.
            let t = ra / (ra + rb);
            return Point {
                x: (va.0 + (vb.0 - va.0) * t) as f32,
                y: (va.1 + (vb.1 - va.1) * t) as f32,
            };
        }
        // The tangent of half the angle the side is seen at.
        let half = area / (ra * rb + dot);
        if !half.is_finite() {
            continue;
        }
        for (value, r) in [(va, ra), (vb, rb)] {
            let weight = half / r;
            sum.0 += weight * value.0;
            sum.1 += weight * value.1;
            total += weight;
        }
    }
    Point {
        x: (sum.0 / total) as f32,
        y: (sum.1 / total) as f32,
    }
}

/// The triangles of a polygon, as places in `points`. The shortest cut goes first, which leaves few slivers. A
/// polygon that crosses itself still gives triangles, over more or less of it.
fn ears(points: &[Point]) -> Vec<[usize; 3]> {
    let at = |i: usize| wide(points[i]);
    let turn = |a, b, c| cross(sub(at(b), at(a)), sub(at(c), at(a)));
    let n = points.len();
    let area: f64 = (0..n).map(|i| cross(at(i), at((i + 1) % n))).sum();
    let way = if area < 0.0 { -1.0 } else { 1.0 };
    let mut left: Vec<usize> = (0..n).collect();
    let mut found = Vec::with_capacity(n.saturating_sub(2));
    while left.len() > 2 {
        let m = left.len();
        let ear = |i: usize| [left[(i + m - 1) % m], left[i], left[(i + 1) % m]];
        let cut = |i: &usize| {
            let [a, _, c] = ear(*i);
            let d = sub(at(a), at(c));
            d.0.hypot(d.1)
        };
        let whole = |i: &usize| {
            let [a, b, c] = ear(*i);
            way * turn(a, b, c) > 0.0
                && !left.iter().any(|&p| {
                    ![a, b, c].contains(&p)
                        && way * turn(a, b, p) >= 0.0
                        && way * turn(b, c, p) >= 0.0
                        && way * turn(c, a, p) >= 0.0
                })
        };
        let mut order: Vec<(f64, usize)> = (0..m).map(|i| (cut(&i), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let next = order.iter().map(|(_, i)| *i).find(|i| whole(i));
        let i = next.unwrap_or(order[0].1);
        found.push(ear(i));
        left.remove(i);
    }
    found
}

/// Halves the longest side of a triangle until none is longer than `side`. Two triangles that share a side cut it in
/// the same places.
fn split([a, b, c]: [Wide; 3], side: f64, found: &mut Vec<Wide>) {
    let length = |p: Wide, q: Wide| (p.0 - q.0).hypot(p.1 - q.1);
    let (ab, bc, ca) = (length(a, b), length(b, c), length(c, a));
    let longest = ab.max(bc).max(ca);
    // A shape with no size has nothing to cut.
    if longest <= side || side < 1e-6 {
        found.extend([a, b, c]);
        return;
    }
    let middle = |p: Wide, q: Wide| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
    let (a, b, c) = if longest == ab {
        (a, b, c)
    } else if longest == bc {
        (b, c, a)
    } else {
        (c, a, b)
    };
    let m = middle(a, b);
    split([a, m, c], side, found);
    split([m, b, c], side, found);
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Size = Size {
        width: 1920.0,
        height: 1080.0,
    };
    const ASPECT: f32 = 1920.0 / 1080.0;

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn near(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
    }

    fn shaped(kind: MaskShape) -> Slice {
        let mut slice = added().remove(0);
        slice.set_shape(kind, HD);
        slice
    }

    fn area(vertices: &[ShapeVertex], of: fn(&ShapeVertex) -> Point) -> f64 {
        let parts = vertices.as_chunks::<3>().0.iter().map(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| wide(of(&t[i])));
            cross(sub(b, a), sub(c, a)).abs() / 2.0
        });
        parts.sum()
    }

    #[test]
    fn a_ready_made_shape_should_be_round_in_pixels_and_leave_the_picture_where_it_was() {
        let slice = shaped(MaskShape::Circle);
        let r = slice.input;
        assert!((r.width * HD.width - HD.height).abs() < 1.0, "{r:?}");
        assert!((r.height - 1.0).abs() < 1e-3);
        for (input, output) in slice
            .input_outline(ASPECT)
            .into_iter()
            .zip(slice.output_outline())
        {
            assert!(near(input, output), "{input:?} {output:?}");
            let radius = ((input.x - 0.5) * HD.width).hypot((input.y - 0.5) * HD.height);
            assert!((radius - 540.0).abs() < 1.0, "{radius}");
        }
        assert!(validate(&[slice]).is_ok());
    }

    #[test]
    fn going_through_the_shapes_should_keep_the_size_and_the_rectangle_should_be_a_plain_slice() {
        let mut slice = shaped(MaskShape::Circle);
        for kind in [MaskShape::Pentagon, MaskShape::Hexagon, MaskShape::Circle] {
            slice.set_shape(kind, HD);
        }
        assert!((slice.input.height - 1.0).abs() < 0.06, "{:?}", slice.input);
        slice.set_shape(MaskShape::Rectangle, HD);
        assert!(slice.shape.is_none());
        assert!(near(slice.corners[0], pt(slice.input.x, slice.input.y)));

        let mut slice = added().remove(0);
        slice.set_shape(MaskShape::Square, HD);
        assert!(slice.shape.is_none());
        let r = slice.input;
        assert!((r.width * HD.width - r.height * HD.height).abs() < 1.0);
        assert!(near(slice.corners[0], pt(r.x, r.y)));
        assert!(near(slice.corners[2], pt(r.x + r.width, r.y + r.height)));
    }

    #[test]
    fn a_shape_should_be_known_by_its_name_until_a_point_moves_apart() {
        for kind in [
            MaskShape::Square,
            MaskShape::Circle,
            MaskShape::Ellipse,
            MaskShape::Triangle,
            MaskShape::Diamond,
            MaskShape::Pentagon,
            MaskShape::Hexagon,
            MaskShape::Octagon,
            MaskShape::Star,
        ] {
            let mut slice = shaped(kind);
            assert_eq!(slice.ready_made(HD), Some(kind));
            // Half as large and turned a quarter on the output it is the same one.
            let half: Vec<Point> = slice
                .output_points()
                .iter()
                .map(|p| pt(0.5 - p.y / 2.0, p.x / 2.0))
                .collect();
            slice.set_output_points(&half).unwrap();
            assert_eq!(slice.ready_made(HD), Some(kind));
            if slice.shape.is_none() {
                continue;
            }
            let mut points = slice.input_points(ASPECT);
            points[1].x += 0.05;
            points[1].y += 0.02;
            slice.set_input_points(&points, ASPECT).unwrap();
            assert_eq!(slice.ready_made(HD), None, "{kind:?}");
        }
        let mut slice = shaped(MaskShape::Star);
        let mut points = slice.output_points();
        points[4].y += 0.05;
        slice.set_output_points(&points).unwrap();
        assert_eq!(slice.ready_made(HD), None);
        assert_eq!(added()[0].ready_made(HD), Some(MaskShape::Rectangle));
    }

    #[test]
    fn the_triangles_should_cover_the_shape_and_no_more() {
        for kind in [MaskShape::Star, MaskShape::Triangle, MaskShape::Circle] {
            let slice = shaped(kind);
            let shape = slice.shape.as_ref().unwrap();
            let outline = shape.drawn_output();
            let n = outline.len();
            let round: f64 = (0..n)
                .map(|i| cross(wide(outline[i]), wide(outline[(i + 1) % n])))
                .sum();
            let drawn = shape.triangles();
            let covered = area(&drawn, |v| v.0);
            assert!((covered - round.abs() / 2.0).abs() < 1e-4, "{kind:?}");
            // The picture bends nowhere, so no triangle is cut smaller.
            assert_eq!(drawn.len() / 3, n - 2, "{kind:?}");
            // Where nothing was moved, each place shows its own part of the picture.
            for (at, of) in drawn {
                assert!(near(on_picture(slice.input, 0.0, ASPECT, of), at));
            }
        }
    }

    #[test]
    fn a_point_moved_on_the_output_should_take_the_picture_with_it() {
        let mut slice = shaped(MaskShape::Star);
        let mut points = slice.output_points();
        points[0] = pt(0.3, 0.1);
        slice.set_output_points(&points).unwrap();
        let shape = slice.shape.as_ref().unwrap();
        let drawn = shape.triangles();
        assert!((500..9000).contains(&drawn.len()), "{}", drawn.len());
        let top = drawn.iter().find(|(at, _)| near(*at, points[0])).unwrap();
        assert!(near(top.1, shape.points[0].input));
        assert!(
            drawn
                .iter()
                .all(|(_, of)| of.x.is_finite() && of.y.is_finite())
        );
    }

    #[test]
    fn a_place_on_a_slanted_side_should_stay_on_it() {
        // Places rounded to 32 bits are a hair off the side.
        let values = [pt(0.0, 0.0), pt(1.0, 0.0), pt(0.2, 1.0)];
        for i in 0..200 {
            let cage = [
                pt(0.13, 0.36),
                pt(0.25, 0.4),
                pt(0.03 + i as f32 / 2000.0, 0.69),
            ];
            for step in 1..64 {
                let t = step as f32 / 64.0;
                let on = |p: [Point; 3]| {
                    let [_, a, b] = p;
                    pt(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
                };
                let (is, want) = (blend(&cage, &values, on(cage)), on(values));
                assert!(near(is, want), "{i} {t}: {is:?} {want:?}");
            }
        }
    }

    #[test]
    fn a_shape_that_crosses_itself_or_has_no_size_should_still_draw() {
        let cross = [pt(0.0, 0.0), pt(1.0, 1.0), pt(1.0, 0.0), pt(0.0, 1.0)];
        for corners in [cross, [pt(0.5, 0.5); 4]] {
            let drawn = SliceShape::of_corners(corners).triangles();
            assert!(!drawn.is_empty());
            assert!(
                drawn
                    .iter()
                    .all(|(_, of)| of.x.is_finite() && of.y.is_finite())
            );
        }
    }

    #[test]
    fn a_point_moved_on_a_turned_part_should_refit_it_without_moving_the_others() {
        let mut slice = shaped(MaskShape::Triangle);
        slice.input = Rect {
            x: 0.3,
            y: 0.3,
            width: 0.2,
            height: 0.3,
        };
        slice.rotation = 30.0;
        let mut points = slice.input_points(ASPECT);
        points[1] = pt(0.9, 0.8);
        slice.set_input_points(&points, ASPECT).unwrap();
        for (is, want) in slice.input_points(ASPECT).into_iter().zip(points) {
            assert!(near(is, want), "{is:?} {want:?}");
        }
        let inputs = slice.shape.as_ref().unwrap().inputs();
        let (x0, y0, x1, y1) = bounds(&inputs);
        assert!(near(pt(x0, y0), pt(0.0, 0.0)) && near(pt(x1, y1), pt(1.0, 1.0)));
    }

    #[test]
    fn a_place_near_a_line_should_be_found_on_it() {
        let points = [pt(0.0, 0.0), pt(1.0, 0.0), pt(1.0, 1.0), pt(0.0, 1.0)];
        let view = (1000.0, 500.0);
        for part in [0.05, 0.1, 0.5, 0.8, 0.95] {
            let (i, along, far) =
                nearest_line(&points, |_| false, &[], pt(part, 0.01), view).unwrap();
            assert!(i == 0 && (far - 5.0).abs() < 1e-2, "{part}: {i} {far}");
            assert!(near(
                curve_at(&points, &|_| false, &[], i, along),
                pt(part, 0.0)
            ));
        }
        let on = curve_at(&points, &|i| i == 2, &[], 2, 0.3);
        let (i, along, far) = nearest_line(&points, |i| i == 2, &[], on, view).unwrap();
        assert!(i == 2 && (along - 0.3).abs() < 0.01 && far < 0.5);
    }

    #[test]
    fn a_corner_between_straight_lines_should_stay_sharp_beside_a_curved_point() {
        let points = [pt(0.0, 0.0), pt(0.5, -0.2), pt(1.0, 0.0), pt(0.5, 1.0)];
        let outline = flatten(&points, |i| i == 1, &[], 64);
        // Two curved lines of 16 pieces and two straight ones.
        assert_eq!(outline.len(), 2 * 16 + 2);
        assert_eq!(outline[16], points[1]);
        assert!(points.iter().all(|p| outline.contains(p)));
    }

    #[test]
    fn a_point_added_to_a_circle_should_leave_it_round() {
        let size = Size {
            width: 1920.0,
            height: 1080.0,
        };
        let mut circle = shaped(MaskShape::Ellipse);
        circle.set_shape(MaskShape::Circle, size);
        let mut slices = vec![circle.clone()];
        let id = || circle.id.clone();
        for (after, along) in [(0, 0.2), (2, 0.5), (5, 0.9)] {
            let add = MappingOp::AddShapePoint {
                id: id(),
                after,
                along,
                size,
            };
            apply(&mut slices, add, String::new).unwrap();
        }
        let of = |slice: &Slice| slice.shape.as_ref().unwrap().drawn_output();
        let (x0, y0, x1, y1) = bounds(&of(&circle));
        for p in of(&slices[0]) {
            let x = (p.x - (x0 + x1) / 2.0) / (x1 - x0);
            let y = (p.y - (y0 + y1) / 2.0) / (y1 - y0);
            assert!((x.hypot(y) * 2.0 - 1.0).abs() < 0.012, "{p:?}");
        }
        let remove = MappingOp::RemoveShapePoints {
            id: id(),
            points: vec![1, 3, 6],
            size,
        };
        apply(&mut slices, remove, String::new).unwrap();
        assert_eq!(slices[0].ready_made(size), circle.ready_made(size));
        assert!(slices[0].shape.as_ref().unwrap().spans.is_empty());
    }
}
