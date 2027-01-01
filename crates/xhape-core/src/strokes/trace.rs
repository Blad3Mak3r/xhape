//! How far each pixel is from the edge of a free-form slice, and where along it, for the generators that draw slices.

use std::ops::Range;

use super::{Side, Spot};

/// The pieces a rounded corner is drawn in.
const ROUND: usize = 6;

/// A closed outline in a picture, ready to say how far its pixels are from it.
#[derive(Debug, PartialEq)]
pub(super) struct Trace {
    lines: Vec<Line>,
    pub perimeter: f32,
    reach: f32,
    /// The rows and the columns of the picture it has pixels in.
    rows: Range<u32>,
    columns: Range<u32>,
}

#[derive(Debug, PartialEq)]
struct Line {
    from: Spot,
    to: Spot,
    /// Its direction, one long.
    way: Spot,
    length: f32,
    /// How far along the edge it starts.
    along: f32,
    /// How far past its start and its end a pixel within reach can still be nearest to it: where the edge turns
    /// there is a wedge that is over neither line.
    past: Spot,
}

fn clamp(v: f32, max: u32) -> u32 {
    v.clamp(0.0, max as f32) as u32
}

impl Trace {
    /// The outline `points` in a picture of `size`, for the pixels in it or as far as `reach` from it. `radius` rounds
    /// its corners.
    pub fn new(points: &[Spot], radius: f32, reach: f32, (w, h): (u32, u32)) -> Option<Self> {
        let n = points.len();
        let area: f32 = (0..n)
            .map(|i| {
                let (a, b) = (points[i], points[(i + 1) % n]);
                a.0 * b.1 - a.1 * b.0
            })
            .sum();
        let mut points = points.to_vec();
        if area < 0.0 {
            // Drawn the other way round: the same start, clockwise.
            points[1..].reverse();
        }
        let points = rounded(&points, radius);
        let (mut from, mut to) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for p in &points {
            from = (from.0.min(p.0), from.1.min(p.1));
            to = (to.0.max(p.0), to.1.max(p.1));
        }
        let columns = clamp(from.0 - reach, w)..clamp((to.0 + reach).ceil(), w);
        let rows = clamp(from.1 - reach, h)..clamp((to.1 + reach).ceil(), h);
        if columns.is_empty() || rows.is_empty() {
            return None;
        }
        let mut lines: Vec<Line> = Vec::with_capacity(points.len());
        let mut along = 0.0;
        for (i, &from) in points.iter().enumerate() {
            let to = points[(i + 1) % points.len()];
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let length = dx.hypot(dy);
            if length > 1e-6 {
                lines.push(Line {
                    from,
                    to,
                    way: (dx / length, dy / length),
                    length,
                    along,
                    past: (0.0, 0.0),
                });
                along += length;
            }
        }
        let n = lines.len();
        for i in 0..n {
            let next = (i + 1) % n;
            let (a, b) = (lines[i].way, lines[next].way);
            let back = a.0 * b.0 + a.1 * b.1 <= 0.0;
            let sine = if back {
                1.0
            } else {
                (a.0 * b.1 - a.1 * b.0).abs()
            };
            lines[i].past.1 = reach * sine + 1.0;
            lines[next].past.0 = reach * sine + 1.0;
        }
        Some(Self {
            lines,
            perimeter: along.max(f32::EPSILON),
            reach,
            rows,
            columns,
        })
    }

    /// Gives `each` the rows of the picture with pixels in the outline or within reach of it: the row, its first
    /// column and, for each pixel, the distance to the edge, negative inside, and how far along the edge, clockwise
    /// from its first point, the nearest place is. Farther than the reach the distance is infinite.
    pub fn rows(&self, mut each: impl FnMut(u32, u32, &[Spot])) {
        let (left, right) = (self.columns.start, self.columns.end);
        let mut pixels = vec![(f32::INFINITY, 0.0); (right - left) as usize];
        let mut crossed: Vec<f32> = Vec::new();
        for y in self.rows.clone() {
            pixels.fill((f32::INFINITY, 0.0));
            crossed.clear();
            let py = y as f32 + 0.5;
            for line in &self.lines {
                let (dx, dy) = line.way;
                let below = py - line.from.1;
                let end = line.to.1 - line.from.1;
                if below < end.min(0.0) - self.reach || below > end.max(0.0) + self.reach {
                    continue;
                }
                // The end of a line is the start of the next to the last bit, or a row would cross only one of them.
                if (line.from.1 > py) != (line.to.1 > py) {
                    crossed.push(line.from.0 + below / dy * dx);
                }
                // The columns both between the ends of the line and within reach of it: `x * slope + at` in a range.
                let mut span = (f32::MIN, f32::MAX);
                let mut keep = |slope: f32, at: f32, from: f32, to: f32| {
                    if slope.abs() < 1e-6 {
                        if at < from || at > to {
                            span = (f32::MAX, f32::MIN);
                        }
                    } else {
                        let (p, q) = ((from - at) / slope, (to - at) / slope);
                        span = (span.0.max(p.min(q)), span.1.min(p.max(q)));
                    }
                };
                keep(dx, below * dy, -line.past.0, line.length + line.past.1);
                keep(-dy, below * dx, -self.reach, self.reach);
                if span.0 > span.1 {
                    continue;
                }
                let from = clamp(line.from.0 + span.0 - 0.5, right).max(left);
                let to = clamp((line.from.0 + span.1 + 0.5).ceil(), right);
                for x in from..to {
                    let across = x as f32 + 0.5 - line.from.0;
                    let t = (across * dx + below * dy).clamp(0.0, line.length);
                    let (u, v) = (across - dx * t, below - dy * t);
                    let far = u * u + v * v;
                    let pixel = &mut pixels[(x - left) as usize];
                    if far < pixel.0 {
                        *pixel = (far, line.along + t);
                    }
                }
            }
            for pixel in &mut pixels {
                pixel.0 = pixel.0.sqrt();
            }
            crossed.sort_by(f32::total_cmp);
            for pair in crossed.as_chunks::<2>().0 {
                let inside = |x: f32| (clamp((x - 0.5).ceil(), right).max(left) - left) as usize;
                for pixel in &mut pixels[inside(pair[0])..inside(pair[1])] {
                    pixel.0 = -pixel.0;
                }
            }
            each(y, left, &pixels);
        }
    }

