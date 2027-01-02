//! Pictures of bars, lines and particles over a clear background, kept as what to draw: a GPU draws them at any size,
//! and [`Shapes::rgba_into`] draws the same on the CPU where there is none.

use std::ops::Range;

/// A place in a picture, in its pixels.
pub type Spot = (f32, f32);

/// How wide and high the tiles are that a picture of dots is drawn in, at least: each goes only through the dots near it.
const TILE: f32 = 32.0;

/// A picture `size` pixels wide and high.
#[derive(Debug, PartialEq)]
pub struct Shapes {
    pub size: (u32, u32),
    pub what: What,
}

/// None of its places is a NaN.
impl Eq for Shapes {}

#[derive(Debug, PartialEq)]
pub enum What {
    /// Where they overlap, the most solid shows.
    Marks(Vec<Mark>, Paint),
    /// Where they overlap they add up, as lights do, their colours by their weight.
    Dots(Vec<Dot>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    /// An upright rectangle: its left, top, right and bottom.
    Block([f32; 4]),
    /// The straight line from one place to another, `half` to each side, with round ends.
    Line { ends: [Spot; 2], half: f32 },
}

/// The colour of the marks at each place: between two, by how far it is from `middle`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub colours: [[u8; 3]; 2],
    pub middle: Spot,
    /// How much each axis counts in the distance.
    pub axes: Spot,
    /// How far the first colour reaches, and how much farther the second starts.
    pub inner: f32,
    pub reach: f32,
}

/// A particle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dot {
    pub middle: Spot,
    pub radius: f32,
    /// Over how many pixels its edge fades.
    pub edge: f32,
    /// How solid it is, 0 to 1.
    pub strong: f32,
    pub colour: [u8; 3],
}

/// A part of a picture of dots, with those that may touch it: `count` from `first`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// Its left, top, right and bottom, in whole pixels.
    pub area: [u32; 4],
    pub first: u32,
    pub count: u32,
}

impl Shapes {
    /// The picture as RGBA, `width` x `height` pixels, which are [`Self::size`].
    pub fn rgba_into(&self, width: u32, height: u32, out: &mut Vec<u8>) {
        out.clear();
        out.resize(width as usize * height as usize * 4, 0);
        if (width, height) != self.size || out.is_empty() {
            return;
        }
        let pixels = out.as_chunks_mut::<4>().0;
        match &self.what {
            What::Marks(marks, paint) => {
                let mut mask = Mask {
                    width,
                    height,
                    alpha: vec![0; pixels.len()],
                };
                for mark in marks {
                    match *mark {
                        Mark::Block(area) => mask.block(area),
                        Mark::Line { ends: [a, b], half } => mask.line(a, b, half),
                    }
                }
                mask.paint(paint, pixels);
            }
            What::Dots(dots) => {
                let (tiles, dots) = tiles(dots, self.size);
                for tile in tiles {
                    let dots = &dots[tile.first as usize..][..tile.count as usize];
                    let [left, top, right, bottom] = tile.area;
                    for y in top..bottom {
                        for x in left..right {
                            pixels[y as usize * width as usize + x as usize] =
                                lit(dots, (x as f32 + 0.5, y as f32 + 0.5));
                        }
                    }
                }
            }
        }
    }
}

/// The colour `along` of the way from one to another.
pub fn between([a, b]: [[u8; 3]; 2], along: f32) -> [u8; 3] {
    let along = along.clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        let (a, b) = (f32::from(a[i]), f32::from(b[i]));
        (a + (b - a) * along + 0.5) as u8
    })
}

