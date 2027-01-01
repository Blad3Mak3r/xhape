//! Masks: shapes of a screen blacked out, or everything but them.

use std::iter::successors;

use serde::{Deserialize, Serialize};

use super::shape::flatten;
use super::*;
use crate::{ProjectError, Result};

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
    /// Which points were added to the curve, and where along it; empty when none was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<f32>,
}

impl Mask {
    /// The outline to draw and to cut with: the points themselves, or, when `smooth`, a curve through them
    /// flattened into at most [`MAX_MASK_POINTS`] points. Each point's handles lie along the line between its
    /// neighbours, so four points on a circle or an ellipse give that circle or ellipse.
    pub fn outline(&self) -> Vec<Point> {
        flatten(&self.points, |_| self.smooth, &self.added, MAX_MASK_POINTS)
    }
}

/// The place `t` (0 to 1) along the line from point `i` to the next of a closed outline: a curve with a handle at each
/// end that is `curved`, which lies along the line between that point's neighbours.
///
/// `added` says which points were added to a curve: how far along it, 0 to 1, between the two points it ran through, or
/// 0 for a point of its own. The curve keeps its course there, and the points of its own do not feel the added ones, so
/// neither adding one nor moving it bends the lines beside it. Empty when there are none.
pub(super) fn curve_at(
    points: &[Point],
    curved: &impl Fn(usize) -> bool,
    added: &[f32],
    i: usize,
    t: f32,
) -> Point {
    // 0.5523 is the handle of a quarter circle; the neighbours of a point span two quarters.
    const HANDLE: f32 = 0.552_284_8 / 2.0;
    let n = points.len();
    let (after, before) = (|i: usize| (i + 1) % n, |i: usize| (i + n - 1) % n);
    let along = |i: usize| added.get(i).copied().unwrap_or(0.0);
    let own = |i: usize| along(i) == 0.0;
    let own_after = |i: usize| {
        successors(Some(after(i)), |&i| Some(after(i)))
            .take(n)
            .find(|&i| own(i))
    };
    let own_before = |i: usize| {
        successors(Some(before(i)), |&i| Some(before(i)))
            .take(n)
            .find(|&i| own(i))
    };
    let handle = |i: usize| match (own_before(i), own_after(i)) {
        (Some(a), Some(b)) if curved(i) => mix([(points[b], HANDLE), (points[a], -HANDLE)]),
        _ => Point { x: 0.0, y: 0.0 },
    };
    let next = after(i);
    let from = if own(i) {
        i
    } else {
        own_before(i).unwrap_or(i)
    };
    let to = if own(next) {
        next
    } else {
        own_after(i).unwrap_or(next)
    };
    let (a, b, ha, hb) = (points[from], points[to], handle(from), handle(to));
    let curve = [
        a,
        mix([(a, 1.0), (ha, 1.0)]),
        mix([(b, 1.0), (hb, -1.0)]),
        b,
    ];
    if own(i) && own(next) {
        return bezier(curve, t);
    }
    let end = |i: usize| if own(i) { 1.0 } else { along(i) };
    // How far an added point was moved off the curve.
    let moved = |i: usize| {
        if own(i) {
            Point { x: 0.0, y: 0.0 }
        } else {
            mix([(points[i], 1.0), (bezier(curve, along(i)), -1.0)])
        }
    };
    let (start, stop) = (along(i), end(next));
    let part = stop - start;
    // The handle of an added point: along the curve there, leaning as the added points beside it were moved.
    let tangent = |i: usize| {
        let (at, [c0, c1, c2, c3]) = (along(i), curve);
        let (u, lean) = (1.0 - at, part / 3.0 / (end(after(i)) - along(before(i))));
        mix([
            (c0, -u * u * part),
            (c1, (u * u - 2.0 * u * at) * part),
            (c2, (2.0 * u * at - at * at) * part),
            (c3, at * at * part),
            (moved(after(i)), lean),
            (moved(before(i)), -lean),
        ])
    };
    let side = |i: usize, handle: Point| match (own(i), curved(i)) {
        (true, _) => mix([(handle, part)]),
        (false, true) => tangent(i),
        (false, false) => Point { x: 0.0, y: 0.0 },
    };
    let (p, q) = (points[i], points[next]);
    let (c1, c2) = (side(i, ha), side(next, hb));
    bezier(
        [
            p,
            mix([(p, 1.0), (c1, 1.0)]),
            mix([(q, 1.0), (c2, -1.0)]),
            q,
        ],
        t,
    )
}

