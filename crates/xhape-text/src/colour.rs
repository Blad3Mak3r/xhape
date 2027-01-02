//! Colour glyphs: the pictures a font keeps for its emoji. Bitmaps (`CBDT`/`CBLC` as Noto Color
//! Emoji, `sbix` as Apple Color Emoji, both PNG) and layered vector glyphs (`COLR` v0 and v1, as
//! Segoe UI Emoji) are turned into a [`Tile`]: premultiplied RGBA at the size of the block's em.
//!
//! Shortcut: of the COLR v1 blend modes only the Porter-Duff ones are exact (the separable blends
//! such as Multiply draw as source-over); upgrade when a font needs them.

use skrifa::bitmap::{BitmapData, BitmapGlyph, Origin};
use skrifa::color::{Brush, Color, ColorPainter, ColorStop, CompositeMode, Extend, Transform};
use skrifa::metrics::BoundingBox;
use skrifa::prelude::Size;
use skrifa::{GlyphId, MetadataProvider};

use crate::outline::Path;
use crate::{Face, SMALL_EM};

/// Most pixels of a side a bitmap glyph may have, so a hostile font cannot ask for gigabytes.
const MAX_BITMAP: u32 = 2048;
/// The room round the em box a COLR glyph takes in a sheet of parts, in ems.
const MARGIN: f32 = 0.25;
/// The same for a side of what a COLR glyph paints.
const MAX_PAINTED: f32 = 4096.0;

/// A drawn colour glyph: premultiplied RGBA, with its top left corner `x` pixels right of the glyph
/// origin and `y` pixels below the baseline.
pub(crate) struct Tile {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    /// The left, top, right and bottom of the room it takes in a sheet of parts, from its origin; `None` for the picture's.
    pub room: Option<[f32; 4]>,
}

/// Whether the face has a colour picture of `glyph`.
pub(crate) fn has(face: &Face, glyph: GlyphId) -> bool {
    face.font
        .bitmap_strikes()
        .glyph_for_size(Size::new(SMALL_EM), glyph)
        .is_some()
        || face.font.color_glyphs().get(glyph).is_some()
}

/// The colour picture of `glyph` at an em of `em` pixels, if the face has one.
pub(crate) fn tile(face: &Face, glyph: GlyphId, em: f32) -> Option<Tile> {
    if em.is_nan() || em < 1.0 {
        return None;
    }
    let strikes = face.font.bitmap_strikes();
    if let Some(picture) = strikes.glyph_for_size(Size::new(em.round()), glyph)
        && let BitmapData::Png(png) = picture.data
    {
        return bitmap(&picture, png, em, face.upem);
    }
    colr(face, glyph, em)
}

// ---------------------------------------------------------------------------------------------
// Bitmaps