/// Cuts a picture of `dots` in tiles, leaving out the empty ones, and answers the dots of each, in their order.
pub fn tiles(dots: &[Dot], (width, height): (u32, u32)) -> (Vec<Tile>, Vec<Dot>) {
    // So a big dot is in a few tiles, not in hundreds.
    let side = dots.iter().map(|dot| dot.radius).fold(TILE, f32::max) as u32;
    let across = width.div_ceil(side) as usize;
    let each = |dot: &Dot| {
        let (x, y) = dot.middle;
        // One more pixel than it touches takes its colour, see `lit`.
        let out = dot.radius + 2.0;
        let cells = |r: Range<u32>| {
            if r.is_empty() {
                0..0
            } else {
                r.start / side..r.end.div_ceil(side)
            }
        };
        let columns = cells(touched(x - out, x + out, width));
        let rows = cells(touched(y - out, y + out, height));
        rows.flat_map(move |row| {
            columns
                .clone()
                .map(move |column| row as usize * across + column as usize)
        })
    };
    // Where the dots of each tile start, once counted.
    let mut starts = vec![0; across * height.div_ceil(side) as usize + 1];
    for cell in dots.iter().flat_map(each) {
        starts[cell + 1] += 1;
    }
    for cell in 1..starts.len() {
        starts[cell] += starts[cell - 1];
    }
    let mut sorted = vec![Dot::default(); starts[starts.len() - 1]];
    let mut next = starts.clone();
    for dot in dots {
        for cell in each(dot) {
            sorted[next[cell]] = *dot;
            next[cell] += 1;
        }
    }
    let tiles = starts
        .windows(2)
        .enumerate()
        .filter(|(_, at)| at[0] < at[1]);
    let tiles = tiles.map(|(cell, at)| {
        let (left, top) = ((cell % across) as u32 * side, (cell / across) as u32 * side);
        Tile {
            area: [
                left,
                top,
                (left + side).min(width),
                (top + side).min(height),
            ],
            first: at[0] as u32,
            count: (at[1] - at[0]) as u32,
        }
    });
    (tiles.collect(), sorted)
}

/// The pixel whose middle is `(x, y)`, where `dots` are. `shapes.wgsl` of the renderer does the same.
fn lit(dots: &[Dot], (x, y): Spot) -> [u8; 4] {
    let (mut colour, mut alpha) = ([0.0; 3], 0.0);
    for dot in dots {
        let (dx, dy) = (x - dot.middle.0, y - dot.middle.1);
        // What is clear just beside it takes its colour, for a screen that stretches the picture to mix.
        let out = dot.radius + 2.0;
        if dx * dx + dy * dy >= out * out {
            continue;
        }
        let away = distance(dx, dy);
        let cover = ((dot.radius + 0.5 - away) / dot.edge).clamp(0.0, 1.0) * dot.strong;
        let sum = alpha + cover;
        if cover > 0.0 {
            for (c, new) in colour.iter_mut().zip(dot.colour) {
                *c = (*c * alpha + f32::from(new) * cover) / sum;
            }
            alpha = sum.min(1.0);
        } else if alpha == 0.0 {
            colour = dot.colour.map(f32::from);
        }
    }
    let [r, g, b] = colour.map(|c| (c + 0.5) as u8);
    [r, g, b, solid(alpha)]
}

/// The pixels, of `max`, that `start..end` touches.
fn touched(start: f32, end: f32, max: u32) -> Range<u32> {
    let clamp = |v: f32| v.clamp(0.0, max as f32) as u32;
    clamp(start.floor())..clamp(end.ceil())
}

