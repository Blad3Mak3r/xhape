//! Video that arrives already encoded, a picture at a time, from something that is not a device of this computer.

use std::sync::Arc;

use ffmpeg_next::codec::context::Context as CodecContext;
use ffmpeg_next::codec::{Flags as CodecFlags, Id};
use ffmpeg_next::color::{Range, Space};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::{Packet, decoder, frame};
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

    /// The last picture decoded, numbered `index`; `None` before the first one, or when it is not 4:2:0 of 8 bits.
    pub fn picture(&self, index: u64) -> Option<Planes> {
        let picture = &self.decoded;
        let full = match picture.format() {
            Pixel::YUV420P => picture.color_range() == Range::JPEG,
            Pixel::YUVJ420P => true,
            _ => return None,
        };
        let format = YuvFormat {
            wide: false,
            every_row: false,
            // Browsers say nothing of BT.601, whatever the size.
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
        };
        let (width, height) = (picture.width(), picture.height());
        let (luma, chroma) = (width as usize, width.div_ceil(2) as usize);
        let mut data = Vec::with_capacity(xhape_core::yuv_len(width, height, format));
        for row in picture
            .data(0)
            .chunks(picture.stride(0))
            .take(height as usize)
        {
            data.extend_from_slice(row.get(..luma)?);
        }
        let [blue, red] = [1, 2].map(|plane| picture.data(plane).chunks(picture.stride(plane)));
        for (blue, red) in blue.zip(red).take(height.div_ceil(2) as usize) {
            let pairs = blue.get(..chroma)?.iter().zip(red.get(..chroma)?);
            data.extend(pairs.flat_map(|(&blue, &red)| [blue, red]));
        }
        Some(Planes {
            index,
            width,
            height,
            data: data.into(),
            format,
        })
    }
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