fn bitmap(image: &BitmapGlyph<'_>, png: &[u8], em: f32, upem: f32) -> Option<Tile> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let (sw, sh) = (info.width as usize, info.height as usize);
    if sw == 0 || sh == 0 || sw.max(sh) > MAX_BITMAP as usize {
        return None;
    }
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let channels = frame.color_type.samples();
    let source: Vec<[f32; 4]> = buffer[..frame.buffer_size()]
        .chunks_exact(channels)
        .map(|px| {
            let (rgb, a) = match *px {
                [g] => ([g; 3], 255),
                [g, a] => ([g; 3], a),
                [r, g, b] => ([r, g, b], 255),
                [r, g, b, a] => ([r, g, b], a),
                _ => ([0; 3], 0),
            };
            let a = f32::from(a) / 255.0;
            [
                f32::from(rgb[0]) * a,
                f32::from(rgb[1]) * a,
                f32::from(rgb[2]) * a,
                a * 255.0,
            ]
        })
        .collect();
    if source.len() < sw * sh {
        return None;
    }
    // The strike is drawn for `pixels_per_em`; the block wants `em`.
    let k = em / image.ppem_y.max(1.0);
    let side = MAX_BITMAP as usize;
    let dw = ((sw as f32 * k).round() as usize).clamp(1, side);
    let dh = ((sh as f32 * k).round() as usize).clamp(1, side);
    let (fx, fy) = (sw as f32 / dw as f32, sh as f32 / dh as f32);
    let mut rgba = vec![0u8; dw * dh * 4];
    // Box filter: each pixel is the mean of the source pixels it covers, so a shrunk emoji is smooth.
    for y in 0..dh {
        let (y0, y1) = span(y, fy, sh);
        for x in 0..dw {
            let (x0, x1) = span(x, fx, sw);
            let mut sum = [0.0f32; 4];
            for sy in y0..y1 {
                for px in &source[sy * sw + x0..sy * sw + x1] {
                    (0..4).for_each(|c| sum[c] += px[c]);
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            for c in 0..4 {
                rgba[(y * dw + x) * 4 + c] = (sum[c] / n).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    // How far the bottom of the picture is above the baseline.
    let under = match image.placement_origin {
        Origin::TopLeft => image.inner_bearing_y - sh as f32,
        Origin::BottomLeft => image.inner_bearing_y,
    };
    let at = |units: f32, pixels: f32| (units * em / upem + pixels * k).round() as i32;
    Some(Tile {
        x: at(image.bearing_x, image.inner_bearing_x),
        y: -(at(image.bearing_y, under) + dh as i32),
        w: dw,
        h: dh,
        rgba,
        room: None,
    })
}

/// The source pixels `from..to` that destination pixel `at` covers, never empty.
fn span(at: usize, step: f32, max: usize) -> (usize, usize) {
    let from = ((at as f32 * step).floor() as usize).min(max - 1);
    let to = (((at + 1) as f32 * step).ceil() as usize).clamp(from + 1, max);
    (from, to)
}

// ---------------------------------------------------------------------------------------------
// COLR

/// `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy)]
struct Affine([f32; 6]);

impl Affine {
    const ID: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// The transform that applies `inner` first, then `self`.
    fn then_after(self, inner: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [ia, ib, ic, id, ie, iff] = inner.0;
        Self([
            a * ia + c * ib,
            b * ia + d * ib,
            a * ic + c * id,
            b * ic + d * id,
            a * ie + c * iff + e,
            b * ie + d * iff + f,
        ])
    }

    fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
        Some(Self([
            ia,
            ib,
            ic,
            id,
            -(ia * e + ic * f),
            -(ib * e + id * f),
        ]))
    }
}

type Pixel = [f32; 4];

/// Where the glyph is being painted.
struct Place {
    /// Font units to canvas pixels.
    base: Affine,
    /// The transforms pushed by the glyph, in font units, each already joined with the ones below.
    pushed: Vec<Affine>,
}

impl Place {
    fn new(base: Affine) -> Self {
        Self {
            base,
            pushed: Vec::new(),
        }
    }

    fn device(&self) -> Affine {
        self.base
            .then_after(self.pushed.last().copied().unwrap_or(Affine::ID))
    }

    fn push(&mut self, t: Transform) {
        let outer = self.pushed.last().copied().unwrap_or(Affine::ID);
        self.pushed
            .push(outer.then_after(Affine([t.xx, t.yx, t.xy, t.yy, t.dx, t.dy])));
    }
}

/// The path a clip of a glyph's box is.
fn box_path(b: BoundingBox) -> Path {
    Path::rect([b.x_min, b.y_min, b.x_max, b.y_max])
}

/// A box of pixels: its left, top, right and bottom.
type Area = [usize; 4];

fn inside([l, t, r, b]: Area, [l2, t2, r2, b2]: Area) -> Area {
    let (l, t) = (l.max(l2), t.max(t2));
    [l, t, r.min(r2).max(l), b.min(b2).max(t)]
}

/// Values of the pixels of an area, so a small part of a glyph does not cost as much as all of it.
struct Patch<T> {
    area: Area,
    values: Vec<T>,
}

impl<T: Clone> Patch<T> {
    fn new(area: Area, value: T) -> Self {
        let [l, t, r, b] = area;
        Self {
            area,
            values: vec![value; (r - l) * (b - t)],
        }
    }

    /// The values of row `y` between the columns `from` and `to`, all of them in the area.
    fn row(&self, y: usize, [from, to]: [usize; 2]) -> &[T] {
        let start = self.start(y, from);
        &self.values[start..start + (to - from)]
    }

    fn row_mut(&mut self, y: usize, [from, to]: [usize; 2]) -> &mut [T] {
        let start = self.start(y, from);
        &mut self.values[start..start + (to - from)]
    }

    fn start(&self, y: usize, x: usize) -> usize {
        let [l, t, r, _] = self.area;
        (y - t) * (r - l) + x - l
    }
}

/// Finds the box of what a glyph paints.
struct Extent<'f> {
    face: &'f Face,
    place: Place,
    clips: Vec<[f32; 4]>,
    painted: Option<[f32; 4]>,
}

impl Extent<'_> {
    fn push_path(&mut self, path: &Path) {
        let m = self.place.device();
        let mut bounds = path.bounds(|x, y| m.apply(x, y));
        if let Some(&[l, t, r, b]) = self.clips.last() {
            let [l2, t2, r2, b2] = bounds;
            bounds = [l.max(l2), t.max(t2), r.min(r2), b.min(b2)];
        }
        self.clips.push(bounds);
    }
}

impl ColorPainter for Extent<'_> {
    fn push_transform(&mut self, t: Transform) {
        self.place.push(t);
    }
    fn pop_transform(&mut self) {
        self.place.pushed.pop();
    }
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        self.push_path(&Path::of(&self.face.outlines, self.face.place, glyph));
    }
    fn push_clip_box(&mut self, b: BoundingBox) {
        self.push_path(&box_path(b));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn fill(&mut self, _: Brush<'_>) {
        let Some(&[l, t, r, b]) = self.clips.last() else {
            return;
        };
        if l < r && t < b {
            let [l2, t2, r2, b2] = self.painted.unwrap_or([l, t, r, b]);
            self.painted = Some([l.min(l2), t.min(t2), r.max(r2), b.max(b2)]);
        }
    }
    fn push_layer(&mut self, _: CompositeMode) {}
    fn pop_layer(&mut self) {}
}

struct Paintbox<'f> {
    face: &'f Face,
    /// The colours of the font's first palette.
    palette: &'f [Color],
    place: Place,
    /// Coverage masks of the clips pushed, each already cut by the one below.
    clips: Vec<Patch<f32>>,
    /// Premultiplied pixels of the layers, the last being drawn on. The first is the whole canvas.
    layers: Vec<Patch<Pixel>>,
    modes: Vec<CompositeMode>,
}

