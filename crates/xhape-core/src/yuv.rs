//! Semi-planar pictures: a plane of luma, then one of interleaved chroma, which has half the columns and either half the
//! rows (4:2:0: NV12 and P010, what a GPU decoder hands over) or all of them (4:2:2: NV16, what cameras, capture cards and
//! NDI give). The pictures are kept as they are for the GPU to convert; [`yuv_to_rgba`] is the same conversion on the CPU,
//! and the one the shader is checked against. Chroma is interpolated bilinearly, sited as MPEG-2 has it: on the even luma
//! columns and, when it has half the rows, between two luma rows.

use std::sync::Arc;

/// The colour matrix of a picture: how luma and chroma make red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YuvMatrix {
    /// BT.601 (SMPTE 170M, BT.470 BG), standard definition.
    Bt601,
    /// BT.709, high definition.
    Bt709,
    /// BT.2020 non-constant luminance.
    Bt2020,
}

impl YuvMatrix {
    /// `[red from Cr, green from Cb, green from Cr, blue from Cb]`, the factors of
    /// `R = Y + a Cr`, `G = Y - b Cb - c Cr`, `B = Y + d Cb` with Cb and Cr from -0.5 to 0.5.
    pub fn factors(self) -> [f32; 4] {
        let (kr, kb) = match self {
            Self::Bt601 => (0.299_f32, 0.114_f32),
            Self::Bt709 => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1.0 - kr - kb;
        let (red, blue) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
        [red, blue * kb / kg, red * kr / kg, blue]
    }
}

/// Whether luma and chroma use all their values (full, JPEG) or leave room at both ends (limited,
/// MPEG: 16 to 235 and 16 to 240 in 8 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YuvRange {
    Limited,
    Full,
}

/// How a semi-planar picture is laid out and read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YuvFormat {
    /// 16-bit samples (P010: 10 bits in the high end), else 8-bit (NV12).
    pub wide: bool,
    /// Each row of luma has one of chroma (4:2:2), else every two share it (4:2:0).
    pub every_row: bool,
    pub matrix: YuvMatrix,
    pub range: YuvRange,
}

impl YuvFormat {
    /// What the conversion needs, in the units of a sample (0 to 255, or 0 to 65535): the scale of
    /// a normalised sample, the luma offset and span, the chroma centre and span.
    pub fn levels(self) -> [f32; 5] {
        match (self.wide, self.range) {
            (false, YuvRange::Limited) => [255.0, 16.0, 219.0, 128.0, 224.0],
            (false, YuvRange::Full) => [255.0, 0.0, 255.0, 128.0, 255.0],
            (true, YuvRange::Limited) => [65535.0, 4096.0, 56064.0, 32768.0, 57344.0],
            (true, YuvRange::Full) => [65535.0, 0.0, 65472.0, 32768.0, 65472.0],
        }
    }

    /// Bytes of a sample.
    fn sample(self) -> usize {
        if self.wide { 2 } else { 1 }
    }

    /// Pairs of samples in the chroma plane's rows and its rows, for a picture of `width` x `height`.
    pub fn chroma_size(self, width: u32, height: u32) -> (u32, u32) {
        let rows = if self.every_row {
            height
        } else {
            height.div_ceil(2)
        };
        (width.div_ceil(2), rows)
    }

    /// The rows of chroma for each one of luma.
    pub fn chroma_rows(self) -> f32 {
        if self.every_row { 1.0 } else { 0.5 }
    }
}

/// Bytes of a picture: its luma plane then its chroma plane, rows with no padding.
pub fn yuv_len(width: u32, height: u32, format: YuvFormat) -> usize {
    let (cw, ch) = format.chroma_size(width, height);
    (width as usize * height as usize + cw as usize * ch as usize * 2) * format.sample()
}

/// `data` (see [`yuv_len`]) as packed RGBA, every pixel opaque, with the values the GPU's
/// conversion gives (sRGB encoded as the picture is, not light).
pub fn yuv_to_rgba(data: &[u8], width: u32, height: u32, format: YuvFormat) -> Vec<u8> {
    let mut out = Vec::new();
    yuv_to_rgba_into(data, width, height, format, &mut out);
    out
}

