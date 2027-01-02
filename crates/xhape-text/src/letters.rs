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
const GLYPH_EM: f32 = 1440.0;
/// The most pixels the pictures of a block's different glyphs take, more or less: what a texture of a GPU holds.
const GLYPH_PIXELS: f32 = 24_000_000.0;

/// How much steeper the edges of a picture are made when it is not drawn at its own size and place: measured, as many
/// pixels are then part covered as when it is.
const EDGE: f32 = 1.5;

/// The same for the pictures of glyphs with their own colours, which take four times as much.
const COLOUR_PIXELS: f32 = GLYPH_PIXELS / 4.0;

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
    drawn: Vec<Arc<Glyph>>,
    letters: Vec<Letter>,
    em: f32,
    /// What [`late`] was, when some of `drawn` are stretched until better ones are ready.
    waiting: Option<u64>,
    size: [f32; 2],
    /// Where the middle of each line is, from the middle of the block.
    middles: Vec<f32>,
}

/// The blocks laid out last, as [`COVERS`] keeps those drawn whole.
static LETTERS: Mutex<Vec<(u64, Arc<Letters>)>> = Mutex::new(Vec::new());

fn letters(face: &Arc<Face>, block: &Block<'_>) -> Arc<Letters> {
    let id = block_id(face, block);
    let ready = |laid: &Letters| laid.waiting.is_none_or(|from| from == late());
    if let Some((_, found)) = locked(&LETTERS).iter().find(|(key, _)| *key == id)
        && ready(found)
    {
        return found.clone();
    }
    let made = Arc::new(lay_out(face, block));
    let mut kept = locked(&LETTERS);
    kept.retain(|(key, _)| *key != id);
    if kept.len() >= KEPT_COVERS {
        kept.remove(0);
    }
    kept.push((id, made.clone()));
    made
}