impl Paintbox<'_> {
    /// The pixels that can be drawn on now.
    fn open(&self) -> Area {
        let canvas = self.layers.first().map_or([0; 4], |layer| layer.area);
        self.clips.last().map_or(canvas, |clip| clip.area)
    }

    fn push_path(&mut self, path: &Path) {
        let m = self.place.device();
        let [l, t, r, b] = path.bounds(|x, y| m.apply(x, y));
        let open = self.open();
        let area = inside(
            open,
            [l, t, r.ceil(), b.ceil()].map(|side| side.max(0.0) as usize),
        );
        let (w, h) = (area[2] - area[0], area[3] - area[1]);
        let mut mask = Patch::new([0; 4], 0.0);
        mask.area = area;
        if w > 0 && h > 0 {
            // What is left of the area still counts for the winding of what is in it.
            mask.values = path.mask((w, h), |x, y| {
                let (x, y) = m.apply(x, y);
                (
                    (x - area[0] as f32).clamp(0.0, w as f32),
                    y - area[1] as f32,
                )
            });
        }
        if let Some(below) = self.clips.last() {
            for y in area[1]..area[3] {
                let columns = [area[0], area[2]];
                let under = below.row(y, columns);
                for (m, b) in mask.row_mut(y, columns).iter_mut().zip(under) {
                    *m *= b;
                }
            }
        }
        self.clips.push(mask);
    }

    /// A colour of the palette, straight (not premultiplied). The text's own (0xFFFF) is not known here: it draws black.
    fn colour(&self, index: u16, alpha: f32) -> Pixel {
        let own = self.palette.get(usize::from(index));
        let [r, g, b, a] = own
            .map_or([0, 0, 0, 255], |c| [c.red, c.green, c.blue, c.alpha])
            .map(|v| f32::from(v) / 255.0);
        [r, g, b, a * alpha]
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<(f32, Pixel)> {
        stops
            .iter()
            .map(|s| (s.offset, self.colour(s.palette_index, s.alpha)))
            .collect()
    }

    /// The colour of a brush at any point of the glyph, straight.
    fn ink(&self, brush: &Brush<'_>) -> Box<dyn Fn(f32, f32) -> Pixel> {
        let (stops, extend) = match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => {
                let colour = self.colour(*palette_index, *alpha);
                return Box::new(move |_, _| colour);
            }
            Brush::LinearGradient {
                color_stops,
                extend,
                ..
            }
            | Brush::RadialGradient {
                color_stops,
                extend,
                ..
            }
            | Brush::SweepGradient {
                color_stops,
                extend,
                ..
            } => (self.stops(color_stops), *extend),
        };
        let along: Box<dyn Fn(f32, f32) -> Option<f32>> = match *brush {
            Brush::Solid { .. } => return Box::new(|_, _| [0.0; 4]),
            Brush::LinearGradient { p0, p1, .. } => {
                let (dx, dy) = (p1.x - p0.x, p1.y - p0.y);
                let long = dx * dx + dy * dy;
                Box::new(move |x, y| {
                    (long > 1e-9).then_some(((x - p0.x) * dx + (y - p0.y) * dy) / long)
                })
            }
            Brush::RadialGradient { c0, r0, c1, r1, .. } => {
                let (cx, cy, dr) = (c1.x - c0.x, c1.y - c0.y, r1 - r0);
                Box::new(move |x, y| {
                    let (ox, oy) = (x - c0.x, y - c0.y);
                    let a = cx * cx + cy * cy - dr * dr;
                    let b = ox * cx + oy * cy + r0 * dr;
                    let c = ox * ox + oy * oy - r0 * r0;
                    let valid = |s: f32| r0 + s * dr >= 0.0;
                    if a.abs() < 1e-9 {
                        (b.abs() > 1e-9)
                            .then_some(c / (2.0 * b))
                            .filter(|s| valid(*s))
                    } else if b * b - a * c >= 0.0 {
                        let root = (b * b - a * c).sqrt();
                        let (s1, s2) = ((b + root) / a, (b - root) / a);
                        [s1.max(s2), s1.min(s2)].into_iter().find(|s| valid(*s))
                    } else {
                        None
                    }
                })
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                ..
            } => Box::new(move |x, y| {
                // Clockwise, and the glyph's y points up.
                let angle = (c0.y - y).atan2(x - c0.x).to_degrees().rem_euclid(360.0);
                let long = end_angle - start_angle;
                // With no sweep at all it is a hard edge.
                Some(if long.abs() > 1e-6 {
                    (angle - start_angle) / long
                } else if angle < start_angle {
                    -1.0
                } else {
                    2.0
                })
            }),
        };
        Box::new(move |x, y| match along(x, y) {
            Some(t) if !stops.is_empty() => gradient(&stops, extend, t),
            _ => [0.0; 4],
        })
    }
}

