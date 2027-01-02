//! The outlines of glyphs and how much of each pixel they cover.

use ab_glyph_rasterizer::{Point, Rasterizer};
use skrifa::GlyphId;
use skrifa::outline::{DrawSettings, OutlineGlyphCollection, OutlinePen};
use skrifa::prelude::{LocationRef, Size};

use crate::Face;

#[derive(Clone, Copy)]
enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// An outline in font units, with y up.
#[derive(Default)]
pub(crate) struct Path(Vec<Seg>);

impl OutlinePen for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::Move(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::Line(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(Seg::Quad(x1, y1, x, y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(Seg::Cubic(x1, y1, x2, y2, x, y));
    }
    fn close(&mut self) {
        self.0.push(Seg::Close);
    }
}

impl Path {
    /// The outline of a glyph; empty when it has none or it is broken.
    pub(crate) fn of(
        outlines: &OutlineGlyphCollection<'_>,
        place: LocationRef<'_>,
        glyph: GlyphId,
    ) -> Self {
        let mut path = Self::default();
        if let Some(outline) = outlines.get(glyph) {
            let settings = DrawSettings::unhinted(Size::unscaled(), place);
            if outline.draw(settings, &mut path).is_err() {
                path.0.clear();
            }
        }
        path
    }

    pub(crate) fn rect([x0, y0, x1, y1]: [f32; 4]) -> Self {
        Self(vec![
            Seg::Move(x0, y0),
            Seg::Line(x1, y0),
            Seg::Line(x1, y1),
            Seg::Line(x0, y1),
            Seg::Close,
        ])
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The sides of a box its points are in once `place` moved them: the least of x and y, then the most.
    pub(crate) fn bounds(&self, place: impl Fn(f32, f32) -> (f32, f32)) -> [f32; 4] {
        let none = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let points = self.0.iter().flat_map(|seg| match *seg {
            Seg::Move(x, y) | Seg::Line(x, y) => [Some((x, y)), None, None],
            Seg::Quad(x1, y1, x, y) => [Some((x1, y1)), Some((x, y)), None],
            Seg::Cubic(x1, y1, x2, y2, x, y) => [Some((x1, y1)), Some((x2, y2)), Some((x, y))],
            Seg::Close => [None; 3],
        });
        points.flatten().fold(none, |[l, b, r, t], (x, y)| {
            let (x, y) = place(x, y);
            [l.min(x), b.min(y), r.max(x), t.max(y)]
        })
    }

    /// How much of each pixel of a picture of `w` x `h` it covers, 0 to 1, with its points where `place` says.
    pub(crate) fn mask(
        &self,
        (w, h): (usize, usize),
        place: impl Fn(f32, f32) -> (f32, f32),
    ) -> Vec<f32> {
        let at = |x: f32, y: f32| {
            let (x, y) = place(x, y);
            Point { x, y }
        };
        let mut r = Rasterizer::new(w, h);
        let (mut start, mut pen) = (at(0.0, 0.0), at(0.0, 0.0));
        for seg in &self.0 {
            match *seg {
                Seg::Move(x, y) => {
                    // An open contour fills as if it were closed.
                    r.draw_line(pen, start);
                    start = at(x, y);
                    pen = start;
                }
                Seg::Line(x, y) => {
                    let to = at(x, y);
                    r.draw_line(pen, to);
                    pen = to;
                }
                Seg::Quad(x1, y1, x, y) => {
                    let to = at(x, y);
                    r.draw_quad(pen, at(x1, y1), to);
                    pen = to;
                }
                Seg::Cubic(x1, y1, x2, y2, x, y) => {
                    let to = at(x, y);
                    r.draw_cubic(pen, at(x1, y1), at(x2, y2), to);
                    pen = to;
                }
                Seg::Close => {
                    r.draw_line(pen, start);
                    pen = start;
                }
            }
        }
        r.draw_line(pen, start);
        let mut mask = vec![0.0; w * h];
        r.for_each_pixel(|i, c| mask[i] = c.clamp(0.0, 1.0));
        mask
    }
}

/// The coverage of a glyph, with its corner on whole pixels.
pub(crate) struct Ink {
    pub left: i64,
    pub top: i64,
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// `glyph` with its origin at `x`, `y` (down) and an em of `em` pixels; `None` when it has no outline.
pub(crate) fn ink(face: &Face, glyph: GlyphId, em: f32, [x, y]: [f32; 2]) -> Option<Ink> {
    let path = Path::of(&face.outlines, face.place, glyph);
    if path.is_empty() {
        return None;
    }
    let k = em / face.upem;
    let [left, bottom, right, top] = path.bounds(|x, y| (x, y));
    let (x0, y0) = ((x + left * k).floor(), (y - top * k).floor());
    let width = ((x + right * k).ceil() - x0) as usize;
    let height = ((y - bottom * k).ceil() - y0) as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let mask = path.mask((width, height), |px, py| (x + px * k - x0, y - py * k - y0));
    Some(Ink {
        left: x0 as i64,
        top: y0 as i64,
        width,
        height,
        bytes: mask.iter().map(|c| (c * 255.0).round() as u8).collect(),
    })
}
