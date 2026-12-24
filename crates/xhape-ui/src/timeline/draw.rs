//! The drawing of the lanes: the tiles of the clips, the fades and the envelopes.

use super::*;

/// Bytes of pictures kept for the clips; the least recently used go first.
const CACHE_BYTES: usize = 96 << 20;

/// The pictures drawn for the clips, by what they show, bounded in size.
#[derive(Default)]
pub(super) struct TileCache {
    tiles: HashMap<TileReq, (Image, usize, u64)>,
    bytes: usize,
    clock: u64,
}

impl TileCache {
    /// The picture of `req`, drawn the first time. `None` when the media it needs is not there.
    pub(super) fn get(&mut self, req: &TileReq, media: &Media) -> Option<Image> {
        self.clock += 1;
        if let Some(found) = self.tiles.get_mut(req) {
            found.2 = self.clock;
            return Some(found.0.clone());
        }
        let tile = match req {
            TileReq::Wave { asset, .. } => draw_wave(media.audio.get(asset)?.peaks.as_ref()?, req),
            TileReq::Thumbs { asset, .. } => {
                draw_thumbs(media.video.get(asset)?.strip.as_ref()?, req)
            }
        };
        let buffer =
            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&tile.rgba, tile.width, tile.height);
        let size = tile.rgba.len();
        let image = Image::from_rgba8(buffer);
        self.tiles
            .insert(req.clone(), (image.clone(), size, self.clock));
        self.bytes += size;
        while self.bytes > CACHE_BYTES {
            let Some(oldest) = self
                .tiles
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(req, _)| req.clone())
            else {
                break;
            };
            if let Some((_, size, _)) = self.tiles.remove(&oldest) {
                self.bytes -= size;
            }
        }
        Some(image)
    }
}

pub(super) fn kind_number(kind: Kind) -> i32 {
    match kind {
        Kind::Audio => 0,
        Kind::Video => 1,
        Kind::Notes => 2,
        Kind::Midi => 3,
        Kind::Osc => 4,
        Kind::Dmx => 5,
        Kind::Voice => 6,
    }
}

pub(super) fn color([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// Polylines as the commands of one Slint `Path`; empty without points.
pub(super) fn path(lines: &[Vec<(f64, f64)>]) -> SharedString {
    let mut commands = String::new();
    for (n, (x, y)) in lines.iter().flat_map(|line| line.iter().enumerate()) {
        let _ = write!(
            commands,
            "{} {x:.1} {y:.1} ",
            if n == 0 { 'M' } else { 'L' }
        );
    }
    commands.into()
}

/// Width of the columns the part a fade takes away is shaded with, and the most columns one fade gets.
const SHADE_PX: f64 = 2.0;
const SHADE_COLUMNS: f64 = 1200.0;
/// Room around a fade's line for its stroke.
const FADE_MARGIN: f64 = 6.0;

/// What is drawn for one fade, in the pixels of a box of its own: it starts `x` pixels from the clip's left edge and is
/// `width` wide. The GPU renderer draws a path as big as a long clip out of place, so each fade gets only its own width.
#[derive(Default)]
pub(super) struct FadeDrawing {
    x: f64,
    width: f64,
    line: SharedString,
    area: SharedString,
    area_width: f64,
}

pub(super) fn fade_draw(line: &[(f64, f64)]) -> FadeDraw {
    let drawing = fade_drawing(line);
    FadeDraw {
        x: len(drawing.x),
        w: len(drawing.width),
        line: drawing.line,
        area: drawing.area,
        area_w: len(drawing.area_width),
    }
}

pub(super) fn fade_drawing(line: &[(f64, f64)]) -> FadeDrawing {
    let Some(first) = line.first() else {
        return FadeDrawing::default();
    };
    let x = first.0 - FADE_MARGIN;
    let local: Vec<(f64, f64)> = line.iter().map(|&(px, py)| (px - x, py)).collect();
    let (first, last) = (local[0], local[local.len() - 1]);
    // The part a fade takes away is above its line: stroked columns, because the GPU renderer does not fill a large
    // concave shape right and draws strokes well.
    let step = SHADE_PX.max((last.0 - first.0) / SHADE_COLUMNS);
    let mut area = String::new();
    let mut segment = 0;
    let mut column = first.0 + step / 2.0;
    while column < last.0 + 1.0 {
        while segment + 2 < local.len() && local[segment + 1].0 < column {
            segment += 1;
        }
        let ((x0, y0), (x1, y1)) = (local[segment], local[segment + 1]);
        let y = if x1 > x0 {
            y0 + (y1 - y0) * ((column - x0) / (x1 - x0)).clamp(0.0, 1.0)
        } else {
            y0
        };
        if y > 0.5 {
            let _ = write!(area, "M {column:.1} 0 L {column:.1} {y:.1} ");
        }
        column += step;
    }
    FadeDrawing {
        x,
        width: last.0 + FADE_MARGIN,
        line: path(std::slice::from_ref(&local)),
        area: area.into(),
        area_width: step,
    }
}

/// The rings that mark the points of a curve and the ends of the fades, centred on `points`.
pub(super) fn circles(points: &[(f64, f64)]) -> SharedString {
    const RADIUS: f64 = 4.0;
    let mut commands = String::new();
    for (x, y) in points {
        let _ = write!(
            commands,
            "M {:.1} {y:.1} a {RADIUS} {RADIUS} 0 1 0 {1} 0 a {RADIUS} {RADIUS} 0 1 0 -{1} 0 z ",
            x - RADIUS,
            RADIUS * 2.0
        );
    }
    commands.into()
}

/// What the handles that bend a line end in: a square for that of its first end, a diamond for that of its second.
pub(super) fn bend_grips(bends: &[[[(f64, f64); 2]; 2]]) -> SharedString {
    let mut commands = String::new();
    for [[_, (x, y)], [_, (dx, dy)]] in bends {
        let _ = write!(
            commands,
            "M {:.1} {:.1} h 6 v 6 h -6 z M {dx:.1} {:.1} l 4 4 l -4 4 l -4 -4 z ",
            x - 3.0,
            y - 3.0,
            dy - 4.0
        );
    }
    commands.into()
}