/// The share `cover` of a pixel as its alpha.
fn solid(cover: f32) -> u8 {
    // Not `round`, a call for every pixel on processors without its instruction.
    (cover.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// How far `(x, y)` is from the origin; `hypot` guards against numbers no picture has, slowly.
fn distance(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// How solid each pixel of a picture of marks is. `shapes.wgsl` of the renderer does the same.
struct Mask {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

impl Mask {
    fn put(&mut self, x: u32, y: u32, cover: f32) {
        let at = &mut self.alpha[y as usize * self.width as usize + x as usize];
        *at = (*at).max(solid(cover));
    }

    fn block(&mut self, [left, top, right, bottom]: [f32; 4]) {
        // How much of the pixel from `at` lies inside.
        let cover = |at: u32, start: f32, end: f32| {
            ((at as f32 + 1.0).min(end) - (at as f32).max(start)).clamp(0.0, 1.0)
        };
        for y in touched(top, bottom, self.height) {
            let row = cover(y, top, bottom);
            for x in touched(left, right, self.width) {
                self.put(x, y, row * cover(x, left, right));
            }
        }
    }

    fn line(&mut self, a: Spot, b: Spot, half: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let square = dx * dx + dy * dy;
        let out = half + 1.0;
        for y in touched(a.1.min(b.1) - out, a.1.max(b.1) + out, self.height) {
            let py = y as f32 + 0.5;
            let (mut start, mut end) = (a.0.min(b.0) - out, a.0.max(b.0) + out);
            if dy.abs() > 0.01 {
                // Only the part of the row near the line, which a long slanted one crosses quickly.
                let middle = a.0 + (py - a.1) * dx / dy;
                let reach = out * square.sqrt() / dy.abs();
                start = start.max(middle - reach);
                end = end.min(middle + reach);
            }
            for x in touched(start, end, self.width) {
                let px = x as f32 + 0.5;
                let along = if square > 0.0 {
                    (((px - a.0) * dx + (py - a.1) * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let away = distance(px - a.0 - along * dx, py - a.1 - along * dy);
                self.put(x, y, half + 0.5 - away);
            }
        }
    }

    fn paint(&self, paint: &Paint, pixels: &mut [[u8; 4]]) {
        let (middle, axes) = (paint.middle, paint.axes);
        let width = self.width as usize;
        let rows = pixels.chunks_exact_mut(width);
        for (y, (row, alphas)) in rows.zip(self.alpha.chunks_exact(width)).enumerate() {
            let down = (y as f32 + 0.5 - middle.1) * axes.1;
            for (x, (pixel, &alpha)) in row.iter_mut().zip(alphas).enumerate() {
                if alpha > 0 {
                    let away = distance((x as f32 + 0.5 - middle.0) * axes.0, down);
                    let along = (away - paint.inner) / paint.reach;
                    let [r, g, b] = between(paint.colours, along);
                    *pixel = [r, g, b, alpha];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dot_should_be_in_the_tiles_it_touches_once_and_in_order() {
        let dot = |x, y, radius| Dot {
            middle: (x, y),
            radius,
            edge: 1.0,
            strong: 1.0,
            colour: [255; 3],
        };
        let size = (100, 70);
        let all = [
            dot(10.0, 10.0, 3.0),
            dot(32.0, 32.0, 4.0),
            dot(-20.0, 10.0, 5.0),
            dot(99.0, 69.0, 2.0),
            dot(12.0, 12.0, 3.0),
        ];
        let (tiles, dots) = tiles(&all, size);
        let of = |left, top| {
            let tile = tiles.iter().find(|t| t.area[..2] == [left, top]);
            tile.map_or(&[][..], |t| &dots[t.first as usize..][..t.count as usize])
        };
        assert_eq!(of(0, 0), [all[0], all[1], all[4]]);
        for (left, top) in [(32, 0), (0, 32), (32, 32)] {
            assert_eq!(of(left, top), [all[1]]);
        }
        assert_eq!(of(96, 64), [all[3]]);
        assert_eq!(tiles.iter().map(|t| t.count).sum::<u32>(), 8, "{tiles:?}");
        assert!(tiles.iter().all(|t| t.area[2] <= 100 && t.area[3] <= 70));
        // Cutting it does not show.
        let whole = |side: f32| {
            let mut all = all.to_vec();
            // Its size makes the tiles larger.
            all.push(dot(-900.0, -900.0, side));
            let mut out = Vec::new();
            let what = What::Dots(all);
            Shapes { size, what }.rgba_into(size.0, size.1, &mut out);
            let seen = out.as_chunks::<4>().0.iter();
            seen.map(|p| if p[3] > 0 { *p } else { [0; 4] })
                .collect::<Vec<_>>()
        };
        assert_eq!(whole(1.0), whole(200.0));
    }
}