fn mix<const N: usize>(parts: [(Point, f32); N]) -> Point {
    parts
        .iter()
        .fold(Point { x: 0.0, y: 0.0 }, |sum, (p, by)| Point {
            x: sum.x + p.x * by,
            y: sum.y + p.y * by,
        })
}

fn bezier([a, c1, c2, b]: [Point; 4], t: f32) -> Point {
    let u = 1.0 - t;
    mix([
        (a, u * u * u),
        (c1, 3.0 * u * u * t),
        (c2, 3.0 * u * t * t),
        (b, t * t * t),
    ])
}

/// Notes in `added` (see [`curve_at`]) a new point of an outline of `n`, `along` the line from point `after`, which was
/// `bent` or not.
pub(super) fn note_added(
    added: &mut Vec<f32>,
    n: usize,
    after: usize,
    along: f32,
    bent: bool,
) -> Result<()> {
    if added.is_empty() && !bent {
        return Ok(());
    }
    added.resize(n, 0.0);
    let start = added[after];
    let stop = match added[(after + 1) % n] {
        0.0 => 1.0,
        stop => stop,
    };
    let at = start + (stop - start) * along;
    if at <= start || at >= stop {
        return Err(ProjectError::Invalid("no room for another point".into()));
    }
    added.insert(after + 1, at);
    Ok(())
}

/// What is left of `added` without the points at `gone`. The points added on both sides of one that is taken away are
/// on one line from then on.
pub(super) fn forget_added(added: &mut Vec<f32>, gone: &[usize]) {
    for at in (0..added.len()).rev().filter(|at| gone.contains(at)) {
        if added[at] == 0.0 {
            let n = added.len();
            let run = |step: usize| {
                let beside = (1..n).map(move |k| (at + k * step) % n);
                beside.take_while(|&i| added[i] != 0.0).collect::<Vec<_>>()
            };
            let (next, last) = (run(1), run(n - 1));
            next.into_iter()
                .for_each(|i| added[i] = 0.5 + added[i] / 2.0);
            last.into_iter().for_each(|i| added[i] /= 2.0);
        }
        added.remove(at);
    }
    // Too few points of its own make no curve, and none added needs no note.
    let own = added.iter().filter(|along| **along == 0.0).count();
    if own < 3 || own == added.len() {
        added.clear();
    }
}

