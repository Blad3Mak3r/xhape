//! Masks: shapes of a screen blacked out, or everything but them.

use serde::{Deserialize, Serialize};

use super::shape::flatten;
use super::*;
use crate::{ProjectError, Result};

/// The least of a quarter turn a line can stand for.
const MIN_SPAN: f32 = 0.001;
/// Where a point can be added along a line: two in the same place would say nothing of the curve's direction.
pub(super) const ALONG: std::ops::RangeInclusive<f32> = 0.01..=0.99;

/// A shape on a screen that hides the picture inside it, or outside it when `invert`: a pillar,
/// a door, or everything around an odd-shaped surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mask {
    pub id: String,
    pub name: String,
    /// The outline, in order, as fractions of the screen from its top left corner.
    pub points: Vec<Point>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The outline is a smooth closed curve through the points instead of straight lines, so a circle
    /// is four points.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
    /// See [`curve_at`]; empty when no point was added to a smooth line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<f32>,
}

impl Mask {
    /// The outline to draw and to cut with: the points themselves, or, when `smooth`, a curve through them
    /// flattened into at most [`MAX_MASK_POINTS`] points. Each point's handles lie along the line between its
    /// neighbours, so four points on a circle or an ellipse give that circle or ellipse.
    pub fn outline(&self) -> Vec<Point> {
        flatten(&self.points, |_| self.smooth, &self.spans, MAX_MASK_POINTS)
    }
}

/// The place `t` (0 to 1) along the line from point `i` to the next of a closed outline: a curve with a handle at each
/// end that is `curved`, which lies along the line between that point's neighbours.
///
/// A line stands for a quarter of a turn, or for the part of it in `spans` when a point was added to a curve: the lines
/// it leaves share the span of the one it was added to, which keeps the curve as it was. A line without a span has 1.
pub(super) fn curve_at(
    points: &[Point],
    curved: &impl Fn(usize) -> bool,
    spans: &[f32],
    i: usize,
    t: f32,
) -> Point {
    use std::f32::consts::{FRAC_PI_4, FRAC_PI_8};
    let n = points.len();
    let next = (i + 1) % n;
    let (a, b) = (points[i], points[next]);
    let span = |i: usize| spans.get(i).copied().unwrap_or(1.0);
    // The handle at `at` of the line from `i`: exact on a circle whose lines turn as far as their spans say.
    let tangent = |at: usize| {
        if !curved(at) {
            return (0.0, 0.0);
        }
        let before = (at + n - 1) % n;
        let (p, q, r) = (points[before], points[at], points[(at + 1) % n]);
        let (s0, s1) = (span(before), span(at));
        let ratio = (s1 * FRAC_PI_4).sin() / (s0 * FRAC_PI_4).sin();
        let long = 4.0 / 3.0 * (span(i) * FRAC_PI_8).tan() / (2.0 * ((s0 + s1) * FRAC_PI_4).sin());
        let (x, y) = (
            ((q.x - p.x) * ratio + (r.x - q.x) / ratio) * long,
            ((q.y - p.y) * ratio + (r.y - q.y) / ratio) * long,
        );
        if s0 == 1.0 && s1 == 1.0 {
            return (x, y);
        }
        // Once the points are dragged apart a short span is not that of its line, and the handle must not run away.
        let most = (b.x - a.x).hypot(b.y - a.y) / x.hypot(y).max(f32::EPSILON);
        (x * most.min(1.0), y * most.min(1.0))
    };
    let (ta, tb) = (tangent(i), tangent(next));
    let c1 = (a.x + ta.0, a.y + ta.1);
    let c2 = (b.x - tb.0, b.y - tb.1);
    let u = 1.0 - t;
    let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point {
        x: w0 * a.x + w1 * c1.0 + w2 * c2.0 + w3 * b.x,
        y: w0 * a.y + w1 * c1.1 + w2 * c2.1 + w3 * b.y,
    }
}

/// The spans of an outline of `n` points once one is added `along` the line from point `after`, which was `bent` or not.
pub(super) fn split_span(spans: &mut Vec<f32>, n: usize, after: usize, along: f32, bent: bool) {
    if spans.is_empty() && !bent {
        return;
    }
    spans.resize(n, 1.0);
    let whole = spans[after];
    let (first, second) = if bent {
        (whole * along, whole * (1.0 - along))
    } else {
        (whole, 1.0)
    };
    spans[after] = first.max(MIN_SPAN);
    spans.insert(after + 1, second.max(MIN_SPAN));
}

