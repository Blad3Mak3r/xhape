use super::*;

/// The parts of a block that move on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Letter,
    Word,
    Line,
    Block,
}

/// How a part is drawn, against where it stands in the block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// How far it is moved, in ems, along the block's own sides.
    pub shift: [f32; 2],
    /// Its width and height, 1 as they are; below zero it is mirrored.
    pub scale: [f32; 2],
    /// Degrees, clockwise, about its middle.
    pub turn: f32,
    pub opacity: f32,
    /// In place of the block's.
    pub colour: Option<[u8; 3]>,
    /// Draws the glyph that is this many places on in the block, in the room of its own.
    pub other: usize,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            shift: [0.0; 2],
            scale: [1.0; 2],
            turn: 0.0,
            opacity: 1.0,
            colour: None,
            other: 0,
        }
    }
}

/// The largest em a glyph's picture is drawn at; a larger glyph is that picture, stretched.
const GLYPH_EM: f32 = 720.0;
/// The most pixels the pictures of a block's different glyphs take, more or less.
const GLYPH_PIXELS: f32 = 64_000_000.0;

/// The picture of a glyph, whose corner is at `(left, top)` from the glyph's origin.
struct Drawn {
    left: f32,
    top: f32,
    width: usize,
    height: usize,
    /// Coverage, or premultiplied RGBA for a glyph with its own colours.
    bytes: Vec<u8>,
    coloured: bool,
}

/// A glyph of a block, with its origin from the middle of the block.
struct Letter {
    drawn: usize,
    origin: [f32; 2],
    /// Its letter, its word and its line, each counted over the whole block.
    part: [usize; 3],
}

impl Letter {
    fn part(&self, by: Part) -> usize {
        match by {
            Part::Letter => self.part[0],
            Part::Word => self.part[1],
            Part::Line => self.part[2],
            Part::Block => 0,
        }
    }
}

/// A block laid out glyph by glyph.
struct Letters {
    drawn: Vec<Drawn>,
    letters: Vec<Letter>,
    /// The size of a pixel of `drawn`.
    pixel: f32,
    size: [f32; 2],
    /// Where the middle of each line is, from the middle of the block.
    middles: Vec<f32>,
}

/// The blocks laid out last, as [`COVERS`] keeps those drawn whole.
static LETTERS: Mutex<Vec<(u64, Arc<Letters>)>> = Mutex::new(Vec::new());

fn letters(face: &Arc<Face>, block: &Block<'_>) -> Arc<Letters> {
    let id = block_id(face, block);
    if let Some((_, found)) = locked(&LETTERS).iter().find(|(key, _)| *key == id) {
        return found.clone();
    }
    let made = Arc::new(lay_out(face, block));
    let mut kept = locked(&LETTERS);
    if kept.len() >= KEPT_COVERS {
        kept.remove(0);
    }
    kept.push((id, made.clone()));
    made
}

fn lay_out(face: &Arc<Face>, block: &Block<'_>) -> Letters {
    let em = block.size.max(1.0);
    let Laid {
        lines,
        widest,
        pitch,
        ascent,
        height,
    } = lay_lines(face, block);
    let kinds: HashSet<(u64, u16)> = lines
        .iter()
        .flat_map(|line| &line.glyphs)
        .map(|placed| (placed.face.key, placed.id.0))
        .collect();
    let drawn_em = em
        .min(GLYPH_EM)
        .min((GLYPH_PIXELS / kinds.len().max(1) as f32).sqrt());
    let mut found: HashMap<(u64, u16), Option<usize>> = HashMap::new();
    let mut drawn = Vec::new();
    let mut letters = Vec::new();
    let (mut letter, mut word, mut row) = (0, 0, 0);
    let mut middles = Vec::new();
    for (n, (line, text)) in lines.iter().zip(block.text.split('\n')).enumerate() {
        let baseline = ascent + pitch * n as f32 - height / 2.0;
        middles.push(baseline + height_middle(face, em));
        let indent = line_indent(block.align, widest, line.width) - widest / 2.0;
        let mut last = None;
        let before = letters.len();
        for placed in &line.glyphs {
            let index = *found
                .entry((placed.face.key, placed.id.0))
                .or_insert_with(|| {
                    let picture = draw_glyph(placed, drawn_em)?;
                    drawn.push(picture);
                    Some(drawn.len() - 1)
                });
            // A space has no picture, and is no letter.
            let Some(index) = index else { continue };
            // The marks of a letter are glyphs of the same place in the text.
            if let Some(from) = last
                && from != placed.at
            {
                letter += 1;
                let (a, b) = (placed.at.min(from), placed.at.max(from));
                if text[a..b].contains(char::is_whitespace) {
                    word += 1;
                }
            }
            last = Some(placed.at);
            letters.push(Letter {
                drawn: index,
                origin: [indent + placed.x, baseline - placed.up],
                part: [letter, word, row],
            });
        }
        if letters.len() > before {
            letter += 1;
            word += 1;
            row += 1;
        } else {
            middles.pop();
        }
    }
    Letters {
        drawn,
        letters,
        pixel: em / drawn_em,
        size: [widest, height],
        middles,
    }
}