    /// Gives `each` the outline cut in strips `high` rows high, as their left, top, right and bottom and the lines that
    /// the distances of their pixels come from, if any of it is in them.
    pub fn strips(&self, high: u32, mut each: impl FnMut([f32; 4], Vec<Side>)) {
        for top in self.rows.clone().step_by(high as usize) {
            let bottom = (top + high).min(self.rows.end);
            let (from, to) = (top as f32 - self.reach, bottom as f32 + self.reach);
            let (mut left, mut right) = (self.columns.end as f32, self.columns.start as f32);
            let mut lines = Vec::new();
            for line in &self.lines {
                let (a, b) = (line.from, line.to);
                if a.1.max(b.1) >= from && a.1.min(b.1) <= to {
                    left = left.min((a.0.min(b.0) - self.reach).floor());
                    right = right.max((a.0.max(b.0) + self.reach).ceil());
                    lines.push([a.0, a.1, b.0, b.1, line.along, 0.0, 0.0, 0.0]);
                }
            }
            let left = left.max(self.columns.start as f32);
            let right = right.min(self.columns.end as f32);
            if left < right {
                each([left, top as f32, right, bottom as f32], lines);
            }
        }
    }
}

/// `points` with each corner rounded by `radius`, no farther along a side than its middle.
fn rounded(points: &[Spot], radius: f32) -> Vec<Spot> {
    if radius <= 0.0 {
        return points.to_vec();
    }
    let n = points.len();
    let mut out = Vec::with_capacity(n * (ROUND + 1));
    for (i, &p) in points.iter().enumerate() {
        let side = |q: Spot| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let length = dx.hypot(dy);
            ((dx / length, dy / length), length)
        };
        let ((a, before), (b, after)) = (side(points[(i + n - 1) % n]), side(points[(i + 1) % n]));
        // Half the angle of the corner: its tangent is the radius over how far the rounding goes along each side.
        let tangent = ((a.0 * b.1 - a.1 * b.0).abs() / (1.0 + a.0 * b.0 + a.1 * b.1)).abs();
        let cut = (radius / tangent).min(before / 2.0).min(after / 2.0);
        // A bend this slight is a piece of a curve, which is round as it is.
        if tangent < 0.1 || !cut.is_finite() || cut < 0.05 {
            out.push(p);
            continue;
        }
        let (from, to) = (
            (p.0 + a.0 * cut, p.1 + a.1 * cut),
            (p.0 + b.0 * cut, p.1 + b.1 * cut),
        );
        out.extend((0..=ROUND).map(|step| {
            let t = step as f32 / ROUND as f32;
            let (u, v, w) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            (
                u * from.0 + v * p.0 + w * to.0,
                u * from.1 + v * p.1 + w * to.1,
            )
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pixel_should_be_as_far_as_the_nearest_of_all_the_lines() {
        let round = |n: usize, inner: f32, r: f32| -> Vec<Spot> {
            (0..n)
                .map(|i| {
                    let t = std::f32::consts::TAU * i as f32 / n as f32 + 0.1;
                    let r = if i % 2 == 0 { r } else { r * inner };
                    (50.0 + r * t.cos(), 40.0 + r * t.sin())
                })
                .collect()
        };
        let (w, h) = (100, 80);
        // A star with sharp corners, one that leaves the picture, a smooth circle and a sliver.
        let shapes = [
            round(10, 0.4, 35.0),
            round(12, 0.5, 60.0),
            round(90, 1.0, 30.0),
            vec![(10.0, 10.0), (90.0, 12.0), (10.0, 14.0)],
        ];
        for (points, reach) in shapes.iter().flat_map(|p| [(p, 2.0), (p, 25.0)]) {
            let trace = Trace::new(points, 0.0, reach, (w, h)).unwrap();
            let mut seen = vec![f32::INFINITY; (w * h) as usize];
            trace.rows(|y, x, pixels| {
                for (i, (d, along)) in pixels.iter().enumerate() {
                    seen[(y * w + x) as usize + i] = *d;
                    assert!((0.0..=trace.perimeter * 1.0001).contains(along));
                }
            });
            for (i, &d) in seen.iter().enumerate() {
                let p = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
                let mut odd = false;
                let mut want = f32::INFINITY;
                for (i, &a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let (u, v) = (p.0 - a.0, p.1 - a.1);
                    let t = ((u * dx + v * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    want = want.min((u - dx * t).hypot(v - dy * t));
                    odd ^= (a.1 > p.1) != (b.1 > p.1) && u < v / dy * dx;
                }
                if want < reach - 0.01 {
                    assert!((d.abs() - want).abs() < 0.01, "{p:?}: {d} {want}");
                }
                if want > 0.01 && (d.is_finite() || odd) {
                    assert_eq!(d < 0.0, odd, "{p:?}: {d} {want}");
                }
            }
        }
    }
}