/// The spans once the points at `gone` are taken away: the line that stays takes up those it replaces.
pub(super) fn join_spans(spans: &mut Vec<f32>, gone: &[usize]) {
    for at in (0..spans.len()).rev().filter(|at| gone.contains(at)) {
        let span = spans.remove(at);
        let before = at.checked_sub(1).unwrap_or(spans.len() - 1);
        spans[before] = (spans[before] + span).min(1.0);
    }
    // All whole again, but for the rounding.
    if spans.iter().all(|span| *span > 0.9999) {
        spans.clear();
    }
}

pub(super) fn valid_spans(spans: &[f32], points: usize) -> bool {
    (spans.is_empty() || spans.len() == points)
        && spans.iter().all(|span| (MIN_SPAN..=1.0).contains(span))
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MaskOp {
    /// A square in the middle of the screen, named "Mask n".
    Add,
    Remove {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    /// Moves the points; there must be as many as before.
    SetPoints {
        id: String,
        points: Vec<Point>,
    },
    /// A point on the line between point `after` and the next one.
    AddPoint {
        id: String,
        after: usize,
        /// How far along the line to the next point, 0 to 1.
        along: f32,
    },
    /// A mask keeps at least three points.
    RemovePoints {
        id: String,
        points: Vec<usize>,
    },
    SetInvert {
        id: String,
        invert: bool,
    },
    /// Straight lines between the points, or a smooth curve through them.
    SetSmooth {
        id: String,
        smooth: bool,
    },
    /// Redraws the mask as a ready-made shape in the box around its points.
    SetShape {
        id: String,
        shape: MaskShape,
        /// The screen's size in pixels, which a circle is measured in.
        size: Size,
    },
    /// Stretches the mask's box to the whole screen.
    Fill {
        id: String,
    },
    SetHidden {
        id: String,
        hidden: bool,
    },
}

/// A ready-made outline for a mask or a slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MaskShape {
    Rectangle,
    /// As wide as it is high in the screen's pixels, the largest that fits the middle of the box.
    Square,
    /// Fills the box, so it is a circle only when the box is square on the screen.
    Ellipse,
    /// A true circle: the widest one that fits the box, in the screen's pixels, at its middle.
    Circle,
    Triangle,
    Diamond,
    Pentagon,
    Hexagon,
    Octagon,
    Star,
}

/// Points in the unit square, in order.
pub(super) fn shape_points(shape: MaskShape) -> Vec<(f32, f32)> {
    // `n` points on the ellipse that fills the square, the first at the top.
    let ring = |n: usize| -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let t = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
                (0.5 + 0.5 * t.cos(), 0.5 + 0.5 * t.sin())
            })
            .collect()
    };
    match shape {
        MaskShape::Rectangle | MaskShape::Square => {
            vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
        }
        // Four points, drawn smooth (see `Mask::outline`).
        MaskShape::Ellipse | MaskShape::Circle => ring(4),
        MaskShape::Triangle => vec![(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)],
        MaskShape::Diamond => vec![(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)],
        MaskShape::Pentagon => ring(5),
        MaskShape::Hexagon => ring(6),
        MaskShape::Octagon => ring(8),
        MaskShape::Star => ring(10)
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| {
                let k = if i % 2 == 0 { 1.0 } else { 0.4 };
                (0.5 + (x - 0.5) * k, 0.5 + (y - 0.5) * k)
            })
            .collect(),
    }
}

/// The box around `points`: left, top, width, height, never thinner than a few percent.
fn bounding_box(points: &[Point]) -> (f32, f32, f32, f32) {
    let (x0, y0, x1, y1) = points.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    );
    let (w, h) = ((x1 - x0).max(0.05), (y1 - y0).max(0.05));
    (x0.min(1.0 - w).max(0.0), y0.min(1.0 - h).max(0.0), w, h)
}

/// The points of an outline but those at `gone`; an outline keeps at least three.
pub(super) fn without<T: Clone>(points: &[T], gone: &[usize]) -> Result<Vec<T>> {
    let kept = points.iter().enumerate();
    let kept: Vec<T> = kept
        .filter(|(at, _)| !gone.contains(at))
        .map(|(_, point)| point.clone())
        .collect();
    if kept.len() < 3 || gone.iter().any(|&at| at >= points.len()) {
        return Err(ProjectError::Invalid(
            "an outline keeps three points".into(),
        ));
    }
    Ok(kept)
}

