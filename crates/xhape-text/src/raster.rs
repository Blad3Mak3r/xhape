use super::*;

/// The coverage (0 to 255) of a block of lines.
pub(super) struct Cover {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) ink: Arc<Glyph>,
    /// The colour glyphs, drawn over `ink`; `None` when there are none.
    pub(super) colour: Option<Arc<Glyph>>,
}

/// The blocks drawn last. Moving, turning and fading a block only resamples its coverage, so the
/// glyphs are drawn again only when the text, the face or the spacing change.
pub(super) static COVERS: Mutex<Vec<(u64, Arc<Cover>)>> = Mutex::new(Vec::new());
pub(super) const KEPT_COVERS: usize = 8;

/// The same for the same glyphs in the same places.
pub(super) fn block_id(face: &Face, block: &Block<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    (face.key, block.text, block.align as u8, block.fixed_digits).hash(&mut hasher);
    [block.size, block.tracking, block.leading]
        .map(f32::to_bits)
        .hash(&mut hasher);
    parse_style(block.style).hash(&mut hasher);
    hasher.finish()
}

pub(super) fn draw_block(face: &Arc<Face>, block: &Block<'_>) -> Arc<Cover> {
    let id = block_id(face, block);
    if let Some((_, found)) = locked(&COVERS).iter().find(|(key, _)| *key == id) {
        return found.clone();
    }
    let cover = Arc::new(draw_lines(face, block));
    let mut kept = locked(&COVERS);
    if kept.len() >= KEPT_COVERS {
        kept.remove(0);
    }
    kept.push((id, cover.clone()));
    cover
}

pub(super) fn draw_lines(face: &Arc<Face>, block: &Block<'_>) -> Cover {
    let em = block.size.max(1.0);
    let Laid {
        lines,
        widest,
        pitch,
        ascent,
        height: tall,
    } = lay_lines(face, block);
    let width = ((widest.ceil() as usize) + 2 * PAD).clamp(1, MAX_SIDE);
    let height = ((tall.ceil() as usize) + 2 * PAD).clamp(1, MAX_SIDE);
    let mut bytes = vec![0u8; width * height];
    let mut colour: Vec<u8> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let indent = line_indent(block.align, widest, line.width);
        let baseline = PAD as f32 + ascent + pitch * n as f32;
        for placed in &line.glyphs {
            let (ox, oy) = (PAD as f32 + indent + placed.x, baseline - placed.up);
            if let Some(tile) =
                colour::tile(&placed.face.shaper, ttf_parser::GlyphId(placed.id.0), em)
            {
                if colour.is_empty() {
                    colour = vec![0u8; width * height * 4];
                }
                over(
                    &mut colour,
                    (width, height),
                    &tile,
                    ox.round() as i64,
                    oy.round() as i64,
                );
                continue;
            }
            let glyph = placed.id.with_scale_and_position(
                placed.face.scale(em),
                point(PAD as f32 + indent + placed.x, baseline - placed.up),
            );
            let Some(outline) = placed.face.glyphs.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            let (left, top) = (bounds.min.x as i64, bounds.min.y as i64);
            outline.draw(|x, y, c| {
                let (x, y) = (left + i64::from(x), top + i64::from(y));
                if (0..width as i64).contains(&x) && (0..height as i64).contains(&y) {
                    let at = y as usize * width + x as usize;
                    bytes[at] = bytes[at].saturating_add((c * 255.0).round() as u8);
                }
            });
        }
    }
    Cover {
        width,
        height,
        ink: Arc::new(Glyph::new([0.0; 2], (width, height), bytes, false)),
        colour: (!colour.is_empty())
            .then(|| Arc::new(Glyph::new([0.0; 2], (width, height), colour, true))),
    }
}

/// `tile` (premultiplied) laid over `canvas` (premultiplied RGBA) with its origin at `(ox, oy)`.
pub(super) fn over(canvas: &mut [u8], size: (usize, usize), tile: &colour::Tile, ox: i64, oy: i64) {
    for ty in 0..tile.h {
        for tx in 0..tile.w {
            let (x, y) = (
                ox + i64::from(tile.x) + tx as i64,
                oy + i64::from(tile.y) + ty as i64,
            );
            if !(0..size.0 as i64).contains(&x) || !(0..size.1 as i64).contains(&y) {
                continue;
            }
            let src = &tile.rgba[(ty * tile.w + tx) * 4..][..4];
            let dst = &mut canvas[(y as usize * size.0 + x as usize) * 4..][..4];
            let keep = 255 - u16::from(src[3]);
            for c in 0..4 {
                dst[c] =
                    (u16::from(src[c]) + (u16::from(dst[c]) * keep + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// The coverage at `(x, y)` of a bitmap, bilinear; what is outside is nothing.
pub(super) fn sample(cover: &[u8], size: (usize, usize), x: f32, y: f32) -> f32 {
    sample_channel(cover, size, 1, 0, x, y)
}

/// [`sample`] of channel `ch` of a bitmap that has `stride` channels.
pub(super) fn sample_channel(
    cover: &[u8],
    size: (usize, usize),
    stride: usize,
    ch: usize,
    x: f32,
    y: f32,
) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (px, py) = (x0 as i64, y0 as i64);
    if (0..size.0 as i64 - 1).contains(&px) && (0..size.1 as i64 - 1).contains(&py) {
        // All four pixels are inside, as nearly always.
        let first = (py as usize * size.0 + px as usize) * stride + ch;
        let below = first + size.0 * stride;
        let of = |at: usize| f32::from(cover[at]);
        let top = of(first) * (1.0 - fx) + of(first + stride) * fx;
        let bottom = of(below) * (1.0 - fx) + of(below + stride) * fx;
        return top * (1.0 - fy) + bottom * fy;
    }
    let at = |dx: i64, dy: i64| -> f32 {
        let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
        if (0..size.0 as i64).contains(&px) && (0..size.1 as i64).contains(&py) {
            f32::from(cover[(py as usize * size.0 + px as usize) * stride + ch])
        } else {
            0.0
        }
    };
    let top = at(0, 0) * (1.0 - fx) + at(1, 0) * fx;
    let bottom = at(0, 1) * (1.0 - fx) + at(1, 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// `block` drawn with `font` on a canvas of `width` x `height`, as straight RGBA: the colour
/// everywhere, and the alpha where there are glyphs.
pub fn rasterise_with(font: &Arc<Face>, block: &Block<'_>, width: u32, height: u32) -> Vec<u8> {
    let drawn = (!block.text.trim().is_empty()).then(|| draw_block(font, block));
    Lettering::of_cover(drawn.as_deref(), block, (width, height)).rgba()
}
