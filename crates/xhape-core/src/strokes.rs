//! Pictures of lines and fills along the edges of slices, kept as what to draw: a GPU draws them at any size from
//! [`Strokes::rows`], and [`Strokes::rgba_into`] draws the same on the CPU where there is none.

use std::f32::consts::FRAC_PI_2;

mod trace;

use trace::Trace;

/// A place in a picture, in its pixels.
pub type Spot = (f32, f32);

/// How high the strips are that a GPU draws a piece in: each goes only through the lines near it.
const STRIP: u32 = 32;

/// A picture of one colour over a clear background. Where its pieces overlap, the most opaque shows.
#[derive(Debug, PartialEq)]
pub struct Strokes {
    colour: [u8; 3],
    size: (u32, u32),
    pieces: Vec<Piece>,
}

/// None of its places is a NaN.
impl Eq for Strokes {}

/// What is drawn of one slice.
#[derive(Debug, PartialEq)]
struct Piece {
    trace: Trace,
    place: Place,
    stroke: Stroke,
}

/// A slice's part of the picture, in its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub middle: Spot,
    /// Half of its sides.
    pub half: Spot,
    /// The sine and cosine of its clockwise turn.
    pub turn: (f32, f32),
}

/// How a slice is drawn, in the pixels of the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// Where the line is, as distances from the edge of the slice, negative inside. `None` draws only the fill.
    pub band: Option<(f32, f32)>,
    pub radius: f32,
    /// How opaque the inside is, 0 to 1.
    pub fill: f32,
    /// How much is drawn: the share of the perimeter, or of the slice for a sweep.
    pub length: f32,
    /// The parts of the perimeter drawn, two at most, as where each starts and how long it is, in fractions of
    /// it, clockwise from the start; a part may start before 0 or past 1 and wraps.
    pub arcs: Vec<(f32, f32)>,
    /// The bands that sweep across the slice instead, if they do: two at most, along the same sides.
    pub sweeps: Vec<Sweep>,
}

/// A band that sweeps across a slice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sweep {
    pub vertical: bool,
    pub reverse: bool,
    /// Where the band starts, as a fraction of the slice; it is [`Stroke::length`] long.
    pub start: f32,
}

/// A strip of a piece, as a GPU takes it: `strokes.wgsl` of the renderer names the same fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    /// Its left, top, right and bottom, in pixels.
    pub area: [f32; 4],
    /// The first of its lines and how many there are.
    pub lines: [u32; 2],
    /// The line's band, the fill and the perimeter.
    pub band: [f32; 4],
    pub middle_half: [f32; 4],
    /// The turn, the length, and what is drawn: 0 all of the line, 1 or 2 its arcs, 3 or 4 one or two sweeps across, and
    /// 5 or 6 down.
    pub turn: [f32; 4],
    /// The start and the length of each arc, or the start of each sweep and 1 when it is reversed.
    pub parts: [f32; 4],
}

/// A line of an edge, as a GPU takes it: both ends, and how far along the edge it starts.
pub type Side = [f32; 8];

