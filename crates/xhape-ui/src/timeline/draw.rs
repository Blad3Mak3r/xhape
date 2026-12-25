//! The drawing of the lanes: the tiles of the clips, and the curves over them.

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

/// The rings that mark the points of a curve and the grips that make a fade, centred on `points`.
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