/// The colour of a sorted, non-empty colour line at `t`.
fn gradient(stops: &[(f32, Pixel)], extend: Extend, t: f32) -> Pixel {
    let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
    let span = last - first;
    let t = if span <= 1e-9 {
        t
    } else {
        match extend {
            Extend::Repeat => first + (t - first).rem_euclid(span),
            Extend::Reflect => {
                let m = (t - first).rem_euclid(2.0 * span);
                first + if m > span { 2.0 * span - m } else { m }
            }
            _ => t,
        }
    };
    if t <= first {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
            return std::array::from_fn(|i| c0[i] + (c1[i] - c0[i]) * f);
        }
    }
    stops[stops.len() - 1].1
}

/// Porter-Duff `src` onto `dst`, both premultiplied.
fn composite(src: Pixel, dst: Pixel, mode: CompositeMode) -> Pixel {
    use CompositeMode::*;
    let (sa, da) = (src[3], dst[3]);
    let (fs, fd) = match mode {
        Clear => (0.0, 0.0),
        Src => (1.0, 0.0),
        Dest => (0.0, 1.0),
        DestOver => (1.0 - da, 1.0),
        SrcIn => (da, 0.0),
        DestIn => (0.0, sa),
        SrcOut => (1.0 - da, 0.0),
        DestOut => (0.0, 1.0 - sa),
        SrcAtop => (da, 1.0 - sa),
        DestAtop => (1.0 - da, sa),
        Xor => (1.0 - da, 1.0 - sa),
        Plus => (1.0, 1.0),
        _ => (1.0, 1.0 - sa),
    };
    std::array::from_fn(|i| (src[i] * fs + dst[i] * fd).min(1.0))
}

