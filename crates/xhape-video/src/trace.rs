//! How far each pixel is from the edge of a free-form slice, and where along it, for the generators that draw slices.

type Spot = (f32, f32);

/// The pieces a rounded corner is drawn in.
const ROUND: usize = 6;

/// The pixels round a closed outline, in a picture.
pub(crate) struct Trace {
    /// Where its top left pixel is in the picture, and its size.
    pub at: (u32, u32),
    pub width: u32,
    pub perimeter: f32,
    /// A row after the other: the distance to the edge, negative inside, and how far along the edge, clockwise from
    /// its first point, the nearest place is. Farther than asked for the distance is infinite.
    pub pixels: Vec<Spot>,
}

/// The pixels of a picture of `size` in the outline `points`, or as far as `reach` from it. `radius` rounds its
/// corners.
pub(crate) fn trace(points: &[Spot], radius: f32, reach: f32, (w, h): (u32, u32)) -> Option<Trace> {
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
    let clamp = |v: f32, max: u32| v.clamp(0.0, max as f32) as u32;
    let (xa, xb) = (clamp(from.0 - reach, w), clamp((to.0 + reach).ceil(), w));
    let (ya, yb) = (clamp(from.1 - reach, h), clamp((to.1 + reach).ceil(), h));
    if xa >= xb || ya >= yb {
        return None;
    }
    let (width, height) = ((xb - xa) as usize, (yb - ya) as usize);
    let mut pixels = vec![(f32::INFINITY, 0.0); width * height];
    let mut crossings: Vec<Vec<f32>> = vec![Vec::new(); height];
    let mut along = 0.0;
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        if length <= 1e-6 {
            continue;
        }
        let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
        for y in clamp(top - reach, h).max(ya)..clamp((bottom + reach).ceil(), h).min(yb) {
            let py = y as f32 + 0.5;
            let row = (y - ya) as usize;
            if (a.1 > py) != (b.1 > py) {
                crossings[row].push(a.0 + (py - a.1) / dy * dx);
            }
            // Only the piece of the line within reach of this row counts for it.
            let (left, right) = if dy.abs() < 1e-3 {
                (a.0.min(b.0), a.0.max(b.0))
            } else {
                let x = |y: f32| a.0 + ((y.clamp(top, bottom) - a.1) / dy).clamp(0.0, 1.0) * dx;
                let (p, q) = (x(py - reach), x(py + reach));
                (p.min(q), p.max(q))
            };
            for x in clamp(left - reach, w).max(xa)..clamp((right + reach).ceil(), w).min(xb) {
                let (px, qy) = (x as f32 + 0.5 - a.0, py - a.1);
                let t = ((px * dx + qy * dy) / (length * length)).clamp(0.0, 1.0);
                let d = (px - dx * t).hypot(qy - dy * t);
                let pixel = &mut pixels[row * width + (x - xa) as usize];
                if d < pixel.0 {
                    *pixel = (d, along + t * length);
                }
            }
        }
        along += length;
    }
    for (row, crossed) in crossings.iter_mut().enumerate() {
        crossed.sort_by(f32::total_cmp);
        for pair in crossed.as_chunks::<2>().0 {
            let inside = |x: f32| clamp((x - 0.5).ceil(), xb).max(xa) - xa;
            for pixel in
                &mut pixels[row * width..][inside(pair[0]) as usize..inside(pair[1]) as usize]
            {
                pixel.0 = -pixel.0;
            }
        }
    }
    Some(Trace {
        at: (xa, ya),
        width: xb - xa,
        perimeter: along.max(f32::EPSILON),
        pixels,
    })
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
        if !cut.is_finite() || cut < 0.05 {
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