/// How far the middle of a line is under its baseline.
fn height_middle(face: &Face, em: f32) -> f32 {
    let scaled = face.glyphs.as_scaled(face.scale(em));
    -(scaled.ascent() + scaled.descent()) / 2.0
}

fn draw_glyph(placed: &Placed, em: f32) -> Option<Drawn> {
    let face = &placed.face;
    if let Some(tile) = colour::tile(&face.shaper, ttf_parser::GlyphId(placed.id.0), em) {
        return Some(Drawn {
            left: tile.x as f32,
            top: tile.y as f32,
            width: tile.w,
            height: tile.h,
            bytes: tile.rgba,
            coloured: true,
        });
    }
    let outline = face
        .glyphs
        .outline_glyph(placed.id.with_scale(face.scale(em)))?;
    let bounds = outline.px_bounds();
    let (width, height) = (bounds.width() as usize, bounds.height() as usize);
    let mut bytes = vec![0u8; width * height];
    outline.draw(|x, y, c| {
        if let Some(byte) = bytes.get_mut(y as usize * width + x as usize) {
            *byte = (c * 255.0).round() as u8;
        }
    });
    (width * height > 0).then_some(Drawn {
        left: bounds.min.x,
        top: bounds.min.y,
        width,
        height,
        bytes,
        coloured: false,
    })
}

impl Letters {
    /// How many parts of kind `by` there are.
    fn count(&self, by: Part) -> usize {
        self.letters.last().map_or(0, |last| last.part(by) + 1)
    }

    /// The left, top, right and bottom of the ink of each part, from the middle of the block.
    fn boxes(&self, by: Part) -> Vec<[f32; 4]> {
        let mut boxes = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; self.count(by)];
        for letter in &self.letters {
            let drawn = &self.drawn[letter.drawn];
            let left = letter.origin[0] + drawn.left * self.pixel;
            let top = letter.origin[1] + drawn.top * self.pixel;
            let [x0, y0, x1, y1] = &mut boxes[letter.part(by)];
            *x0 = x0.min(left);
            *y0 = y0.min(top);
            *x1 = x1.max(left + drawn.width as f32 * self.pixel);
            *y1 = y1.max(top + drawn.height as f32 * self.pixel);
        }
        boxes
    }

    /// The parts that do not look as one before them, in order, up to [`SHEET_PARTS`].
    fn different(&self, by: Part) -> Vec<usize> {
        // The glyphs of each part, and where they are from its first one, to a quarter of a pixel.
        let mut looks: Vec<Vec<(usize, [i32; 2])>> = vec![Vec::new(); self.count(by)];
        let mut firsts = vec![None; looks.len()];
        for letter in &self.letters {
            let part = letter.part(by);
            let first: [f32; 2] = *firsts[part].get_or_insert(letter.origin);
            let from =
                [0, 1].map(|axis| ((letter.origin[axis] - first[axis]) * 4.0).round() as i32);
            looks[part].push((letter.drawn, from));
        }
        let mut seen = HashSet::new();
        (0..looks.len())
            .filter(|&part| seen.insert(&looks[part]))
            .take(SHEET_PARTS)
            .collect()
    }

    /// The middle of each part, which it turns and grows about.
    fn middles(&self, by: Part) -> Vec<[f32; 2]> {
        let mut boxes = vec![[f32::MAX, f32::MIN, f32::MAX, f32::MIN]; self.count(by)];
        for letter in &self.letters {
            let drawn = &self.drawn[letter.drawn];
            let left = letter.origin[0] + drawn.left * self.pixel;
            let middle = self.middles[letter.part[2]];
            let [x0, x1, y0, y1] = &mut boxes[letter.part(by)];
            *x0 = x0.min(left);
            *x1 = x1.max(left + drawn.width as f32 * self.pixel);
            *y0 = y0.min(middle);
            *y1 = y1.max(middle);
        }
        boxes
            .iter()
            .map(|[x0, x1, y0, y1]| [(x0 + x1) / 2.0, (y0 + y1) / 2.0])
            .collect()
    }
}

