//! The pictures a clip block shows over its body: the waveform of audio and the thumbnails of video,
//! drawn on the CPU into RGBA tiles that cover only what is near the view. A tile is described by a
//! [`TileReq`], which is also its key in the cache of whoever shows it.

/// What a waveform is drawn from: `[min, max]` signed-byte pairs, `per_second` of them per second.
#[derive(Debug, Clone, PartialEq)]
pub struct Peaks {
    pub per_second: u32,
    pub values: Vec<i8>,
}

/// The thumbnails of a video: `count` pictures of `tile_w` x `tile_h`, side by side, the `i`th showing
/// the video at `i * seconds`.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub tile_w: u32,
    pub tile_h: u32,
    pub count: u32,
    pub seconds: f64,
    /// RGBA, `tile_w * count` pixels wide.
    pub rgba: Vec<u8>,
}

/// Pixels of a tile drawn at a time: scrolling asks for another one once per chunk, not at every pixel.
const SLICE_CHUNK: f64 = 512.0;

/// The part of a wave that is worth drawing: the `width` pixels of a clip that starts `origin` pixels
/// from the origin of the timeline, cut to what is on screen plus a screenful each side, in whole chunks.
/// Equal ends mean nothing shows.
pub fn slice(origin: f64, width: f64, view_left: f64, view_width: f64) -> (u32, u32) {
    let margin = view_width.max(SLICE_CHUNK);
    let clamp = |x: f64| x.clamp(0.0, width);
    let x0 = clamp(((view_left - margin - origin) / SLICE_CHUNK).floor() * SLICE_CHUNK);
    let x1 = clamp(((view_left + view_width + margin - origin) / SLICE_CHUNK).ceil() * SLICE_CHUNK);
    if x1 > x0 {
        (x0 as u32, x1 as u32)
    } else {
        (0, 0)
    }
}

/// A picture to draw, in logical pixels (`scale` device pixels each). Floats are kept as bits so a
/// request can be a key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TileReq {
    Wave {
        asset: String,
        /// The stretch of the wave that is drawn, in pixels from where the clip's audio starts.
        x0: u32,
        x1: u32,
        height: u32,
        scale: u32,
        px_per_second: u64,
        start_seconds: u64,
        color: [u8; 3],
    },
    Thumbs {
        asset: String,
        x0: u32,
        x1: u32,
        height: u32,
        scale: u32,
        px_per_frame: u64,
        /// Frames of the video the clip starts at, at the timeline's real rate.
        offset_frames: u64,
        fps: u64,
    },
}

impl TileReq {
    pub fn asset(&self) -> &str {
        match self {
            Self::Wave { asset, .. } | Self::Thumbs { asset, .. } => asset,
        }
    }

    /// Logical width and height.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Wave { x0, x1, height, .. } | Self::Thumbs { x0, x1, height, .. } => {
                (x1 - x0, *height)
            }
        }
    }
}

/// A drawn tile, RGBA with straight alpha.
#[derive(Debug, Clone)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The waveform of `req` (a `Wave`), as `src/timeline/waveform.ts` draws it: one column per peak
/// window, from the lowest low to the highest high, at 80% opacity.
pub fn draw_wave(peaks: &Peaks, req: &TileReq) -> Tile {
    draw_wave_alpha(peaks, req, 0.8)
}

/// A translucent waveform over the VJ filmstrip. Bake the alpha into the pixels so the
/// thumbnails remain visible underneath, independently of the UI renderer's item opacity.
pub fn draw_transport_wave(peaks: &Peaks, req: &TileReq) -> Tile {
    draw_wave_alpha(peaks, req, 0.3)
}

