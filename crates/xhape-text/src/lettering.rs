//! A picture of letters kept as what to draw: a GPU draws it at any size from the pictures of its glyphs, and
//! [`Lettering::rgba`] draws the same on the CPU where there is none.

use super::*;

/// The picture of a glyph, or of a whole small block.
#[derive(Debug)]
pub struct Glyph {
    /// Tells it from every other one drawn, so a GPU keeps it.
    pub id: u64,
    /// Where its corner is from the glyph's origin.
    pub(super) left: f32,
    pub(super) top: f32,
    pub width: usize,
    pub height: usize,
    /// Coverage, or premultiplied RGBA for a glyph with its own colours.
    pub bytes: Vec<u8>,
    pub coloured: bool,
    /// The em it is drawn at.
    pub(super) em: f32,
    /// See [`colour::Tile::room`].
    pub(super) room: Option<[f32; 4]>,
}

impl Glyph {
    pub(super) fn new(
        [left, top]: [f32; 2],
        (width, height): (usize, usize),
        bytes: Vec<u8>,
        coloured: bool,
        em: f32,
    ) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(0);
        Self {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            left,
            top,
            width,
            height,
            bytes,
            coloured,
            em,
            room: None,
        }
    }
}

impl PartialEq for Glyph {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// A glyph on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Its picture, in [`Lettering::glyphs`].
    pub glyph: usize,
    /// How far a pixel of the picture goes across and down the canvas: a row for each.
    pub to: [[f32; 2]; 2],
    /// Where the corner of the picture is.
    pub start: [f32; 2],
    pub colour: [u8; 3],
    pub opacity: f32,
    /// How many times steeper its edge is made, which stretching its picture softened; 1 leaves it. Not for a glyph
    /// with its own colours.
    pub edge: f32,
}

/// A picture of letters over a clear background, each over the ones before it. They mix as the values of sRGB.
#[derive(Debug, PartialEq)]
pub struct Lettering {
    size: (u32, u32),
    colour: [u8; 3],
    /// Of the letters together, so those that overlap do not show through each other.
    opacity: f32,
    /// Every picture its text has, also those not on the canvas now.
    pub(super) glyphs: Vec<Arc<Glyph>>,
    quads: Vec<Quad>,
}

/// None of its places is a NaN: see [`Lettering::add`].
impl Eq for Lettering {}

impl Lettering {
    /// Nothing of `block` yet, on a canvas of `size`.
    pub fn empty(block: &Block<'_>, size: (u32, u32)) -> Self {
        Self {
            size,
            colour: block.colour,
            opacity: if block.opacity.is_nan() {
                1.0
            } else {
                block.opacity.clamp(0.0, 1.0)
            },
            glyphs: Vec::new(),
            quads: Vec::new(),
        }
    }

    /// `block` on a canvas of `size`. A small one is a single picture, whose glyphs are as sharp as they were drawn.
    pub fn of(block: &Block<'_>, size: (u32, u32)) -> Self {
        if block.text.trim().is_empty() {
            return Self::empty(block, size);
        }
        if block.size <= SMALL_EM {
            let drawn = draw_block(&font(block.family, block.style), block);
            if drawn.width < MAX_SIDE && drawn.height < MAX_SIDE {
                return Self::of_cover(Some(&drawn), block, size);
            }
        }
        Self::parts(block, size, Part::Block, |parts| {
            vec![Pose::default(); parts]
        })
    }

    pub(super) fn of_cover(drawn: Option<&Cover>, block: &Block<'_>, size: (u32, u32)) -> Self {
        let mut all = Self::empty(block, size);
        let Some(drawn) = drawn else { return all };
        let half = [drawn.width as f32 / 2.0, drawn.height as f32 / 2.0];
        let (sin, cos) = block.rotation.to_radians().sin_cos();
        // Unrotated, the block lands on whole pixels, so its glyphs stay as sharp as they were drawn.
        let start = if block.rotation == 0.0 {
            [0, 1].map(|axis| (block.centre[axis] - half[axis]).round())
        } else {
            [
                block.centre[0] - cos * half[0] + sin * half[1],
                block.centre[1] - sin * half[0] - cos * half[1],
            ]
        };
        for picture in [Some(&drawn.ink), drawn.colour.as_ref()]
            .into_iter()
            .flatten()
        {
            all.glyphs.push(Arc::clone(picture));
            all.add(Quad {
                glyph: all.glyphs.len() - 1,
                to: [[cos, -sin], [sin, cos]],
                start,
                colour: block.colour,
                opacity: 1.0,
                edge: 1.0,
            });
        }
        all
    }