/// The parts of a block, each drawn by itself in a cell of its own, of `columns` by `rows` cells that fill the picture.
pub struct Sheet {
    pub rgba: Vec<u8>,
    pub columns: u32,
    pub rows: u32,
    /// The em the parts are drawn at, in pixels.
    pub em: f32,
}

/// The most cells a side of a sheet has.
const SHEET_SIDE: usize = 16;
/// The most different parts of a sheet; the text's others are left out.
const SHEET_PARTS: usize = 64;

/// The different parts `by` of `block`, as large as a picture of `width` by `height` pixels takes them; `None` when there
/// is nothing to draw. Only the text, the font, the colour, the alignment and the spaces of the block count.
pub fn sheet(block: &Block<'_>, by: Part, (width, height): (u32, u32)) -> Option<Sheet> {
    let block = Block {
        size: height as f32 / 4.0,
        centre: [0.0; 2],
        rotation: 0.0,
        ..block.clone()
    };
    let laid = letters(&font(block.family, block.style), &block);
    let boxes = laid.boxes(by);
    let shown = laid.different(by);
    let widest = |from: usize| {
        let sides = shown
            .iter()
            .map(|&part| boxes[part][from + 2] - boxes[part][from]);
        sides.fold(0.0, f32::max)
    };
    let (wide, tall) = (widest(0), widest(1));
    if shown.is_empty() || wide <= 0.0 || tall <= 0.0 {
        return None;
    }
    // The cells that show the parts larger, and are nearer to their shape.
    let (mut best, mut columns, mut rows) = (0.0, 1, 1);
    for across in 1..=SHEET_SIDE {
        for down in shown.len().div_ceil(across)..=SHEET_SIDE {
            let fits = [
                width as f32 / across as f32 / wide,
                height as f32 / down as f32 / tall,
            ];
            let grown = fits[0].min(fits[1]);
            let score = grown * grown / fits[0].max(fits[1]);
            if score > best {
                (best, columns, rows) = (score, across, down);
            }
        }
    }
    let cell = [width as f32 / columns as f32, height as f32 / rows as f32];
    let margin = (cell[0].min(cell[1]) * 0.04).max(2.0);
    let grown = ((cell[0] - 2.0 * margin) / wide)
        .min((cell[1] - 2.0 * margin) / tall)
        .max(1e-3);
    let em = (block.size * grown).max(1.0);
    let grown = em / block.size;
    let middle = |n: usize| {
        [
            ((n % columns) as f32 + 0.5) * cell[0],
            ((n / columns) as f32 + 0.5) * cell[1],
        ]
    };
    let mut rgba = rasterise_parts(
        &Block {
            size: em,
            ..block.clone()
        },
        (width, height),
        by,
        |parts| {
            let mut poses = vec![
                Pose {
                    opacity: 0.0,
                    ..Pose::default()
                };
                parts
            ];
            for (n, &part) in shown.iter().enumerate() {
                let ([x, y], [x0, y0, x1, y1]) = (middle(n), boxes[part]);
                if let Some(pose) = poses.get_mut(part) {
                    *pose = Pose {
                        shift: [
                            (x - (x0 + x1) / 2.0 * grown) / em,
                            (y - (y0 + y1) / 2.0 * grown) / em,
                        ],
                        ..Pose::default()
                    };
                }
            }
            poses
        },
    );
    // The cells left over show the parts again, so none is empty.
    let edge = |at: usize, side: usize| (at as f32 * cell[side]).round() as usize;
    for n in shown.len()..columns * rows {
        let from = n % shown.len();
        let (left, top) = (edge(from % columns, 0), edge(from / columns, 1));
        let (to_left, to_top) = (edge(n % columns, 0), edge(n / columns, 1));
        let (wide, tall) = (cell[0] as usize, cell[1] as usize);
        for row in 0..tall {
            let start = ((top + row) * width as usize + left) * 4;
            let to = ((to_top + row) * width as usize + to_left) * 4;
            rgba.copy_within(start..start + wide * 4, to);
        }
    }
    Some(Sheet {
        rgba,
        columns: columns as u32,
        rows: rows as u32,
        em,
    })
}