impl Strokes {
    pub fn new(colour: [u8; 3], size: (u32, u32)) -> Self {
        Self {
            colour,
            size,
            pieces: Vec::new(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn colour(&self) -> [u8; 3] {
        self.colour
    }

    /// Adds the slice at `place`, drawn as `stroke` along `shape`: places from 0 to 1 along its sides, or none for a
    /// slice with four corners.
    pub fn add(&mut self, place: Place, shape: &[Spot], stroke: Stroke) {
        if !(place.half.0 > 0.0 && place.half.1 > 0.0) || stroke.length <= 0.0 {
            return;
        }
        let reach = stroke
            .band
            .map_or(1.0, |(inner, outer)| outer.max(-inner) + 1.0);
        let (edge, radius) = if shape.is_empty() {
            (place.rectangle(stroke.radius), 0.0)
        } else {
            (place.path(shape), stroke.radius)
        };
        if let Some(trace) = Trace::new(&edge, radius, reach, self.size) {
            self.pieces.push(Piece {
                trace,
                place,
                stroke,
            });
        }
    }

    /// The picture as RGBA, `width` x `height` pixels, which are [`Self::size`].
    pub fn rgba_into(&self, width: u32, height: u32, out: &mut Vec<u8>) {
        let [r, g, b] = self.colour;
        out.clear();
        out.resize(width as usize * height as usize * 4, 0);
        let pixels = out.as_chunks_mut::<4>().0;
        pixels.fill([r, g, b, 0]);
        if (width, height) != self.size {
            return;
        }
        for piece in &self.pieces {
            piece.draw(pixels, width);
        }
    }

    /// What a GPU draws the picture from: the strips, and the lines they go through.
    pub fn rows(&self) -> (Vec<Row>, Vec<Side>) {
        let (mut rows, mut sides) = (Vec::new(), Vec::new());
        for piece in &self.pieces {
            piece.rows(&mut rows, &mut sides);
        }
        (rows, sides)
    }
}

impl Place {
    /// The point `(x, y)` of the picture from the middle, along the slice's own sides.
    fn local(&self, x: f32, y: f32) -> Spot {
        let (dx, dy) = (x - self.middle.0, y - self.middle.1);
        let (sin, cos) = self.turn;
        (dx * cos + dy * sin, -dx * sin + dy * cos)
    }

    /// The opposite of [`Self::local`].
    fn spot(&self, (u, v): Spot) -> Spot {
        let (sin, cos) = self.turn;
        (
            self.middle.0 + u * cos - v * sin,
            self.middle.1 + u * sin + v * cos,
        )
    }

    /// The places of `shape`, from 0 to 1 along the slice's sides, in the picture.
    fn path(&self, shape: &[Spot]) -> Vec<Spot> {
        let (hx, hy) = self.half;
        shape
            .iter()
            .map(|(x, y)| self.spot(((x - 0.5) * 2.0 * hx, (y - 0.5) * 2.0 * hy)))
            .collect()
    }

    /// The edge of the slice with its corners rounded by `radius`, clockwise from where its top side starts.
    fn rectangle(&self, radius: f32) -> Vec<Spot> {
        let (hx, hy) = self.half;
        let r = radius.min(hx).min(hy).max(0.0);
        let (a, b) = (hx - r, hy - r);
        // So many lines to a corner that none is a twentieth of a pixel off its arc.
        let steps = (2.5 * r.sqrt()).ceil() as u32;
        let mut edge = vec![self.spot((-a, -hy))];
        for (corner, (x, y)) in [(a, -b), (a, b), (-a, b), (-a, -b)].into_iter().enumerate() {
            edge.extend((0..=steps).map(|step| {
                let t = (corner as f32 - 1.0 + step as f32 / steps.max(1) as f32) * FRAC_PI_2;
                self.spot((x + r * t.cos(), y + r * t.sin()))
            }));
        }
        edge
    }
}

impl Piece {
    /// Draws it into `pixels`, a picture `width` pixels wide, keeping the most opaque of what is there and what it draws.
    fn draw(&self, pixels: &mut [[u8; 4]], width: u32) {
        let fill = (self.stroke.fill.clamp(0.0, 1.0) * 255.0).round() as u8;
        // What the pixels farther inside than the trace reaches are worth, when that is the same for all of them.
        let deep = self.stroke.sweeps.is_empty().then_some(fill);
        self.trace.rows(|y, from, distances| {
            let to = &mut pixels[y as usize * width as usize + from as usize..][..distances.len()];
            for ((x, [.., alpha]), &(d, along)) in to.iter_mut().enumerate().zip(distances) {
                if d == f32::INFINITY {
                    continue;
                }
                if let (Some(deep), true) = (deep, d == f32::NEG_INFINITY) {
                    *alpha = (*alpha).max(deep);
                } else {
                    let (x, y) = ((from as usize + x) as f32 + 0.5, y as f32 + 0.5);
                    let cover = self.cover(d, along, self.place.local(x, y));
                    *alpha = (*alpha).max((cover * 255.0).round() as u8);
                }
            }
        });
    }

    /// How much of a pixel is drawn: one `d` from the edge (negative inside), nearest to it `along` from its start, at
    /// `(u, v)` from the slice's middle along its sides. `strokes.wgsl` does the same.
    fn cover(&self, d: f32, along: f32, (u, v): Spot) -> f32 {
        let stroke = &self.stroke;
        let perimeter = self.trace.perimeter;
        let mut line = stroke.band.map_or(0.0, |(inner, outer)| {
            (outer - d + 0.5).clamp(0.0, 1.0) * (d - inner + 0.5).clamp(0.0, 1.0)
        });
        if stroke.sweeps.is_empty() && stroke.length < 1.0 && line > 0.0 {
            line *= stroke
                .arcs
                .iter()
                .map(|&(start, length)| {
                    let past = along / perimeter - start;
                    let past = (past - past.floor()) * perimeter;
                    (past + 0.5).clamp(0.0, 1.0) * (length * perimeter - past + 0.5).clamp(0.0, 1.0)
                })
                .fold(0.0, f32::max);
        }
        let cover = line.max((0.5 - d).clamp(0.0, 1.0) * stroke.fill);
        if stroke.sweeps.is_empty() {
            return cover;
        }
        let (hx, hy) = self.place.half;
        let band = stroke.sweeps.iter().map(|sweep| {
            let (half, at) = if sweep.vertical { (hy, v) } else { (hx, u) };
            let size = 2.0 * half;
            let mut c = (at + half) / size;
            if sweep.reverse {
                c = 1.0 - c;
            }
            ((c - sweep.start) * size + 0.5).clamp(0.0, 1.0)
                * ((sweep.start + stroke.length - c) * size + 0.5).clamp(0.0, 1.0)
        });
        cover * band.fold(0.0, f32::max)
    }

    fn rows(&self, rows: &mut Vec<Row>, sides: &mut Vec<Side>) {
        let stroke = &self.stroke;
        let (middle, half, turn) = (self.place.middle, self.place.half, self.place.turn);
        let mut parts = [0.0; 4];
        let slots = parts.as_chunks_mut::<2>().0.iter_mut();
        let kind = if let Some(first) = stroke.sweeps.first() {
            for (slot, sweep) in slots.zip(&stroke.sweeps) {
                *slot = [sweep.start, f32::from(u8::from(sweep.reverse))];
            }
            stroke.sweeps.len().min(2) + if first.vertical { 4 } else { 2 }
        } else if stroke.length < 1.0 {
            for (slot, arc) in slots.zip(&stroke.arcs) {
                *slot = [arc.0, arc.1];
            }
            stroke.arcs.len().min(2)
        } else {
            0
        };
        // No pixel is in a band this far away.
        let band = stroke.band.unwrap_or((1e9, 1e9));
        self.trace.strips(STRIP, |area, lines| {
            let first = sides.len() as u32;
            sides.extend(lines);
            rows.push(Row {
                area,
                lines: [first, sides.len() as u32 - first],
                band: [band.0, band.1, stroke.fill, self.trace.perimeter],
                middle_half: [middle.0, middle.1, half.0, half.1],
                turn: [turn.0, turn.1, stroke.length, kind as f32],
                parts,
            });
        });
    }
}