fn lay_out(face: &Arc<Face>, block: &Block<'_>) -> Letters {
    // Before any glyph is looked for, so none that gets ready meanwhile is missed.
    let from = late();
    let mut waiting = None;
    let em = block.size.max(1.0);
    let Laid {
        lines,
        widest,
        pitch,
        ascent,
        height,
    } = lay_lines(face, block);
    let kinds: HashSet<(u64, GlyphId)> = lines
        .iter()
        .flat_map(|line| &line.glyphs)
        .map(|placed| (placed.face.key, placed.id))
        .collect();
    let most = |pixels: f32| (pixels / kinds.len().max(1) as f32).sqrt();
    let drawn_em = drawn_em(em).min(GLYPH_EM).min(most(GLYPH_PIXELS));
    let colour_em = drawn_em.min(most(COLOUR_PIXELS));
    let mut found: HashMap<(u64, GlyphId), Option<usize>> = HashMap::new();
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
                .entry((placed.face.key, placed.id))
                .or_insert_with(|| {
                    let coloured = colour::has(&placed.face, placed.id);
                    let wanted = if coloured { colour_em } else { drawn_em };
                    let (picture, best) = glyph(placed, wanted, coloured);
                    let picture = picture?;
                    if !best {
                        waiting = Some(from);
                    }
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
        em,
        waiting,
        size: [widest, height],
        middles,
    }
}

/// How far the middle of a line is under its baseline.
fn height_middle(face: &Face, em: f32) -> f32 {
    -(face.metrics.ascent + face.metrics.descent) * em / face.upem / 2.0
}

/// The em a glyph of `em` is drawn at: a small one at its own, so that it stays sharp, and a large one at the next of
/// a few, so that one that grows is not drawn again each time.
fn drawn_em(em: f32) -> f32 {
    if em <= SMALL_EM {
        return em;
    }
    let steps = ((em / SMALL_EM).log2() * 4.0 - 1e-3).ceil();
    SMALL_EM * (steps / 4.0).exp2()
}

/// The pictures of glyphs drawn last, by face, glyph and em, and the bytes they take; `None` for one with no ink.
#[derive(Default)]
struct Kept {
    glyphs: HashMap<(u64, GlyphId, u32), Option<Arc<Glyph>>>,
    bytes: usize,
}

/// How much [`Kept`] holds before it starts again.
const KEPT_BYTES: usize = 128 << 20;

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

/// The picture of a glyph, and whether it is the one wanted. A large one with its own colours takes too long to draw for
/// an output to wait for it: another thread does, and until [`late`] changes this is a picture of another size.
fn glyph(placed: &Placed, em: f32, coloured: bool) -> (Option<Arc<Glyph>>, bool) {
    if let Some(found) = kept_glyph(placed, em) {
        return (found, true);
    }
    if !coloured || em <= SMALL_EM {
        return (keep_glyph(&placed.face, placed.id, em), true);
    }
    background::ask(&placed.face, placed.id, em);
    let nearest = nearest_glyph(placed, em);
    (
        nearest.or_else(|| keep_glyph(&placed.face, placed.id, SMALL_EM)),
        false,
    )
}

fn kept_glyph(placed: &Placed, em: f32) -> Option<Option<Arc<Glyph>>> {
    let key = (placed.face.key, placed.id, em.to_bits());
    locked(&KEPT).glyphs.get(&key).cloned()
}

/// The picture of this glyph already drawn that is the nearest to `em`, so a size that changes does not blur it.
fn nearest_glyph(placed: &Placed, em: f32) -> Option<Arc<Glyph>> {
    let away = |glyph: &Arc<Glyph>| (glyph.em / em).ln().abs();
    locked(&KEPT)
        .glyphs
        .iter()
        .filter(|((face, id, _), _)| (*face, *id) == (placed.face.key, placed.id))
        .filter_map(|(_, glyph)| glyph.clone())
        .min_by(|a, b| away(a).total_cmp(&away(b)))
}

/// Draws the picture of a glyph, and keeps it.
pub(super) fn keep_glyph(face: &Arc<Face>, id: GlyphId, em: f32) -> Option<Arc<Glyph>> {
    let key = (face.key, id, em.to_bits());
    let drawn = draw_glyph(face, id, em).map(Arc::new);
    let mut kept = locked(&KEPT);
    if kept.bytes > KEPT_BYTES {
        *kept = Kept::default();
    }
    kept.bytes += drawn.as_ref().map_or(0, |glyph| glyph.bytes.len());
    kept.glyphs.insert(key, drawn.clone());
    drawn
}

fn draw_glyph(face: &Face, id: GlyphId, em: f32) -> Option<Glyph> {
    if let Some(tile) = colour::tile(face, id, em) {
        let corner = [tile.x as f32, tile.y as f32];
        return Some(Glyph {
            room: tile.room,
            ..Glyph::new(corner, (tile.w, tile.h), tile.rgba, true, em)
        });
    }
    let ink = outline::ink(face, id, em, [0.0; 2])?;
    let corner = [ink.left as f32, ink.top as f32];
    Some(Glyph::new(
        corner,
        (ink.width, ink.height),
        ink.bytes,
        false,
        em,
    ))
}

impl Letters {
    /// The size of a pixel of the picture of a glyph.
    fn pixel(&self, glyph: &Glyph) -> f32 {
        self.em / glyph.em
    }

    /// How many parts of kind `by` there are.
    fn count(&self, by: Part) -> usize {
        self.letters.last().map_or(0, |last| last.part(by) + 1)
    }

    /// The left, top, right and bottom of the room each part takes, from the middle of the block: that of its ink, and some
    /// more for an emoji in layers.
    fn boxes(&self, by: Part) -> Vec<[f32; 4]> {
        let mut boxes = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; self.count(by)];
        for letter in &self.letters {
            let drawn = &self.drawn[letter.drawn];
            let pixel = self.pixel(drawn);
            let left = letter.origin[0] + drawn.left * pixel;
            let top = letter.origin[1] + drawn.top * pixel;
            let [x0, y0, x1, y1] = &mut boxes[letter.part(by)];
            *x0 = x0.min(left);
            *y0 = y0.min(top);
            *x1 = x1.max(left + drawn.width as f32 * pixel);
            *y1 = y1.max(top + drawn.height as f32 * pixel);
            if let Some(room) = drawn.room {
                let [l, t, r, b] = room.map(|side| side * pixel);
                *x0 = x0.min(letter.origin[0] + l);
                *y0 = y0.min(letter.origin[1] + t);
                *x1 = x1.max(letter.origin[0] + r);
                *y1 = y1.max(letter.origin[1] + b);
            }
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
            let pixel = self.pixel(drawn);
            let left = letter.origin[0] + drawn.left * pixel;
            let middle = self.middles[letter.part[2]];
            let [x0, x1, y0, y1] = &mut boxes[letter.part(by)];
            *x0 = x0.min(left);
            *x1 = x1.max(left + drawn.width as f32 * pixel);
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
    /// What [`late`] was, when it has to be drawn again once that changes.
    pub waiting: Option<u64>,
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
    let block = Block { size: em, ..block };
    let waiting = letters(&font(block.family, block.style), &block).waiting;
    let mut rgba = Lettering::parts(&block, (width, height), by, |parts| {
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
    })
    .rgba();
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
        waiting,
    })
}

