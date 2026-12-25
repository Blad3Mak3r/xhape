//! Video that arrives already encoded, a picture at a time, from something that is not a device of this computer.

use ffmpeg_next::codec::context::Context as CodecContext;
use ffmpeg_next::codec::{Flags as CodecFlags, Id};
use ffmpeg_next::software::scaling::Context as Scaler;
use ffmpeg_next::{Packet, decoder, frame};

use crate::{Frame, rgba};

/// The most pixels of a picture: 4K. What sends the packets is not trusted with the memory of this computer.
const MAX_PIXELS: i64 = 4096 * 2304;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// With start codes (Annex B).
    H264,
    Vp8,
}

/// Decodes the packets of one stream, each as soon as it comes.
pub struct Decoder {
    decoder: decoder::Video,
    decoded: frame::Video,
    scaler: Option<Scaler>,
}

// SAFETY: the scaler of FFmpeg is plain memory that belongs to no thread, and it is only reached through `&mut self`.
unsafe impl Send for Decoder {}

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
            scaler: None,
        })
    }

    /// The picture of `data`, numbered `index`. An error is a packet that cannot be decoded: what follows is of no use
    /// until the next key picture.
    pub fn decode(&mut self, data: &[u8], index: u64) -> Result<Option<Frame>, ffmpeg_next::Error> {
        self.decoder.send_packet(&Packet::copy(data))?;
        let mut newest = None;
        while self.decoder.receive_frame(&mut self.decoded).is_ok() {
            newest = rgba(&self.decoded, &mut self.scaler, index, 0);
        }
        Ok(newest)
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
            let frame = decoder.decode(packet, 7).unwrap().unwrap();
            assert_eq!((frame.index, frame.width, frame.height), (7, 16, 16));
            let [r, g, b, a] = frame.rgba[..4] else {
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
                assert!(!matches!(decoder.decode(data, 0), Ok(Some(_))));
            }
        }
    }
}