    /// Adds `quad`, unless nothing of it can be seen.
    pub(super) fn add(&mut self, quad: Quad) {
        let [[a, b], [c, d]] = quad.to;
        let across = a * d - b * c;
        let seen = quad.opacity > 0.0 && across.abs() >= 1e-5 && across.is_finite();
        if seen && quad.start.iter().all(|v| v.is_finite()) {
            self.quads.push(quad);
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The colour of the clear pixels.
    pub fn colour(&self) -> [u8; 3] {
        self.colour
    }

    /// How opaque the letters are, all together.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    pub fn glyphs(&self) -> &[Arc<Glyph>] {
        &self.glyphs
    }

    pub fn quads(&self) -> &[Quad] {
        &self.quads
    }

    /// Whether everything on it is [`Self::colour`], and only how opaque it is changes.
    pub fn is_plain(&self) -> bool {
        self.quads
            .iter()
            .all(|quad| quad.colour == self.colour && !self.glyphs[quad.glyph].coloured)
    }

    /// The picture as straight RGBA: the colour everywhere, and the alpha where there are glyphs.
    pub fn rgba(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.rgba_into(&mut out);
        out
    }

    /// [`Self::rgba`] in a buffer used again.
    pub fn rgba_into(&self, out: &mut Vec<u8>) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let [r, g, b] = self.colour;
        out.clear();
        out.resize(w * h * 4, 0);
        let pixels = out.as_chunks_mut::<4>().0;
        pixels.fill([r, g, b, 0]);
        for quad in &self.quads {
            self.draw(quad, pixels, (w, h));
        }
        if self.opacity < 1.0 {
            for pixel in pixels {
                pixel[3] = (f32::from(pixel[3]) * self.opacity).round() as u8;
            }
        }
    }

    fn draw(&self, quad: &Quad, pixels: &mut [[u8; 4]], (w, h): (usize, usize)) {
        let drawn = &self.glyphs[quad.glyph];
        let (to, start, opacity, colour) = (quad.to, quad.start, quad.opacity, quad.colour);
        let across = to[0][0] * to[1][1] - to[0][1] * to[1][0];
        // The pixels of the canvas it can touch.
        let reach = |axis: usize, max: usize| {
            let (a, b) = (
                to[axis][0] * drawn.width as f32,
                to[axis][1] * drawn.height as f32,
            );
            let edge = 1.0 + to[axis][0].abs() + to[axis][1].abs();
            let from = start[axis] + a.min(0.0) + b.min(0.0) - edge;
            let until = start[axis] + a.max(0.0) + b.max(0.0) + edge;
            (from.max(0.0) as usize).min(max)..(until.max(0.0).ceil() as usize).min(max)
        };
        let lit = colour.map(f32::from);
        let size = (drawn.width, drawn.height);
        let columns = reach(0, w);
        // Back into the picture: how far a pixel of the canvas goes in it.
        let back = [
            [to[1][1] / across, -to[0][1] / across],
            [-to[1][0] / across, to[0][0] / across],
        ];
        for y in reach(1, h) {
            let dy = y as f32 + 0.5 - start[1];
            for (x, pixel) in columns.clone().zip(&mut pixels[y * w..][columns.clone()]) {
                let dx = x as f32 + 0.5 - start[0];
                let u = dx * back[0][0] + dy * back[0][1] - 0.5;
                let v = dx * back[1][0] + dy * back[1][1] - 0.5;
                if !drawn.coloured {
                    let cover = sample(&drawn.bytes, size, u, v);
                    let cover = ((cover - 127.5) * quad.edge + 127.5).clamp(0.0, 255.0);
                    let a = cover * opacity;
                    // Most pixels are outside the glyph, or the first drawn there.
                    if a < 0.5 {
                        continue;
                    }
                    if pixel[3] == 0 {
                        *pixel = [colour[0], colour[1], colour[2], a.round() as u8];
                        continue;
                    }
                    blend(pixel, lit.map(|c| c * a / 255.0), a);
                    continue;
                }
                let [r, g, b, a] = std::array::from_fn(|c| {
                    sample_channel(&drawn.bytes, size, 4, c, u, v) * opacity
                });
                if a > 0.0 {
                    blend(pixel, [r, g, b], a);
                }
            }
        }
    }
}

/// Lays `rgb`, premultiplied, over a pixel that is not.
fn blend(pixel: &mut [u8; 4], rgb: [f32; 3], a: f32) {
    let under = f32::from(pixel[3]) * (1.0 - a / 255.0);
    let all = a + under;
    for (to, from) in pixel.iter_mut().zip(rgb) {
        let below = f32::from(*to) * under;
        *to = ((from * 255.0 + below) / all).round().clamp(0.0, 255.0) as u8;
    }
    pixel[3] = all.round().min(255.0) as u8;
}