fn draw_wave_alpha(peaks: &Peaks, req: &TileReq, opacity: f64) -> Tile {
    let TileReq::Wave {
        x0,
        x1,
        height,
        scale,
        px_per_second,
        start_seconds,
        color,
        ..
    } = req
    else {
        return Tile {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
    };
    let scale = (*scale).max(1);
    let (w, h) = ((x1 - x0) * scale, height * scale);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let (pps, start) = (
        f64::from_bits(*px_per_second).max(1e-9),
        f64::from_bits(*start_seconds),
    );
    let per_second = f64::from(peaks.per_second);
    let pairs = peaks.values.len() / 2;
    let mid = f64::from(h) / 2.0;
    let reach = mid - 3.0 * f64::from(scale);
    for dx in 0..w {
        let x = f64::from(*x0) + f64::from(dx) / f64::from(scale);
        let first = ((start + x / pps) * per_second).floor().max(0.0) as usize;
        let last = (((start + (x + 1.0 / f64::from(scale)) / pps) * per_second).ceil() as usize)
            .max(first + 1);
        if first >= pairs {
            break;
        }
        let (mut low, mut high) = (127i32, -128i32);
        for i in first..last.min(pairs) {
            low = low.min(i32::from(peaks.values[i * 2]));
            high = high.max(i32::from(peaks.values[i * 2 + 1]));
        }
        let top = mid - f64::from(high.max(0)) / 127.0 * reach;
        let bottom = mid + f64::from((-low).max(0)) / 128.0 * reach;
        fill_column(
            &mut rgba,
            w,
            h,
            dx,
            top,
            bottom.max(top + f64::from(scale)),
            *color,
            opacity,
        );
    }
    Tile {
        width: w,
        height: h,
        rgba,
    }
}

/// Paints `[top, bottom)` of column `x`, the ends weighted by how much of their pixel is covered.
#[allow(clippy::too_many_arguments)]
fn fill_column(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x: u32,
    top: f64,
    bottom: f64,
    color: [u8; 3],
    opacity: f64,
) {
    let first = top.floor().max(0.0) as u32;
    let last = (bottom.ceil() as u32).min(h);
    for y in first..last {
        let cover = (f64::from(y + 1).min(bottom) - f64::from(y).max(top)).clamp(0.0, 1.0);
        let at = ((y * w + x) * 4) as usize;
        rgba[at..at + 3].copy_from_slice(&color);
        rgba[at + 3] = (cover * opacity * 255.0).round() as u8;
    }
}

/// The thumbnails of `req` (a `Thumbs`): each tile as tall as the clip and showing the video where it
/// starts on the timeline (`src/components/VideoBlock.tsx`), sampled from the strip without smoothing.
pub fn draw_thumbs(strip: &Strip, req: &TileReq) -> Tile {
    let TileReq::Thumbs {
        x0,
        x1,
        height,
        scale,
        px_per_frame,
        offset_frames,
        fps,
        ..
    } = req
    else {
        return Tile {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
    };
    let scale = (*scale).max(1);
    let (w, h) = ((x1 - x0) * scale, height * scale);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let (ppf, fps) = (f64::from_bits(*px_per_frame), f64::from_bits(*fps));
    let tile = f64::from(strip.tile_w) * f64::from(*height) / f64::from(strip.tile_h);
    let strip_w = (strip.tile_w * strip.count) as usize;
    for dx in 0..w {
        let x = f64::from(*x0) + f64::from(dx) / f64::from(scale);
        let k = (x / tile).floor();
        let seconds = (f64::from_bits(*offset_frames) + k * tile / ppf) / fps;
        let index = ((seconds / strip.seconds).floor().max(0.0) as u32).min(strip.count - 1);
        let local = (x - k * tile) / tile;
        let sx = (index * strip.tile_w) as usize
            + ((local * f64::from(strip.tile_w)) as usize).min(strip.tile_w as usize - 1);
        for y in 0..h {
            let sy = ((f64::from(y) / f64::from(h)) * f64::from(strip.tile_h)) as usize;
            let from = (sy.min(strip.tile_h as usize - 1) * strip_w + sx) * 4;
            let at = ((y * w + dx) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&strip.rgba[from..from + 4]);
        }
    }
    Tile {
        width: w,
        height: h,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave_req(x1: u32) -> TileReq {
        TileReq::Wave {
            asset: "a".into(),
            x0: 0,
            x1,
            height: 40,
            scale: 1,
            px_per_second: 10f64.to_bits(),
            start_seconds: 0f64.to_bits(),
            color: [10, 20, 30],
        }
    }

    #[test]
    fn slice_should_cover_the_view_and_a_screenful_each_side_in_whole_chunks() {
        let (x0, x1) = slice(0.0, 100_000.0, 10_000.0, 1_000.0);
        assert_eq!((x0, x1), (8_704, 12_288));
        assert_eq!(
            slice(5_000.0, 100.0, 0.0, 800.0),
            (0, 0),
            "a clip far to the right shows nothing"
        );
    }

    #[test]
    fn a_loud_stretch_should_draw_taller_than_a_quiet_one() {
        // Two seconds at 10 px a second: quiet then loud, 10 peaks a second.
        let mut values = Vec::new();
        for i in 0..20 {
            let level: i8 = if i < 10 { 10 } else { 100 };
            values.extend([-level, level]);
        }
        let peaks = Peaks {
            per_second: 10,
            values,
        };
        let tile = draw_wave(&peaks, &wave_req(20));
        let lit = |x: u32| {
            (0..tile.height)
                .filter(|y| tile.rgba[((y * tile.width + x) * 4 + 3) as usize] > 0)
                .count()
        };
        assert!(lit(15) > lit(5) * 3, "{} vs {}", lit(15), lit(5));
    }

    #[test]
    fn transport_wave_should_be_translucent_without_changing_cue_wave_opacity() {
        let peaks = Peaks {
            per_second: 10,
            values: [-128, 127].repeat(4),
        };
        let req = wave_req(4);
        let transport = draw_transport_wave(&peaks, &req);
        let cue = draw_wave(&peaks, &req);
        let max_alpha = |tile: &Tile| tile.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).max();
        assert_eq!(max_alpha(&transport), Some(77));
        assert_eq!(max_alpha(&cue), Some(204));
        assert_eq!(transport.rgba[3], 0);
    }

    #[test]
    fn a_tile_at_scale_two_should_have_twice_the_pixels() {
        let peaks = Peaks {
            per_second: 10,
            values: [-50i8, 50].repeat(20),
        };
        let mut req = wave_req(4);
        if let TileReq::Wave { scale, .. } = &mut req {
            *scale = 2;
        }
        let tile = draw_wave(&peaks, &req);
        assert_eq!((tile.width, tile.height), (8, 80));
    }

    #[test]
    fn thumbs_should_show_the_picture_of_where_each_tile_starts() {
        // Two pictures of 2x2: the first red, the second blue; one second each.
        let mut rgba = Vec::new();
        for _y in 0..2 {
            rgba.extend([
                255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
            ]);
        }
        let strip = Strip {
            tile_w: 2,
            tile_h: 2,
            count: 2,
            seconds: 1.0,
            rgba,
        };
        let req = TileReq::Thumbs {
            asset: "v".into(),
            x0: 0,
            x1: 8,
            height: 2,
            scale: 1,
            px_per_frame: 1f64.to_bits(),
            offset_frames: 0f64.to_bits(),
            fps: 2f64.to_bits(),
        };
        // Tiles are 2 px wide and 1 px is half a second: the 2nd tile (x 2..4) starts at 1 s.
        let tile = draw_thumbs(&strip, &req);
        assert_eq!(&tile.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&tile.rgba[2 * 4..2 * 4 + 4], &[0, 0, 255, 255]);
    }
}
