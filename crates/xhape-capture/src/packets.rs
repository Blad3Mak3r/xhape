//! Video that arrives already encoded, a picture at a time, from something that is not a device of this computer.

use std::sync::Arc;

use ffmpeg_next::codec::context::Context as CodecContext;
use ffmpeg_next::codec::{Flags as CodecFlags, Id};
use ffmpeg_next::color::{Range, Space};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::{Packet, decoder, ffi, frame};
use xhape_core::{YuvFormat, YuvMatrix, YuvRange};

/// The most pixels of a picture: 4K. What sends the packets is not trusted with the memory of this computer.
const MAX_PIXELS: i64 = 4096 * 2304;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// With start codes (Annex B).
    H264,
    Vp8,
}

/// A decoded picture as the GPU takes it, which spares turning it into RGBA: the luma plane and then the interleaved
/// chroma one, rows without padding (see [`xhape_core::yuv_len`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planes {
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
    pub format: YuvFormat,
}

/// Decodes the packets of one stream, each as soon as it comes.
pub struct Decoder {
    decoder: decoder::Video,
    decoded: frame::Video,
    /// Where FFmpeg puts the next one: it empties it even when there is none.
    coming: frame::Video,
}

impl Decoder {
    /// `None` when FFmpeg was built without the codec.
    pub fn new(codec: Codec) -> Option<Self> {
        ffmpeg_next::init().ok()?;
        let codec = decoder::find(match codec {
            Codec::H264 => Id::H264,
            Codec::Vp8 => Id::VP8,
        })?;
        let mut context = CodecContext::new_with_codec(codec);
        context.set_flags(CodecFlags::LOW_DELAY);
        // SAFETY: the context is valid and not open yet; this is a plain number that opening reads.
        unsafe { (*context.as_mut_ptr()).max_pixels = MAX_PIXELS };
        Some(Self {
            decoder: context.decoder().video().ok()?,
            decoded: frame::Video::empty(),
            coming: frame::Video::empty(),
        })
    }

    /// Decodes `data`, whose picture [`Self::picture`] gives. An error is a packet that cannot be decoded: what follows
    /// is of no use until the next key picture.
    pub fn decode(&mut self, data: &[u8]) -> Result<(), ffmpeg_next::Error> {
        self.decoder.send_packet(&Packet::copy(data))?;
        while self.decoder.receive_frame(&mut self.coming).is_ok() {
            std::mem::swap(&mut self.decoded, &mut self.coming);
        }
        Ok(())
    }

    /// The last picture decoded, numbered `index`; `None` before the first one, or when it is of more than 8 bits.
    pub fn picture(&self, index: u64) -> Option<Planes> {
        let (data, format) = planes(&self.decoded)?;
        Some(Planes {
            index,
            width: self.decoded.width(),
            height: self.decoded.height(),
            data,
            format,
        })
    }
}

/// How the colours of `picture` are read as 8-bit planes, `None` when they are not luma and chroma.
pub(crate) fn yuv_format(picture: &frame::Video) -> Option<YuvFormat> {
    // SAFETY: the descriptors are static; an unknown format has none.
    let pixels = unsafe { ffi::av_pix_fmt_desc_get(picture.format().into()).as_ref() }?;
    if pixels.nb_components != 3 || pixels.flags & ffi::AV_PIX_FMT_FLAG_RGB as u64 != 0 {
        return None;
    }
    let full = picture.color_range() == Range::JPEG || spans_all(picture.format());
    Some(YuvFormat {
        wide: false,
        every_row: pixels.log2_chroma_h == 0,
        // Neither browsers nor most cameras say when it is BT.601, whatever the size.
        matrix: match picture.color_space() {
            Space::BT709 => YuvMatrix::Bt709,
            Space::BT2020NCL | Space::BT2020CL => YuvMatrix::Bt2020,
            _ => YuvMatrix::Bt601,
        },
        range: if full {
            YuvRange::Full
        } else {
            YuvRange::Limited
        },
    })
}

/// Whether `format` is one of those whose name alone says that they use all their values.
pub(crate) fn spans_all(format: Pixel) -> bool {
    matches!(
        format,
        Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ440P | Pixel::YUVJ444P
    )
}

/// The samples of `picture` as the GPU takes them, and how they are read; `None` when they have to be converted.
pub(crate) fn planes(picture: &frame::Video) -> Option<(Arc<[u8]>, YuvFormat)> {
    let format = yuv_format(picture)?;
    let (width, height) = (picture.width(), picture.height());
    if matches!(picture.format(), Pixel::UYVY422 | Pixel::YUYV422) {
        let luma_first = picture.format() == Pixel::YUYV422;
        let (data, stride) = (picture.data(0), picture.stride(0));
        let data = xhape_core::unpacked(data, stride, (width, height), luma_first)?;
        return Some((data, format));
    }
    let apart = match picture.format() {
        Pixel::NV12 | Pixel::NV16 => false,
        Pixel::YUV420P | Pixel::YUVJ420P | Pixel::YUV422P | Pixel::YUVJ422P => true,
        _ => return None,
    };
    let mut data = xhape_core::zeroed(xhape_core::yuv_len(width, height, format));
    let (luma, chroma) = Arc::get_mut(&mut data)?.split_at_mut(width as usize * height as usize);
    let rows = |plane: usize| picture.data(plane).chunks(picture.stride(plane));
    for (to, from) in luma.chunks_exact_mut(width as usize).zip(rows(0)) {
        to.copy_from_slice(from.get(..to.len())?);
    }
    let chroma = chroma.chunks_exact_mut(width.next_multiple_of(2) as usize);
    if apart {
        for ((to, blue), red) in chroma.zip(rows(1)).zip(rows(2)) {
            let pairs = to.as_chunks_mut::<2>().0.iter_mut();
            for ((pair, &blue), &red) in pairs.zip(blue).zip(red) {
                *pair = [blue, red];
            }
        }
    } else {
        for (to, from) in chroma.zip(rows(1)) {
            to.copy_from_slice(from.get(..to.len())?);
        }
    }
    Some((data, format))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_picture_should_come_out_at_once() {
        for (codec, packet) in [
            (Codec::H264, &include_bytes!("../tests/red.h264")[..]),
            (Codec::Vp8, include_bytes!("../tests/red.vp8")),
        ] {
            let mut decoder = Decoder::new(codec).unwrap();
            assert_eq!(decoder.picture(7), None);
            decoder.decode(packet).unwrap();
            let picture = decoder.picture(7).unwrap();
            assert_eq!((picture.index, picture.width, picture.height), (7, 16, 16));
            let rgba = xhape_core::yuv_to_rgba(&picture.data, 16, 16, picture.format);
            let [r, g, b, a] = rgba[..4] else {
                panic!("a pixel")
            };
            assert!(r > 230 && g < 30 && b < 30 && a == 255, "{codec:?}");
        }
    }

    #[test]
    fn what_is_not_video_should_give_no_picture() {
        for codec in [Codec::H264, Codec::Vp8] {
            let mut decoder = Decoder::new(codec).unwrap();
            for data in [&b""[..], b"\0\0\0\x01\x65nonsense", &[0xff; 64]] {
                let _ = decoder.decode(data);
                assert_eq!(decoder.picture(0), None);
            }
        }
    }
}
