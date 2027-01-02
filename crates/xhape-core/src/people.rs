//! A live picture with only its people, over nothing or over a background of its own, kept as what it is made of: the
//! whole picture and a small one that says where they are. A GPU puts them together, and [`OnlyPeople::rgba_into`] does
//! the same on the CPU where there is none.

use std::borrow::Cow;
use std::sync::Arc;

use crate::YuvFormat;

/// The people of a picture `size` pixels wide and high.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlyPeople {
    pub size: (u32, u32),
    /// The whole picture: planes of luma and chroma read as `yuv`, or packed RGBA (straight alpha).
    pub data: Arc<[u8]>,
    pub yuv: Option<YuvFormat>,
    /// A smaller picture of `small_size`, stretched over all of it: how much of each pixel is a person in the place of its
    /// alpha and, with `background`, what is behind them in its colours.
    pub small: Arc<[u8]>,
    pub small_size: (u32, u32),
    /// Without one it is transparent where there is nobody.
    pub background: bool,
}

impl OnlyPeople {
    /// Whether the data is the size its sizes need.
    pub fn fits(&self) -> bool {
        let ((w, h), (small_w, small_h)) = (self.size, self.small_size);
        let rgba = |w: u32, h: u32| w as usize * h as usize * 4;
        let data = match self.yuv {
            Some(format) => crate::yuv_len(w, h, format),
            None => rgba(w, h),
        };
        !self.small.is_empty()
            && self.small.len() == rgba(small_w, small_h)
            && self.data.len() == data
    }

    /// The picture as packed RGBA with straight alpha.
    pub fn rgba_into(&self, out: &mut Vec<u8>) {
        let (width, height) = self.size;
        match self.yuv {
            Some(format) => crate::yuv_to_rgba_into(&self.data, width, height, format, out),
            None => {
                out.clear();
                out.extend_from_slice(&self.data);
            }
        }
        let (width, height) = (width as usize, height as usize);
        if !self.fits() || out.len() != width * height * 4 {
            return;
        }
        let (w, h) = (self.small_size.0 as usize, self.small_size.1 as usize);
        let small = self.small.as_chunks::<4>().0;
        let mix = |a: [f32; 4], b: [f32; 4], near: f32| {
            std::array::from_fn::<f32, 4, _>(|c| a[c] + (b[c] - a[c]) * near)
        };
        let columns: Vec<_> = (0..width).map(|x| between(x, width, w)).collect();
        for (y, row) in out.chunks_exact_mut(width * 4).enumerate() {
            let (above, below, near) = between(y, height, h);
            let line: Vec<[f32; 4]> = (0..w)
                .map(|x| {
                    let [above, below] = [above, below].map(|y| small[y * w + x].map(f32::from));
                    mix(above, below, near)
                })
                .collect();
            for (pixel, &(left, right, near)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns)
            {
                let [r, g, b, person] = mix(line[left], line[right], near);
                let person = person / 255.0 * f32::from(pixel[3]);
                if !self.background {
                    pixel[3] = (person + 0.5) as u8;
                    continue;
                }
                for (value, behind) in pixel.iter_mut().zip([r, g, b]) {
                    *value = (behind + (f32::from(*value) - behind) * person / 255.0 + 0.5) as u8;
                }
                pixel[3] = 255;
            }
        }
    }

    /// [`Self::rgba_into`] a buffer of its own.
    pub fn rgba(&self) -> Cow<'static, [u8]> {
        let mut out = Vec::new();
        self.rgba_into(&mut out);
        Cow::Owned(out)
    }
}

/// The two pixels of a side of `to` that pixel `at` of one of `from` lies between, and how near it
/// is to the second.
fn between(at: usize, from: usize, to: usize) -> (usize, usize, f32) {
    let at = ((at as f32 + 0.5) * to as f32 / from as f32 - 0.5).clamp(0.0, (to - 1) as f32);
    (at as usize, (at as usize + 1).min(to - 1), at.fract())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{YuvMatrix, YuvRange};

    fn people(data: &[u8], small: &[u8], background: bool) -> OnlyPeople {
        OnlyPeople {
            size: (4, 2),
            data: data.into(),
            yuv: None,
            small: small.into(),
            small_size: (2, 1),
            background,
        }
    }

    #[test]
    fn who_is_there_should_be_the_alpha_and_leave_the_colours() {
        let row = [9, 8, 7, 255].repeat(3);
        let whole = [&row[..], &[9, 8, 7, 100]].concat().repeat(2);
        let done = people(&whole, &[0, 0, 0, 0, 0, 0, 0, 255], false).rgba();
        let alphas: Vec<u8> = done.chunks(4).take(4).map(|p| p[3]).collect();
        assert_eq!(alphas, [0, 64, 191, 100]);
        assert!(done.chunks(4).all(|p| p[..3] == [9, 8, 7]));
    }

    #[test]
    fn the_background_should_show_where_there_is_nobody() {
        let whole = [200, 200, 200, 255].repeat(8);
        let done = people(&whole, &[10, 20, 30, 0, 10, 20, 30, 255], true).rgba();
        assert_eq!(done[..4], [10, 20, 30, 255]);
        assert_eq!(done[12..16], [200, 200, 200, 255]);
        assert_eq!(done[4..8], [58, 65, 73, 255]);
    }

    #[test]
    fn a_picture_of_luma_and_chroma_should_be_read_as_one() {
        let yuv = YuvFormat {
            wide: false,
            every_row: true,
            matrix: YuvMatrix::Bt709,
            range: YuvRange::Limited,
        };
        let white = OnlyPeople {
            yuv: Some(yuv),
            ..people(
                &[[235; 8], [128; 8]].concat(),
                &[0, 0, 0, 255, 0, 0, 0, 255],
                false,
            )
        };
        assert!(white.fits());
        assert!(white.rgba().iter().all(|v| *v == 255));
        let short = people(&[0; 8], &[0; 8], false);
        assert!(!short.fits());
    }
}