/// How wide and tall `block` is, before it is turned.
pub fn block_size(block: &Block<'_>) -> [f32; 2] {
    letters(&font(block.family, block.style), block).size
}

/// `block` drawn as [`rasterise`], with each of its parts `by` as `poses` says: it is given how many
/// parts there are and answers with the pose of each.
pub fn rasterise_parts(
    block: &Block<'_>,
    (width, height): (u32, u32),
    by: Part,
    poses: impl FnOnce(usize) -> Vec<Pose>,
) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = [block.colour[0], block.colour[1], block.colour[2], 0].repeat(w * h);
    let laid = letters(&font(block.family, block.style), block);
    let poses = poses(laid.count(by));
    let middles = laid.middles(by);
    let em = block.size.max(1.0);
    let (block_sin, block_cos) = block.rotation.to_radians().sin_cos();
    for (n, letter) in laid.letters.iter().enumerate() {
        let part = letter.part(by);
        let Some(pose) = poses.get(part) else {
            continue;
        };
        let opacity = (pose.opacity * block.opacity).clamp(0.0, 1.0);
        let own = &laid.drawn[letter.drawn];
        let drawn = &laid.drawn[laid.letters[(n + pose.other) % laid.letters.len()].drawn];
        let (sin, cos) = pose.turn.to_radians().sin_cos();
        // From the glyph's picture to the block, and from there to the canvas.
        let grow = pose.scale.map(|side| side * laid.pixel);
        let turned = [
            [cos * grow[0], -sin * grow[1]],
            [sin * grow[0], cos * grow[1]],
        ];
        let to = [
            [
                block_cos * turned[0][0] - block_sin * turned[1][0],
                block_cos * turned[0][1] - block_sin * turned[1][1],
            ],
            [
                block_sin * turned[0][0] + block_cos * turned[1][0],
                block_sin * turned[0][1] + block_cos * turned[1][1],
            ],
        ];
        let across = to[0][0] * to[1][1] - to[0][1] * to[1][0];
        if opacity <= 0.0 || across.abs() < 1e-5 || !across.is_finite() {
            continue;
        }
        let middle = middles[part];
        // Another glyph in its place has the same middle.
        let left = own.left + (own.width as f32 - drawn.width as f32) / 2.0;
        // The corner of the picture from the middle of the part, in the picture's pixels.
        let corner = [
            (letter.origin[0] - middle[0]) / laid.pixel + left,
            (letter.origin[1] - middle[1]) / laid.pixel + drawn.top,
        ];
        let moved = [
            middle[0] + pose.shift[0] * em,
            middle[1] + pose.shift[1] * em,
        ];
        let start = [
            block.centre[0]
                + block_cos * moved[0]
                + -block_sin * moved[1]
                + to[0][0] * corner[0]
                + to[0][1] * corner[1],
            block.centre[1]
                + block_sin * moved[0]
                + block_cos * moved[1]
                + to[1][0] * corner[0]
                + to[1][1] * corner[1],
        ];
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
        let colour = pose.colour.unwrap_or(block.colour);
        let lit = colour.map(f32::from);
        let size = (drawn.width, drawn.height);
        let columns = reach(0, w);
        // Back into the picture: how far a pixel of the canvas goes in it.
        let back = [
            [to[1][1] / across, -to[0][1] / across],
            [-to[1][0] / across, to[0][0] / across],
        ];
        let pixels = out.as_chunks_mut::<4>().0;
        for y in reach(1, h) {
            let dy = y as f32 + 0.5 - start[1];
            for (x, pixel) in columns.clone().zip(&mut pixels[y * w..][columns.clone()]) {
                let dx = x as f32 + 0.5 - start[0];
                let u = dx * back[0][0] + dy * back[0][1] - 0.5;
                let v = dx * back[1][0] + dy * back[1][1] - 0.5;
                if !drawn.coloured {
                    let a = sample(&drawn.bytes, size, u, v) * opacity;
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
    out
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
