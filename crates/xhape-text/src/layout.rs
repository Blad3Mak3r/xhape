use super::*;

/// A glyph of a line: its face, its id there, and where it sits against the start of the line and
/// its baseline (up is positive).
pub(super) struct Placed {
    pub(super) face: Arc<Face>,
    pub(super) id: GlyphId,
    pub(super) x: f32,
    pub(super) up: f32,
    /// Where its character is in the line, in bytes.
    pub(super) at: usize,
}

/// One line of glyphs, and how long the line is.
pub(super) struct Line {
    pub(super) glyphs: Vec<Placed>,
    pub(super) width: f32,
}

/// Whether `ch` joins the glyph before it instead of having a face of its own: a zero width joiner
/// or mark, or a variation selector, which no font has in its cmap.
pub(super) fn joins(ch: char) -> bool {
    matches!(ch, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// `line` cut into runs of the same face, as `face_of` picks it for each character.
pub(super) fn split_runs<F: PartialEq>(
    line: &str,
    mut face_of: impl FnMut(char) -> F,
) -> Vec<(F, &str)> {
    let mut runs: Vec<(F, usize, usize)> = Vec::new();
    for (at, ch) in line.char_indices() {
        let end = at + ch.len_utf8();
        match runs.last_mut() {
            Some(last) if joins(ch) => last.2 = end,
            _ => {
                let face = face_of(ch);
                match runs.last_mut() {
                    Some(last) if last.0 == face => last.2 = end,
                    _ => runs.push((face, at, end)),
                }
            }
        }
    }
    runs.into_iter()
        .map(|(face, from, to)| (face, &line[from..to]))
        .collect()
}

/// The face that draws `ch`: the chosen one, else one of the system that has it, else the bundled
/// Inter; the chosen one again (its blank glyph) when nobody has it.
pub(super) fn face_for(chosen: &Arc<Face>, want: (u16, Style), ch: char) -> Arc<Face> {
    if chosen.has(ch) || ch.is_whitespace() {
        return chosen.clone();
    }
    if let Some(found) = fonts().covering(ch, want) {
        return found;
    }
    let inter = bundled(want.0);
    if inter.has(ch) { inter } else { chosen.clone() }
}

pub(super) fn layout_line(
    chosen: &Arc<Face>,
    want: (u16, Style),
    em: f32,
    line: &str,
    tracking: f32,
    fixed_digits: bool,
) -> Line {
    use harfrust::{Buffer, Feature, ShapeOptions, ShaperFont, Tag};
    let mut glyphs = Vec::with_capacity(line.len());
    let mut pen = 0.0;
    // Space between glyphs would show a ligature as one stuck glyph: ligatures are off then.
    let off = |tag: &[u8; 4]| Feature::new(Tag::new(tag), 0, ..);
    let mut features = Vec::new();
    if tracking != 0.0 {
        features.extend([off(b"liga"), off(b"clig")]);
    }
    if fixed_digits {
        features.push(off(b"kern"));
    }
    let mut start = 0;
    for (face, run) in split_runs(line, |ch| face_for(chosen, want, ch)) {
        let k = em / face.upem;
        let mut buffer = Buffer::new();
        buffer.push_str(run);
        buffer.guess_segment_properties();
        let options = ShapeOptions::new().features(&features);
        // A font too broken to shape draws nothing.
        if harfrust::shape(&ShaperFont::new(&face.shaper), &mut buffer, options).is_err() {
            start += run.len();
            continue;
        }
        let advance = |digit| {
            face.advances
                .advance_width(face.glyph(digit))
                .unwrap_or(0.0)
                * k
        };
        let widest = ('0'..='9').map(advance).fold(0.0, f32::max);
        for (info, pos) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let own = pos.x_advance as f32 * k;
            let digit = run.as_bytes()[info.cluster as usize].is_ascii_digit();
            let room = if fixed_digits && digit { widest } else { own };
            glyphs.push(Placed {
                face: face.clone(),
                id: GlyphId::new(info.glyph_id),
                x: pen + (room - own) / 2.0 + pos.x_offset as f32 * k,
                up: pos.y_offset as f32 * k,
                at: start + info.cluster as usize,
            });
            pen += room + tracking;
        }
        start += run.len();
    }
    Line {
        glyphs,
        width: if line.is_empty() { 0.0 } else { pen - tracking },
    }
}

/// The lines of a block, before they are drawn.
pub(super) struct Laid {
    pub(super) lines: Vec<Line>,
    pub(super) widest: f32,
    /// From a baseline to the next.
    pub(super) pitch: f32,
    /// From the top of the block to its first baseline.
    pub(super) ascent: f32,
    pub(super) height: f32,
}

pub(super) fn lay_lines(face: &Arc<Face>, block: &Block<'_>) -> Laid {
    let em = block.size.max(1.0);
    let want = parse_style(block.style);
    let k = em / face.upem;
    let ascent = face.metrics.ascent * k;
    let tall = ascent - face.metrics.descent * k;
    let tracking = block.tracking * em;
    let lines: Vec<Line> = block
        .text
        .split('\n')
        .map(|line| layout_line(face, want, em, line, tracking, block.fixed_digits))
        .collect();
    let pitch = (tall + face.metrics.leading * k + block.leading * em).max(1.0);
    Laid {
        widest: lines.iter().map(|l| l.width).fold(0.0, f32::max),
        pitch,
        ascent,
        height: pitch * (lines.len() - 1) as f32 + tall,
        lines,
    }
}

/// Where a line of `width` starts in a block of `widest`.
pub(super) fn line_indent(align: Align, widest: f32, width: f32) -> f32 {
    match align {
        Align::Left => 0.0,
        Align::Center => (widest - width) / 2.0,
        Align::Right => widest - width,
    }
}
