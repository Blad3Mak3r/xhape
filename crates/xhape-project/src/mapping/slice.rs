//! Slices: their rectangles, corners and soft edges, the composition they cut, and their validation.

use serde::{Deserialize, Serialize};

use super::mesh::perspective;
use super::*;
use crate::{ProjectError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const FULL: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl Rect {
    /// The corners of the rectangle turned `rotation` degrees about its middle in a picture `aspect` times as wide as
    /// it is high, clockwise from the top left.
    pub fn turned_corners(self, rotation: f32, aspect: f32) -> [Point; 4] {
        let (sin, cos) = f64::from(rotation).to_radians().sin_cos();
        let aspect = f64::from(aspect.max(f32::EPSILON));
        let middle = Point {
            x: self.x + self.width / 2.0,
            y: self.y + self.height / 2.0,
        };
        FULL_CORNERS.map(|corner| {
            let x = f64::from(corner.x - 0.5) * f64::from(self.width) * aspect;
            let y = f64::from(corner.y - 0.5) * f64::from(self.height);
            Point {
                x: middle.x + ((x * cos - y * sin) / aspect) as f32,
                y: middle.y + (x * sin + y * cos) as f32,
            }
        })
    }
}

/// The corners of the whole screen: top left, top right, bottom right, bottom left.
pub const FULL_CORNERS: [Point; 4] = [
    Point { x: 0.0, y: 0.0 },
    Point { x: 1.0, y: 0.0 },
    Point { x: 1.0, y: 1.0 },
    Point { x: 0.0, y: 1.0 },
];

/// How far four corners (clockwise from the top left) are turned, in radians, in a picture `aspect` times as wide as
/// it is high; 0 when they are upright, or do not make a rectangle (within 1 % of its diagonal).
pub fn turn_of(corners: &[Point], aspect: f32) -> f64 {
    let &[a, b, c, d] = corners else {
        return 0.0;
    };
    let side = |from: Point, to: Point| {
        (
            f64::from(to.x - from.x) * f64::from(aspect),
            f64::from(to.y - from.y),
        )
    };
    let ((x, y), (dx, dy)) = (side(a, b), side(d, c));
    let ((ex, ey), (fx, fy)) = (side(a, c), side(b, d));
    let (one, other) = (ex.hypot(ey), fx.hypot(fy));
    let slack = one.max(other) * 0.01;
    let turn = y.atan2(x);
    if (x - dx).hypot(y - dy) > slack || (one - other).abs() > slack || turn.abs() < UPRIGHT {
        return 0.0;
    }
    turn
}

/// How far the top side of four corners (clockwise from the top left) is turned from the horizontal, in degrees, in a
/// picture `aspect` times as wide as it is high. Unlike [`turn_of`] it is there for any shape.
pub fn tilt_of([a, b, ..]: &[Point; 4], aspect: f32) -> f32 {
    (b.y - a.y).atan2((b.x - a.x) * aspect).to_degrees()
}

/// Under this turn (half a degree, in radians) a rectangle counts as upright.
const UPRIGHT: f64 = 0.0087;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    pub id: String,
    pub name: String,
    /// The part of the composition it shows. What is past the composition's edges shows nothing.
    pub input: Rect,
    /// Degrees the part is turned clockwise about its middle, as the composition is drawn in pixels (0 is upright).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    /// Where that part's top left, top right, bottom right and bottom left corners go on the
    /// output.
    pub corners: [Point; 4],
    /// The grid of points that bends the slice, whose outer corners are `corners` (so a build without meshes still
    /// opens the file and draws them); absent is a slice placed by its corners alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<Mesh>,
    /// The free-form shape cut out of the slice's part of the picture, in place of the corners and the mesh; `corners`
    /// are then the box round it on the output, which a build without shapes draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<SliceShape>,
    /// The LEDs that show the slice's part of the picture too, over DMX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<PixelMap>,
    /// Left out of the output without losing its place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "SoftEdge::is_hard")]
    pub soft_edge: SoftEdge,
    /// How the output's test card is drawn on this slice.
    #[serde(default)]
    pub test_card: TestCard,
    /// What the slice cuts: the whole composition or one layer or group of the grid.
    #[serde(default, skip_serializing_if = "SliceSource::is_composition")]
    pub source: SliceSource,
}

impl Slice {
    /// The points that place it on the output: its shape's, its mesh's, or its four corners.
    pub fn output_points(&self) -> Vec<Point> {
        match (&self.shape, &self.mesh) {
            (Some(shape), _) => shape.outputs(),
            (None, Some(mesh)) => mesh.points.clone(),
            (None, None) => self.corners.to_vec(),
        }
    }

    /// Moves [`Self::output_points`]; there must be as many as before.
    pub fn set_output_points(&mut self, points: &[Point]) -> Result<()> {
        if points.len() != self.output_points().len() {
            return Err(ProjectError::Invalid(
                "a slice's points do not match".into(),
            ));
        }
        if let Some(shape) = &mut self.shape {
            for (point, at) in shape.points.iter_mut().zip(points) {
                point.output = *at;
            }
            self.corners = shape.output_box();
            return Ok(());
        }
        match &mut self.mesh {
            Some(mesh) => {
                mesh.points.copy_from_slice(points);
                self.corners = mesh.corners();
            }
            None => self.corners.copy_from_slice(points),
        }
        Ok(())
    }

    /// Moves the corners, and with them the mesh's outer ones, or the box round its shape and the shape in it.
    pub(super) fn set_corners(&mut self, corners: [Point; 4]) {
        if let Some(shape) = &mut self.shape {
            let place = perspective(corners);
            for point in &mut shape.points {
                point.output = within_reach(place(point.input.x, point.input.y));
            }
            self.corners = shape.output_box();
            return;
        }
        self.corners = corners;
        if let Some(mesh) = &mut self.mesh {
            mesh.set_corners(corners);
        }
    }
}