/// [`yuv_to_rgba`] into `out`, which is cleared and resized, so a caller can reuse one buffer.
pub fn yuv_to_rgba_into(
    data: &[u8],
    width: u32,
    height: u32,
    format: YuvFormat,
    out: &mut Vec<u8>,
) {
    let (w, h) = (width as usize, height as usize);
    out.clear();
    out.resize(w * h * 4, 255);
    if data.len() != yuv_len(width, height, format) {
        return;
    }
    let [_, y_offset, y_span, c_centre, c_span] = format.levels();
    let [rv, gu, gv, bu] = format.matrix.factors();
    let sample = |at: usize| -> f32 {
        if format.wide {
            f32::from(u16::from_le_bytes([data[at * 2], data[at * 2 + 1]]))
        } else {
            f32::from(data[at])
        }
    };
    let (cw, ch) = format.chroma_size(width, height);
    let (cw, ch) = (cw as usize, ch as usize);
    let chroma = w * h;
    let pair = |i: usize, j: usize| {
        let at = chroma + (j * cw + i) * 2;
        (sample(at), sample(at + 1))
    };
    for y in 0..h {
        // Chroma row `j` is luma row `j`, or sits between 2j and 2j + 1.
        let fy = (y as f32 + 0.5) * format.chroma_rows() - 0.5;
        let (j0, ty) = (fy.floor(), fy - fy.floor());
        let rows = [
            (j0.max(0.0) as usize).min(ch - 1),
            ((j0 + 1.0).max(0.0) as usize).min(ch - 1),
        ];
        for x in 0..w {
            let fx = x as f32 * 0.5;
            let (i0, tx) = (fx.floor() as usize, fx.fract());
            let cols = [i0.min(cw - 1), (i0 + 1).min(cw - 1)];
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let top = (pair(cols[0], rows[0]), pair(cols[1], rows[0]));
            let bottom = (pair(cols[0], rows[1]), pair(cols[1], rows[1]));
            let row = |(l, r): ((f32, f32), (f32, f32))| (mix(l.0, r.0, tx), mix(l.1, r.1, tx));
            let (t, b) = (row(top), row(bottom));
            let cb = (mix(t.0, b.0, ty) - c_centre) / c_span;
            let cr = (mix(t.1, b.1, ty) - c_centre) / c_span;
            let luma = (sample(y * w + x) - y_offset) / y_span;
            let rgb = [luma + rv * cr, luma - gu * cb - gv * cr, luma + bu * cb];
            let p = (y * w + x) * 4;
            for (o, v) in out[p..p + 3].iter_mut().zip(rgb) {
                *o = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
}

/// A zeroed shared slice, for its maker to fill in place before anyone else holds it.
pub fn zeroed(len: usize) -> Arc<[u8]> {
    // SAFETY: zero is a valid `u8`.
    unsafe { Arc::<[u8]>::new_zeroed_slice(len).assume_init() }
}

/// The planes of a 4:2:2 picture whose rows, of `stride` bytes, have each luma sample beside one of chroma: after it
/// (UYVY), or before it when `luma_first` (YUYV). `None` when `data` is too short for it.
pub fn unpacked(
    data: &[u8],
    stride: usize,
    (width, height): (u32, u32),
    luma_first: bool,
) -> Option<Arc<[u8]>> {
    let (w, h) = (width as usize, height as usize);
    let chroma_row = w.next_multiple_of(2);
    let row = chroma_row * 2;
    if w == 0 || h == 0 || stride < row || data.len() < stride * (h - 1) + row {
        return None;
    }
    let mut planes = zeroed((w + chroma_row) * h);
    let (luma, chroma) = Arc::get_mut(&mut planes)?.split_at_mut(w * h);
    let (luma, chroma) = (
        luma.chunks_exact_mut(w),
        chroma.chunks_exact_mut(chroma_row),
    );
    for ((luma, chroma), from) in luma.zip(chroma).zip(data.chunks(stride)) {
        let (pairs, _) = from[..row].as_chunks::<2>();
        if luma_first {
            every_other::<0>(pairs, luma);
            every_other::<1>(pairs, chroma);
        } else {
            every_other::<1>(pairs, luma);
            every_other::<0>(pairs, chroma);
        }
    }
    Some(planes)
}

/// The byte `AT` of each pair. Read as numbers of 16 bits the compiler takes many at a time, which is three times as fast
/// as taking the byte.
fn every_other<const AT: usize>(pairs: &[[u8; 2]], out: &mut [u8]) {
    for (out, pair) in out.iter_mut().zip(pairs) {
        *out = (u16::from_le_bytes(*pair) >> (8 * AT)) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITED_709: YuvFormat = YuvFormat {
        wide: false,
        every_row: false,
        matrix: YuvMatrix::Bt709,
        range: YuvRange::Limited,
    };

    fn flat(y: u8, u: u8, v: u8, format: YuvFormat) -> Vec<u8> {
        let mut data = vec![y; 4];
        data.extend([u, v]);
        assert_eq!(data.len(), yuv_len(2, 2, format));
        data
    }

    #[test]
    fn limited_range_ends_should_be_black_and_white() {
        let white = yuv_to_rgba(&flat(235, 128, 128, LIMITED_709), 2, 2, LIMITED_709);
        assert_eq!(&white[..4], [255, 255, 255, 255]);
        let black = yuv_to_rgba(&flat(16, 128, 128, LIMITED_709), 2, 2, LIMITED_709);
        assert_eq!(&black[..4], [0, 0, 0, 255]);
    }

    #[test]
    fn full_range_should_use_every_value() {
        let full = YuvFormat {
            range: YuvRange::Full,
            ..LIMITED_709
        };
        let grey = yuv_to_rgba(&flat(255, 128, 128, full), 2, 2, full);
        assert_eq!(&grey[..3], [255, 255, 255]);
        let low = yuv_to_rgba(&flat(16, 128, 128, full), 2, 2, full);
        assert_eq!(&low[..3], [16, 16, 16]);
    }

    /// Red in BT.709 limited range is Y 63, Cb 102, Cr 240.
    #[test]
    fn a_saturated_colour_should_match_the_reference() {
        let red = yuv_to_rgba(&flat(63, 102, 240, LIMITED_709), 2, 2, LIMITED_709);
        let want = [255i16, 0, 0];
        for (got, want) in red.iter().zip(want) {
            assert!((i16::from(*got) - want).abs() <= 2, "{red:?}");
        }
    }

    #[test]
    fn ten_bit_limited_range_should_match_eight_bit() {
        let wide = YuvFormat {
            wide: true,
            ..LIMITED_709
        };
        let samples = |y: u16, u: u16, v: u16| -> Vec<u8> {
            [y, y, y, y, u, v]
                .iter()
                .flat_map(|s| (s << 6).to_le_bytes())
                .collect()
        };
        let white = yuv_to_rgba(&samples(940, 512, 512), 2, 2, wide);
        assert_eq!(&white[..4], [255, 255, 255, 255]);
        let black = yuv_to_rgba(&samples(64, 512, 512), 2, 2, wide);
        assert_eq!(&black[..3], [0, 0, 0]);
        let red = yuv_to_rgba(&samples(251, 408, 960), 2, 2, wide);
        assert!(red[0] >= 253 && red[1] <= 2 && red[2] <= 2, "{red:?}");
    }

    #[test]
    fn odd_sizes_should_round_chroma_up() {
        assert_eq!(LIMITED_709.chroma_size(5, 3), (3, 2));
        assert_eq!(yuv_len(5, 3, LIMITED_709), 15 + 12);
        let mut data = vec![235u8; 15];
        data.extend([128u8; 12]);
        let rgba = yuv_to_rgba(&data, 5, 3, LIMITED_709);
        assert_eq!(rgba.len(), 5 * 3 * 4);
        assert!(rgba.iter().all(|v| *v == 255));
    }

    #[test]
    fn a_row_of_chroma_for_each_of_luma_should_not_reach_the_others() {
        let format = YuvFormat {
            every_row: true,
            ..LIMITED_709
        };
        // Red over grey over red, in 2 x 3 pixels.
        let data = [63, 63, 126, 126, 63, 63, 102, 240, 128, 128, 102, 240];
        let rgba = yuv_to_rgba(&data, 2, 3, format);
        let rows: Vec<_> = rgba
            .as_chunks::<8>()
            .0
            .iter()
            .map(|row| &row[..3])
            .collect();
        assert!(rows[0][0] > 250 && rows[0][1] < 3, "{rows:?}");
        assert_eq!(rows[1], [128, 128, 128]);
        assert_eq!(rows[2], rows[0]);
    }

    #[test]
    fn samples_side_by_side_should_be_taken_apart() {
        // 3 x 2 pixels with rows of 10 bytes, 2 of them of padding.
        let uyvy = [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 11, 12, 13, 14, 15, 16, 17, 18];
        let planes = [2, 4, 6, 12, 14, 16, 1, 3, 5, 7, 11, 13, 15, 17];
        assert_eq!(
            unpacked(&uyvy, 10, (3, 2), false).as_deref(),
            Some(&planes[..])
        );
        let yuyv: Vec<u8> = uyvy
            .as_chunks()
            .0
            .iter()
            .flat_map(|[a, b]| [*b, *a])
            .collect();
        assert_eq!(
            unpacked(&yuyv, 10, (3, 2), true).as_deref(),
            Some(&planes[..])
        );
        assert_eq!(unpacked(&uyvy[..17], 10, (3, 2), false), None);
        assert_eq!(unpacked(&uyvy, 7, (3, 2), false), None);
    }
}