/// How wide and tall `block` is, before it is turned.
pub fn block_size(block: &Block<'_>) -> [f32; 2] {
    letters(&font(block.family, block.style), block).size
}

impl Lettering {
    /// `block` on a canvas of `size`, with each of its parts `by` as `poses` says: it is given how many parts there are
    /// and answers with the pose of each.
    pub fn parts(
        block: &Block<'_>,
        size: (u32, u32),
        by: Part,
        poses: impl FnOnce(usize) -> Vec<Pose>,
    ) -> Self {
        let laid = letters(&font(block.family, block.style), block);
        let poses = poses(laid.count(by));
        let middles = laid.middles(by);
        let em = block.size.max(1.0);
        let (block_sin, block_cos) = block.rotation.to_radians().sin_cos();
        let mut all = Self::empty(block, size);
        all.glyphs.clone_from(&laid.drawn);
        for (n, letter) in laid.letters.iter().enumerate() {
            let part = letter.part(by);
            let Some(pose) = poses.get(part) else {
                continue;
            };
            let own = &laid.drawn[letter.drawn];
            let glyph = laid.letters[(n + pose.other) % laid.letters.len()].drawn;
            let drawn = &laid.drawn[glyph];
            let (own_pixel, pixel) = (laid.pixel(own), laid.pixel(drawn));
            let (sin, cos) = pose.turn.to_radians().sin_cos();
            // From the glyph's picture to the block, and from there to the canvas.
            let grow = pose.scale.map(|side| side * pixel);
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
            let grown = (to[0][0] * to[1][1] - to[0][1] * to[1][0]).abs().sqrt();
            // A small glyph is drawn at its own size, and its thin strokes would not stand it.
            let edge = if em > SMALL_EM {
                (grown * EDGE).max(1.0)
            } else {
                1.0
            };
            let middle = middles[part];
            // Another glyph in its place has the same middle.
            let left = own.left * own_pixel
                + (own.width as f32 * own_pixel - drawn.width as f32 * pixel) / 2.0;
            // The corner of the picture from the middle of the part, in the picture's pixels.
            let corner = [
                (letter.origin[0] - middle[0] + left) / pixel,
                (letter.origin[1] - middle[1]) / pixel + drawn.top,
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
            all.add(Quad {
                glyph,
                to,
                start,
                colour: pose.colour.unwrap_or(block.colour),
                opacity: pose.opacity.clamp(0.0, 1.0),
                edge,
            });
        }
        all
    }
}