impl ColorPainter for Paintbox<'_> {
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        self.push_path(&Path::of(&self.face.outlines, self.face.place, glyph));
    }

    fn push_clip_box(&mut self, b: BoundingBox) {
        self.push_path(&box_path(b));
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let Some(inverse) = self.place.device().inverse() else {
            return;
        };
        let flat = match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(self.colour(palette_index, alpha)),
            _ => None,
        };
        let ink = self.ink(&brush);
        let (Some(mask), Some(layer)) = (self.clips.last(), self.layers.last_mut()) else {
            return;
        };
        let [left, top, right, bottom] = inside(mask.area, layer.area);
        for y in top..bottom {
            let covers = mask.row(y, [left, right]);
            let under = layer.row_mut(y, [left, right]);
            for (x, (&cover, pixel)) in (left..).zip(covers.iter().zip(under)) {
                if cover > 0.0 {
                    let c = flat.unwrap_or_else(|| {
                        let (x, y) = inverse.apply(x as f32 + 0.5, y as f32 + 0.5);
                        ink(x, y)
                    });
                    let a = c[3] * cover;
                    let src = [c[0] * a, c[1] * a, c[2] * a, a];
                    *pixel = composite(src, *pixel, CompositeMode::SrcOver);
                }
            }
        }
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        self.layers.push(Patch::new(self.open(), [0.0; 4]));
        self.modes.push(mode);
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let (Some(top), Some(mode)) = (self.layers.pop(), self.modes.pop()) else {
            return;
        };
        if let Some(below) = self.layers.last_mut() {
            let [l, t, r, b] = inside(top.area, below.area);
            for y in t..b {
                for (d, s) in below.row_mut(y, [l, r]).iter_mut().zip(top.row(y, [l, r])) {
                    *d = composite(*s, *d, mode);
                }
            }
        }
    }

    fn push_transform(&mut self, t: Transform) {
        self.place.push(t);
    }

    fn pop_transform(&mut self) {
        self.place.pushed.pop();
    }
}