/// The picture a slice cuts its part from. A layer or a group is drawn alone, with its own
/// effects but without the composition's, and a source that is gone counts as the composition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum SliceSource {
    #[default]
    Composition,
    Layer(String),
    Group(String),
}

impl SliceSource {
    /// What a slice of `vj` can cut: the composition, then each group and each layer, from the top
    /// of the grid down.
    pub fn choices(vj: &crate::vj::Vj) -> Vec<Self> {
        std::iter::once(Self::Composition)
            .chain(vj.groups.iter().rev().map(|g| Self::Group(g.id.clone())))
            .chain(vj.layers.iter().rev().map(|l| Self::Layer(l.id.clone())))
            .collect()
    }

    pub fn is_composition(&self) -> bool {
        *self == Self::Composition
    }
}

/// How far in from each edge a slice fades to black, each a fraction (0 to 1) of its width or
/// height, and the fade's curve: 1 fades the light evenly, more keeps it brighter for longer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SoftEdge {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub gamma: f32,
}

impl Default for SoftEdge {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
            gamma: 1.0,
        }
    }
}

impl SoftEdge {
    pub fn is_hard(&self) -> bool {
        *self == Self::default()
    }
}

/// The curve's range: from a quick fade to a slow one.
pub(super) const GAMMA: std::ops::RangeInclusive<f32> = 0.2..=5.0;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EdgeField {
    Left,
    Right,
    Top,
    Bottom,
    Gamma,
}

pub fn validate(slices: &[Slice]) -> Result<()> {
    let invalid = |why: &str| Err(ProjectError::Invalid(format!("video mapping: {why}")));
    if slices.len() > MAX_SLICES {
        return invalid("too many slices");
    }
    let mut ids = std::collections::HashSet::new();
    for slice in slices {
        if slice.id.is_empty() || !ids.insert(slice.id.as_str()) {
            return invalid("a slice id is empty or repeated");
        }
        if slice.name.is_empty() || slice.name.chars().count() > MAX_NAME {
            return invalid("a slice name is empty or too long");
        }
        let r = slice.input;
        if !slice.rotation.is_finite() {
            return invalid("a slice's rotation is not a number");
        }
        let end = REACH.end() + f32::EPSILON;
        if !(REACH.contains(&r.x)
            && REACH.contains(&r.y)
            && r.width >= MIN_SIDE
            && r.height >= MIN_SIDE
            && r.x + r.width <= end
            && r.y + r.height <= end)
        {
            return invalid("a slice's rectangle is too far off the picture");
        }
        if !slice
            .corners
            .iter()
            .all(|p| REACH.contains(&p.x) && REACH.contains(&p.y))
        {
            return invalid("a slice's corner is too far off the screen");
        }
        if let Some(mesh) = &slice.mesh
            && !(mesh.is_valid()
                && mesh
                    .points
                    .iter()
                    .all(|p| REACH.contains(&p.x) && REACH.contains(&p.y)))
        {
            return invalid("a slice's mesh is not a grid of points near the screen");
        }
        if slice.shape.as_ref().is_some_and(|shape| !shape.is_valid()) {
            return invalid("a slice's shape needs 3 to 64 points near the screen");
        }
        let e = slice.soft_edge;
        let fraction = |v: f32| (0.0..=1.0).contains(&v);
        if !(fraction(e.left)
            && fraction(e.right)
            && fraction(e.top)
            && fraction(e.bottom)
            && GAMMA.contains(&e.gamma))
        {
            return invalid("a slice's soft edge is out of range");
        }
        if let Some(pixels) = &slice.pixels {
            pixels.validate()?;
        }
        slice.test_card.validate()?;
    }
    Ok(())
}

/// The size of the composition, the picture every clip is sized into and the slices cut, in
/// pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composition {
    pub width: u32,
    pub height: u32,
}

/// Sides a composition may have, in pixels.
pub const COMPOSITION_SIDES: std::ops::RangeInclusive<u32> = 16..=8192;

impl Composition {
    /// The size typed as two numbers of pixels.
    pub fn parse(width: &str, height: &str) -> Result<Self> {
        let side = |text: &str| {
            text.trim()
                .parse::<u32>()
                .ok()
                .filter(|v| COMPOSITION_SIDES.contains(v))
                .ok_or_else(|| {
                    ProjectError::Invalid(format!(
                        "the composition's sides are whole pixels from {} to {}",
                        COMPOSITION_SIDES.start(),
                        COMPOSITION_SIDES.end()
                    ))
                })
        };
        Ok(Self {
            width: side(width)?,
            height: side(height)?,
        })
    }

    pub fn validate(&self) -> Result<()> {
        Self::parse(&self.width.to_string(), &self.height.to_string()).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_composition_should_take_whole_pixels_within_its_range() {
        assert_eq!(
            Composition::parse(" 3840", "1080 ").unwrap(),
            Composition {
                width: 3840,
                height: 1080
            }
        );
        for (w, h) in [
            ("15", "1080"),
            ("1920", "8193"),
            ("19.5", "1080"),
            ("", "1080"),
        ] {
            assert!(Composition::parse(w, h).is_err(), "{w} x {h}");
        }
    }

    #[test]
    fn validate_should_refuse_a_repeated_id_or_an_unknown_slice() {
        let mut slices = added();
        slices.push(slices[0].clone());
        assert!(validate(&slices).is_err());
        let mut one = added();
        let op = MappingOp::Remove { id: "nope".into() };
        assert!(apply(&mut one, op, String::new).is_err());
    }
}