/// Applies `op` to a screen's `masks`; `new_id` names a new mask. The caller validates the result.
pub fn edit_masks(
    masks: &mut Vec<Mask>,
    op: MaskOp,
    new_id: impl FnOnce() -> String,
) -> Result<()> {
    let find = |masks: &mut Vec<Mask>, id: &str| -> Result<usize> {
        masks
            .iter()
            .position(|mask| mask.id == id)
            .ok_or_else(|| ProjectError::Invalid(format!("no mask {id}")))
    };
    let inside = |p: Point| Point {
        x: finite_or(p.x, 0.5).clamp(*REACH.start(), *REACH.end()),
        y: finite_or(p.y, 0.5).clamp(*REACH.start(), *REACH.end()),
    };
    match op {
        MaskOp::Add => {
            if masks.len() >= MAX_MASKS {
                return Err(ProjectError::Invalid("too many masks".into()));
            }
            let number = (1..)
                .find(|n| !masks.iter().any(|m| m.name == format!("Mask {n}")))
                .unwrap_or(1);
            let (a, b) = (0.4, 0.6);
            masks.push(Mask {
                id: new_id(),
                name: format!("Mask {number}"),
                points: vec![
                    Point { x: a, y: a },
                    Point { x: b, y: a },
                    Point { x: b, y: b },
                    Point { x: a, y: b },
                ],
                invert: false,
                hidden: false,
                smooth: false,
                spans: Vec::new(),
            });
        }
        MaskOp::Remove { id } => {
            let at = find(masks, &id)?;
            masks.remove(at);
        }
        MaskOp::Rename { id, name } => {
            let at = find(masks, &id)?;
            masks[at].name = name.trim().to_owned();
        }
        MaskOp::SetPoints { id, points } => {
            let at = find(masks, &id)?;
            if points.len() != masks[at].points.len() {
                return Err(ProjectError::Invalid(
                    "a mask's points cannot be counted anew".into(),
                ));
            }
            masks[at].points = points.into_iter().map(inside).collect();
        }
        MaskOp::AddPoint { id, after, along } => {
            let at = find(masks, &id)?;
            let Mask {
                points,
                smooth,
                spans,
                ..
            } = &mut masks[at];
            if points.len() >= MAX_MASK_POINTS || after >= points.len() {
                return Err(ProjectError::Invalid("no room for another point".into()));
            }
            let along = finite_or(along, 0.5).clamp(*ALONG.start(), *ALONG.end());
            let point = inside(curve_at(points, &|_| *smooth, spans, after, along));
            split_span(spans, points.len(), after, along, *smooth);
            points.insert(after + 1, point);
        }
        MaskOp::RemovePoints { id, points } => {
            let at = find(masks, &id)?;
            masks[at].points = without(&masks[at].points, &points)?;
            join_spans(&mut masks[at].spans, &points);
        }
        MaskOp::SetInvert { id, invert } => {
            let at = find(masks, &id)?;
            masks[at].invert = invert;
        }
        MaskOp::SetSmooth { id, smooth } => {
            let at = find(masks, &id)?;
            masks[at].smooth = smooth;
        }
        MaskOp::SetShape { id, shape, size } => {
            let at = find(masks, &id)?;
            let (mut x, mut y, mut w, mut h) = bounding_box(&masks[at].points);
            if matches!(shape, MaskShape::Circle | MaskShape::Square)
                && size.width >= 1.0
                && size.height >= 1.0
            {
                // The same number of pixels each way, centred on the box.
                let side = (w * size.width).min(h * size.height);
                let (cw, ch) = (side / size.width, side / size.height);
                (x, y) = (x + (w - cw) / 2.0, y + (h - ch) / 2.0);
                (w, h) = (cw, ch);
            }
            masks[at].points = shape_points(shape)
                .into_iter()
                .map(|(u, v)| {
                    inside(Point {
                        x: x + u * w,
                        y: y + v * h,
                    })
                })
                .collect();
            masks[at].spans.clear();
            masks[at].smooth = matches!(shape, MaskShape::Circle | MaskShape::Ellipse);
        }
        MaskOp::Fill { id } => {
            let at = find(masks, &id)?;
            let (x, y, w, h) = bounding_box(&masks[at].points);
            for p in &mut masks[at].points {
                *p = inside(Point {
                    x: (p.x - x) / w,
                    y: (p.y - y) / h,
                });
            }
        }
        MaskOp::SetHidden { id, hidden } => {
            let at = find(masks, &id)?;
            masks[at].hidden = hidden;
        }
    }
    Ok(())
}

pub(super) fn finite_or(v: f32, or: f32) -> f32 {
    if v.is_finite() { v } else { or }
}