fn colr(face: &Face, glyph: GlyphId, em: f32) -> Option<Tile> {
    let picture = face.font.color_glyphs().get(glyph)?;
    let palettes = face.font.color_palettes();
    let palette = palettes.get(0);
    let s = em / face.upem;
    let mut extent = Extent {
        face,
        place: Place::new(Affine([s, 0.0, 0.0, -s, 0.0, 0.0])),
        clips: Vec::new(),
        painted: None,
    };
    // Of a broken glyph, what could be painted.
    let _ = picture.paint(face.place, &mut extent);
    let [l, t, r, b] = extent.painted.unwrap_or([0.0; 4]);
    let (left, top) = (l.floor(), t.floor());
    let side = |from: f32, to: f32| (to.ceil() - from).clamp(1.0, MAX_PAINTED) as usize;
    let (w, h) = (side(left, r), side(top, b));
    let mut painter = Paintbox {
        face,
        palette: palette.as_ref().map_or(&[], |palette| palette.colors()),
        place: Place::new(Affine([s, 0.0, 0.0, -s, -left, -top])),
        clips: Vec::new(),
        layers: vec![Patch::new([0, 0, w, h], [0.0; 4])],
        modes: Vec::new(),
    };
    let _ = picture.paint(face.place, &mut painter);
    let rgba = painter
        .layers
        .first()?
        .values
        .iter()
        .flat_map(|p| p.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
        .collect();
    // How far apart a rain of emoji falls comes from it, so the shows that have one keep their look.
    let margin = em * MARGIN;
    let advance = face.advances.advance_width(glyph).map_or(em, |a| a * s);
    let ascent = (face.metrics.ascent * s).max(em * 0.8);
    let descent = (face.metrics.descent * s).min(-em * 0.2);
    Some(Tile {
        x: left as i32,
        y: top as i32,
        w,
        h,
        rgba,
        room: Some([
            -margin,
            -ascent - margin,
            advance + margin,
            margin - descent,
        ]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_should_pad_repeat_and_reflect_outside_its_stops() {
        let stops = [(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])];
        assert_eq!(gradient(&stops, Extend::Pad, 2.0)[0], 1.0);
        assert_eq!(gradient(&stops, Extend::Repeat, 1.25)[0], 0.25);
        assert_eq!(gradient(&stops, Extend::Reflect, 1.25)[0], 0.75);
    }

    #[test]
    fn source_over_should_keep_the_destination_under_a_half_covered_source() {
        let out = composite(
            [0.5, 0.0, 0.0, 0.5],
            [0.0, 0.0, 1.0, 1.0],
            CompositeMode::SrcOver,
        );
        assert_eq!(out, [0.5, 0.0, 0.5, 1.0]);
    }

    #[test]
    fn a_transform_should_invert_back() {
        let t = Affine([2.0, 0.0, 0.0, -3.0, 5.0, 7.0]);
        let (x, y) = t.apply(1.0, 2.0);
        let (bx, by) = t.inverse().map_or((0.0, 0.0), |i| i.apply(x, y));
        assert!((bx - 1.0).abs() < 1e-5 && (by - 2.0).abs() < 1e-5);
    }

    #[test]
    fn a_sweep_should_go_clockwise_from_the_right_and_be_a_hard_edge_when_it_has_no_angle() {
        let face = crate::bundled(400);
        let colour = |red| Color {
            blue: 0,
            green: 0,
            red,
            alpha: 255,
        };
        let painter = Paintbox {
            face: &face,
            palette: &[colour(0), colour(255)],
            place: Place::new(Affine::ID),
            clips: Vec::new(),
            layers: Vec::new(),
            modes: Vec::new(),
        };
        let stop = |offset, palette_index| ColorStop {
            offset,
            palette_index,
            alpha: 1.0,
        };
        let red = |start_angle, end_angle, x, y| {
            painter.ink(&Brush::SweepGradient {
                c0: skrifa::raw::types::Point::new(0.0, 0.0),
                start_angle,
                end_angle,
                color_stops: &[stop(0.0, 0), stop(1.0, 1)],
                extend: Extend::Pad,
            })(x, y)[0]
        };
        // Down is a quarter of the way, and up three: the glyph's y points up.
        assert!((red(0.0, 360.0, 0.0, -1.0) - 0.25).abs() < 1e-4);
        assert!((red(0.0, 360.0, 0.0, 1.0) - 0.75).abs() < 1e-4);
        assert_eq!(
            [red(180.0, 180.0, 0.0, -1.0), red(180.0, 180.0, 0.0, 1.0)],
            [0.0, 1.0]
        );
    }

    /// An opaque 2x2 PNG (red, green / blue, white) drawn at twice its strike's em is 4x4.
    #[test]
    fn a_png_bitmap_should_scale_to_the_em_and_sit_on_the_baseline() {
        let mut data = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut data, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let pixels = [
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ];
            w.write_image_data(&pixels).unwrap();
        }
        let image = BitmapGlyph {
            data: BitmapData::Png(&data),
            bearing_x: 0.0,
            bearing_y: 0.0,
            inner_bearing_x: 1.0,
            inner_bearing_y: -1.0,
            ppem_x: 2.0,
            ppem_y: 2.0,
            advance: None,
            width: 2,
            height: 2,
            placement_origin: Origin::BottomLeft,
        };
        let tile = bitmap(&image, &data, 4.0, 1000.0).unwrap();
        // Bottom edge 2px below the baseline, 4px tall: the top is 2px above it.
        assert_eq!((tile.w, tile.h, tile.x, tile.y), (4, 4, 2, -2));
        assert_eq!(&tile.rgba[..4], &[255, 0, 0, 255]);
    }
}