pub(super) fn valid_added(added: &[f32], points: usize) -> bool {
    added.is_empty()
        || added.len() == points
            && added.iter().all(|along| (0.0..1.0).contains(along))
            && added.iter().filter(|along| **along == 0.0).count() >= 3
            && (0..points).all(|i| {
                let next = added[(i + 1) % points];
                next == 0.0 || next > added[i]
            })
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
                added: Vec::new(),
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
                added,
                ..
            } = &mut masks[at];
            if points.len() >= MAX_MASK_POINTS || after >= points.len() {
                return Err(ProjectError::Invalid("no room for another point".into()));
            }
            let along = finite_or(along, 0.5).clamp(*ALONG.start(), *ALONG.end());
            let point = inside(curve_at(points, &|_| *smooth, added, after, along));
            note_added(added, points.len(), after, along, *smooth)?;
            points.insert(after + 1, point);
        }
        MaskOp::RemovePoints { id, points } => {
            let at = find(masks, &id)?;
            masks[at].points = without(&masks[at].points, &points)?;
            forget_added(&mut masks[at].added, &points);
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
            masks[at].added.clear();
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
        if !valid_added(&mask.added, mask.points.len()) {
            return invalid("the added points of a mask are wrong");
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

    /// Four points of an uneven smooth outline, near an ellipse.
    fn uneven() -> Mask {
        Mask {
            id: "m".into(),
            name: "Mask 1".into(),
            points: [(0.5, 0.4), (0.8, 0.45), (0.55, 0.6), (0.2, 0.5)]
                .map(|(x, y)| Point { x, y })
                .to_vec(),
            invert: false,
            hidden: false,
            smooth: true,
            added: Vec::new(),
        }
    }

    fn edited(mut mask: Mask, op: MaskOp) -> Mask {
        let mut masks = vec![mask];
        edit_masks(&mut masks, op, String::new).unwrap();
        validate_masks(&masks).unwrap();
        mask = masks.remove(0);
        mask
    }

    fn with_point(mask: Mask, after: usize, along: f32) -> Mask {
        let id = "m".into();
        edited(mask, MaskOp::AddPoint { id, after, along })
    }

    fn line(mask: &Mask, i: usize) -> Vec<Point> {
        let at = |t: u8| curve_at(&mask.points, &|_| true, &mask.added, i, f32::from(t) / 8.0);
        (0..=8).map(at).collect()
    }

    /// How far the outline of `a` is from that of `b` at most.
    fn apart(a: &Mask, b: &Mask) -> f32 {
        let of = |mask: &Mask| -> Vec<Point> {
            let n = mask.points.len();
            let all = (0..n * 200).map(|k| (k / 200, (k % 200) as f32 / 200.0));
            all.map(|(i, t)| curve_at(&mask.points, &|_| true, &mask.added, i, t))
                .collect()
        };
        let b = of(b);
        of(a)
            .iter()
            .map(|p| {
                let far = b.iter().map(|q| (p.x - q.x).hypot(p.y - q.y));
                far.fold(f32::MAX, f32::min)
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_point_added_to_a_smooth_line_should_leave_the_outline_as_it_was() {
        // The places that are compared are up to 0.002 apart.
        for along in [0.0, 0.05, 0.5, 0.8, 1.0] {
            for after in 0..4 {
                let more = with_point(uneven(), after, along);
                assert!(apart(&more, &uneven()) < 0.0015, "{after} {along}");
                let (id, points) = ("m".into(), vec![after + 1]);
                let back = edited(more, MaskOp::RemovePoints { id, points });
                assert_eq!(back, uneven());
            }
        }
        // And more of them, beside each other and between the last point and the first.
        let more = [(3, 0.5), (0, 0.3), (0, 0.5), (1, 0.05), (6, 0.7)];
        let more = more.into_iter().fold(uneven(), |mask, (after, along)| {
            with_point(mask, after, along)
        });
        assert!(apart(&more, &uneven()) < 0.0015);
        // Without a point of its own, those beside it are all on the line from the one before to the one after.
        let (id, points) = ("m".into(), vec![4]);
        let fewer = edited(more, MaskOp::RemovePoints { id, points });
        assert_eq!(fewer.added.iter().filter(|a| **a == 0.0).count(), 3);
        let mut wrong = vec![fewer];
        wrong[0].added.pop();
        assert!(validate_masks(&wrong).is_err());
    }

    #[test]
    fn a_point_added_near_another_should_be_dragged_without_bending_the_lines_beside() {
        let mut mask = with_point(uneven(), 1, 0.05);
        let before = [line(&mask, 0), line(&mask, 3), line(&mask, 4)];
        mask.points[2] = Point { x: 0.5, y: 0.5 };
        assert_eq!(before, [line(&mask, 0), line(&mask, 3), line(&mask, 4)]);
        // Nothing runs away from where the points are.
        let near = |p: &Point| (0.15..0.85).contains(&p.x) && (0.35..0.65).contains(&p.y);
        assert!(mask.outline().iter().all(near));
        // One more on the line that was dragged moves it little, far as this was.
        let off = apart(&with_point(mask.clone(), 2, 0.5), &mask);
        assert!(off < 0.015, "{off}");
    }
}