pub(super) fn validate_masks(masks: &[Mask]) -> Result<()> {
    let invalid = |why: &str| Err(ProjectError::Invalid(format!("video masks: {why}")));
    if masks.len() > MAX_MASKS {
        return invalid("too many masks");
    }
    let mut ids = std::collections::HashSet::new();
    for mask in masks {
        if mask.id.is_empty() || !ids.insert(mask.id.as_str()) {
            return invalid("a mask id is empty or repeated");
        }
        if mask.name.is_empty() || mask.name.chars().count() > MAX_NAME {
            return invalid("a mask name is empty or too long");
        }
        if !(3..=MAX_MASK_POINTS).contains(&mask.points.len())
            || !mask
                .points
                .iter()
                .all(|p| REACH.contains(&p.x) && REACH.contains(&p.y))
        {
            return invalid("a mask needs 3 to 64 points near the screen");
        }
        if !valid_spans(&mask.spans, mask.points.len()) {
            return invalid("the spans of a mask are wrong");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_should_keep_three_points_near_the_screen() {
        let mut masks = Vec::new();
        edit_masks(&mut masks, MaskOp::Add, || "m".into()).unwrap();
        assert_eq!(
            (masks[0].name.as_str(), masks[0].points.len()),
            ("Mask 1", 4)
        );
        let add = MaskOp::AddPoint {
            id: "m".into(),
            after: 3,
            along: 0.5,
        };
        edit_masks(&mut masks, add, String::new).unwrap();
        // Between the last point and the first: the middle of the left side.
        let added = masks[0].points[4];
        assert!((added.x - 0.4).abs() < 1e-6 && (added.y - 0.5).abs() < 1e-6);
        let mut far = masks[0].points.clone();
        far[0] = Point { x: -3.0, y: 1.5 };
        let set = MaskOp::SetPoints {
            id: "m".into(),
            points: far,
        };
        edit_masks(&mut masks, set, String::new).unwrap();
        assert_eq!(masks[0].points[0], Point { x: -1.0, y: 1.5 });
        let fewer = MaskOp::SetPoints {
            id: "m".into(),
            points: vec![Point { x: 0.0, y: 0.0 }; 3],
        };
        assert!(edit_masks(&mut masks, fewer, String::new).is_err());
        for _ in 0..2 {
            let remove = MaskOp::RemovePoints {
                id: "m".into(),
                points: vec![0],
            };
            edit_masks(&mut masks, remove, String::new).unwrap();
        }
        let last = MaskOp::RemovePoints {
            id: "m".into(),
            points: vec![0],
        };
        assert!(edit_masks(&mut masks, last, String::new).is_err());
        assert!(validate_masks(&masks).is_ok());
    }

    const SCREEN: Size = Size {
        width: 1920.0,
        height: 1080.0,
    };

    #[test]
    fn a_circle_should_be_as_wide_as_it_is_high_in_pixels() {
        let mut masks = Vec::new();
        edit_masks(&mut masks, MaskOp::Add, || "m".into()).unwrap();
        let id = String::from("m");
        edit_masks(&mut masks, MaskOp::Fill { id: id.clone() }, String::new).unwrap();
        let circle = MaskOp::SetShape {
            id,
            shape: MaskShape::Circle,
            size: SCREEN,
        };
        edit_masks(&mut masks, circle, String::new).unwrap();
        assert_eq!(masks[0].points.len(), 4, "a circle is four points");
        assert!(masks[0].smooth);
        let points = &masks[0].outline();
        let xs = points.iter().map(|p| p.x * 1920.0);
        let ys = points.iter().map(|p| p.y * 1080.0);
        let span = |v: Vec<f32>| {
            v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
        };
        let (w, h) = (span(xs.collect()), span(ys.collect()));
        assert!(
            (w - 1080.0).abs() < 1.0 && (h - 1080.0).abs() < 1.0,
            "{w} x {h}"
        );
        let middle = points.iter().map(|p| p.x).sum::<f32>() / points.len() as f32;
        assert!((middle - 0.5).abs() < 1e-3);
        assert!(validate_masks(&masks).is_ok());
    }

    #[test]
    fn a_shape_should_fill_the_box_of_the_mask_and_fill_should_stretch_it() {
        let mut masks = Vec::new();
        edit_masks(&mut masks, MaskOp::Add, || "m".into()).unwrap();
        for shape in [
            MaskShape::Rectangle,
            MaskShape::Square,
            MaskShape::Ellipse,
            MaskShape::Circle,
            MaskShape::Triangle,
            MaskShape::Diamond,
            MaskShape::Pentagon,
            MaskShape::Hexagon,
            MaskShape::Octagon,
            MaskShape::Star,
        ] {
            let op = MaskOp::SetShape {
                id: "m".into(),
                shape,
                size: SCREEN,
            };
            edit_masks(&mut masks, op, String::new).unwrap();
            assert!(validate_masks(&masks).is_ok(), "{shape:?}");
        }
        let ellipse = MaskOp::SetShape {
            id: "m".into(),
            shape: MaskShape::Ellipse,
            size: SCREEN,
        };
        edit_masks(&mut masks, ellipse, String::new).unwrap();
        assert_eq!(masks[0].points.len(), 4);
        assert!(masks[0].outline().len() <= MAX_MASK_POINTS);
        let fill = MaskOp::Fill { id: "m".into() };
        edit_masks(&mut masks, fill, String::new).unwrap();
        let top = masks[0].points[0];
        assert!((top.x - 0.5).abs() < 1e-4 && top.y.abs() < 1e-4);
        assert!(validate_masks(&masks).is_ok());
    }

    #[test]
    fn a_smooth_outline_should_round_the_points_and_stay_within_the_limit() {
        let mut masks = Vec::new();
        edit_masks(&mut masks, MaskOp::Add, || "m".into()).unwrap();
        // Four points of a square are the same square until it is made smooth.
        assert_eq!(masks[0].outline(), masks[0].points);
        let smooth = MaskOp::SetSmooth {
            id: "m".into(),
            smooth: true,
        };
        edit_masks(&mut masks, smooth, String::new).unwrap();
        let outline = masks[0].outline();
        assert_eq!(outline.len(), MAX_MASK_POINTS);
        // Four points of a square make the circle through them.
        assert!(outline.contains(&masks[0].points[0]));
        let radius = 0.1_f32 * 2.0_f32.sqrt();
        assert!(
            outline
                .iter()
                .all(|p| ((p.x - 0.5).hypot(p.y - 0.5) - radius).abs() < 1e-3)
        );
    }

    #[test]
    fn a_point_added_to_a_smooth_line_should_leave_the_outline_as_it_was() {
        // An ellipse: the height of it is a third of its width.
        let ellipse = || Mask {
            id: "m".into(),
            name: "Mask 1".into(),
            points: [(0.5, 0.4), (0.8, 0.5), (0.5, 0.6), (0.2, 0.5)]
                .map(|(x, y)| Point { x, y })
                .to_vec(),
            invert: false,
            hidden: false,
            smooth: true,
            spans: Vec::new(),
        };
        let off = |mask: &Mask| {
            let radius = |p: &Point| ((p.x - 0.5) / 0.3).hypot((p.y - 0.5) / 0.1);
            let far = mask.outline().into_iter().map(|p| (radius(&p) - 1.0).abs());
            far.fold(0.0, f32::max)
        };
        let add = |masks: &mut Vec<Mask>, after, along| {
            let id = "m".into();
            edit_masks(masks, MaskOp::AddPoint { id, after, along }, String::new).unwrap();
            validate_masks(masks).unwrap();
        };
        for along in [0.0, 0.02, 0.1, 0.3, 0.5, 0.8, 1.0] {
            for after in 0..4 {
                let mut masks = vec![ellipse()];
                add(&mut masks, after, along);
                assert!(
                    off(&masks[0]) < 0.012,
                    "{after} {along}: {}",
                    off(&masks[0])
                );
                let id = "m".into();
                let points = vec![after + 1];
                edit_masks(&mut masks, MaskOp::RemovePoints { id, points }, String::new).unwrap();
                assert_eq!(masks[0], ellipse());
            }
        }
        // And more of them, between the last point and the first too.
        let mut masks = vec![ellipse()];
        for (after, along) in [(3, 0.5), (0, 0.3), (0, 0.5), (5, 0.7)] {
            add(&mut masks, after, along);
        }
        assert!(off(&masks[0]) < 0.012, "{}", off(&masks[0]));
        // A point that is then dragged far away takes the curve along without loops.
        let mut masks = vec![ellipse()];
        add(&mut masks, 0, 0.02);
        masks[0].points[1].y = 0.0;
        let outline = masks[0].outline();
        assert!(outline.iter().all(|p| (-0.2..0.7).contains(&p.y)));
        masks[0].spans.pop();
        assert!(validate_masks(&masks).is_err());
    }
}
