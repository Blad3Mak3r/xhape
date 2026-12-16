//! HAP read as textures: the common variants, HAP (DXT1) and HAP Alpha (DXT5). A HAP frame is a
//! DXT1 (BC1) or DXT5 (BC3) texture under Snappy, cut into chunks that decode side by side or left
//! as they are. Undoing only that compression leaves the blocks the GPU takes as they are: an
//! eighth (BC1) or a quarter (BC3) of the size of RGBA, with no block decoding on the CPU. The format
//! follows FFmpeg's `hapdec` and the HAP specification; HAP Q (YCoCg), HAP Q Alpha, HAP R and sizes
//! that are not multiples of 4 are left to FFmpeg (see [`blocks`]).

use std::sync::Arc;

use crate::decode::{Texture, VideoError};
use crate::dxv::Blocks;

const FORMAT_DXT1: u8 = 0x0B;
const FORMAT_DXT5: u8 = 0x0E;

const COMPRESSOR_NONE: u8 = 0x0A;
const COMPRESSOR_SNAPPY: u8 = 0x0B;
const COMPRESSOR_COMPLEX: u8 = 0x0C;

/// The sections of a decode instructions container.
const SECTION_INSTRUCTIONS: u8 = 0x01;
const SECTION_COMPRESSORS: u8 = 0x02;
const SECTION_SIZES: u8 = 0x03;
const SECTION_OFFSETS: u8 = 0x04;

fn invalid(what: &'static str) -> VideoError {
    VideoError::Hap(what)
}

/// A section: its type byte and what is in it, and what follows it.
struct Section<'a> {
    kind: u8,
    data: &'a [u8],
    rest: &'a [u8],
}

/// The section at the start of `bytes`: a 3 byte length and a type, or a zero length and a 4 byte
/// length when it does not fit in 3.
fn section(bytes: &[u8]) -> Result<Section<'_>, VideoError> {
    let short = || invalid("the section is cut short");
    let head = bytes.get(..4).ok_or_else(short)?;
    let small = u32::from_le_bytes([head[0], head[1], head[2], 0]) as usize;
    let (length, start): (usize, usize) = if small == 0 {
        let long = bytes.get(4..8).ok_or_else(short)?;
        (
            u32::from_le_bytes([long[0], long[1], long[2], long[3]]) as usize,
            8,
        )
    } else {
        (small, 4)
    };
    let end = start.checked_add(length).ok_or_else(short)?;
    Ok(Section {
        kind: head[3],
        data: bytes.get(start..end).ok_or_else(short)?,
        rest: &bytes[end..],
    })
}

/// The blocks of a HAP packet of a `width` x `height` video, row by row of blocks, and their kind.
///
/// `None` when the packet is not for this path: not DXT1 or DXT5 (HAP Q and the rest) or a size
/// that is not a multiple of 4. Those go through FFmpeg.
pub fn blocks(packet: &[u8], width: u32, height: u32) -> Option<Result<Blocks, VideoError>> {
    if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        return None;
    }
    let top = section(packet).ok()?;
    let texture = match top.kind & 0x0F {
        FORMAT_DXT1 => Texture::Bc1,
        FORMAT_DXT5 => Texture::Bc3,
        _ => return None,
    };
    let compressor = top.kind >> 4;
    if !matches!(
        compressor,
        COMPRESSOR_NONE | COMPRESSOR_SNAPPY | COMPRESSOR_COMPLEX
    ) {
        return None;
    }
    let size = texture.len(width, height);
    Some(decode(top.data, compressor, size).map(|data| (texture, data)))
}

fn decode(data: &[u8], compressor: u8, size: usize) -> Result<Arc<[u8]>, VideoError> {
    let mut out = vec![0; size];
    match compressor {
        COMPRESSOR_NONE => {
            let blocks = data
                .get(..size)
                .ok_or_else(|| invalid("the texture is smaller than the picture"))?;
            out.copy_from_slice(blocks);
        }
        COMPRESSOR_SNAPPY => snappy(data, &mut out)?,
        _ => chunks(data, &mut out)?,
    }
    Ok(out.into())
}

/// Undoes Snappy into all of `out`, which must be the exact size of what `data` holds.
fn snappy(data: &[u8], out: &mut [u8]) -> Result<(), VideoError> {
    let wrote = snap::raw::Decoder::new()
        .decompress(data, out)
        .map_err(|_| invalid("the Snappy data is not valid"))?;
    if wrote == out.len() {
        Ok(())
    } else {
        Err(invalid("the texture is not the size of the picture"))
    }
}

/// A frame cut in chunks: the instructions say how each is compressed and how long it is, and the
/// chunks follow them, one after the other.
fn chunks(data: &[u8], out: &mut [u8]) -> Result<(), VideoError> {
    let head = section(data)?;
    if head.kind != SECTION_INSTRUCTIONS {
        return Err(invalid("the decode instructions are missing"));
    }
    let (mut compressors, mut sizes) = (None, None);
    let mut rest = head.data;
    while !rest.is_empty() {
        let part = section(rest)?;
        match part.kind {
            SECTION_COMPRESSORS => compressors = Some(part.data),
            SECTION_SIZES => sizes = Some(part.data),
            // The chunks follow each other, so where they start is not needed.
            SECTION_OFFSETS => {}
            _ => return Err(invalid("a decode instruction is unknown")),
        }
        rest = part.rest;
    }
    let (compressors, sizes) = compressors
        .zip(sizes)
        .ok_or_else(|| invalid("the decode instructions are incomplete"))?;
    if sizes.len() != compressors.len() * 4 {
        return Err(invalid("the chunks and their sizes do not match"));
    }
    // Each chunk is decoded to its own part of `out`, in order.
    let (mut input, mut output) = (head.rest, &mut *out);
    for (&compressor, size) in compressors.iter().zip(sizes.chunks_exact(4)) {
        let length = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let (chunk, tail) = input
            .split_at_checked(length)
            .ok_or_else(|| invalid("a chunk is cut short"))?;
        input = tail;
        match compressor {
            COMPRESSOR_NONE => {
                let (part, tail) = output
                    .split_at_mut_checked(chunk.len())
                    .ok_or_else(|| invalid("the chunks are larger than the picture"))?;
                part.copy_from_slice(chunk);
                output = tail;
            }
            COMPRESSOR_SNAPPY => {
                let length = snap::raw::decompress_len(chunk)
                    .map_err(|_| invalid("the Snappy data is not valid"))?;
                let (part, tail) = output
                    .split_at_mut_checked(length)
                    .ok_or_else(|| invalid("the chunks are larger than the picture"))?;
                snappy(chunk, part)?;
                output = tail;
            }
            _ => return Err(invalid("a chunk has an unknown compression")),
        }
    }
    if output.is_empty() {
        Ok(())
    } else {
        Err(invalid("the chunks are smaller than the picture"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of `size` bytes that Snappy can shrink.
    fn texture(size: usize) -> Vec<u8> {
        (0..size).map(|i| ((i / 7) % 251) as u8).collect()
    }

    fn header(kind: u8, length: usize) -> Vec<u8> {
        let length = u32::try_from(length).unwrap();
        let mut out = length.to_le_bytes()[..3].to_vec();
        out.push(kind);
        out
    }

    fn snappy_bytes(data: &[u8]) -> Vec<u8> {
        snap::raw::Encoder::new().compress_vec(data).unwrap()
    }

    fn framed(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = header(kind, data.len());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn a_snappy_frame_should_give_its_texture() {
        let tex = texture(64 * 32 / 2);
        let packet = framed(0xB0 | FORMAT_DXT1, &snappy_bytes(&tex));
        let (kind, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(kind, Texture::Bc1);
        assert_eq!(&*data, &tex[..]);
    }

    #[test]
    fn a_frame_left_as_it_is_should_give_its_texture_in_dxt5() {
        let tex = texture(64 * 32);
        let packet = framed(0xA0 | FORMAT_DXT5, &tex);
        let (kind, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(kind, Texture::Bc3);
        assert_eq!(&*data, &tex[..]);
    }

    #[test]
    fn a_frame_in_chunks_should_join_them_in_order() {
        let tex = texture(64 * 32 / 2);
        let (first, second) = tex.split_at(500);
        let (a, b) = (snappy_bytes(first), second.to_vec());
        let mut instructions = framed(SECTION_COMPRESSORS, &[COMPRESSOR_SNAPPY, COMPRESSOR_NONE]);
        let mut sizes = u32::try_from(a.len()).unwrap().to_le_bytes().to_vec();
        sizes.extend(u32::try_from(b.len()).unwrap().to_le_bytes());
        instructions.extend(framed(SECTION_SIZES, &sizes));
        let mut body = framed(SECTION_INSTRUCTIONS, &instructions);
        body.extend(&a);
        body.extend(&b);
        let packet = framed(0xC0 | FORMAT_DXT1, &body);
        let (_, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(&*data, &tex[..]);
    }

    #[test]
    fn a_length_that_needs_four_bytes_should_be_read() {
        let tex = texture(64 * 32 / 2);
        let mut packet = vec![0, 0, 0, 0xA0 | FORMAT_DXT1];
        packet.extend(u32::try_from(tex.len()).unwrap().to_le_bytes());
        packet.extend(&tex);
        let (_, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(&*data, &tex[..]);
    }

    #[test]
    fn other_variants_and_sizes_should_be_left_to_ffmpeg() {
        let packet = framed(0xB0 | 0x0F, &snappy_bytes(&texture(2048)));
        assert!(blocks(&packet, 64, 32).is_none(), "HAP Q");
        let packet = framed(0xB0 | FORMAT_DXT1, &snappy_bytes(&texture(1024)));
        assert!(blocks(&packet, 62, 32).is_none(), "not a multiple of 4");
    }

    #[test]
    fn a_wrong_size_or_a_cut_frame_should_be_an_error() {
        let packet = framed(0xB0 | FORMAT_DXT1, &snappy_bytes(&texture(512)));
        assert!(blocks(&packet, 64, 32).unwrap().is_err(), "too small");
        let tex = texture(64 * 32 / 2);
        let packet = framed(0xB0 | FORMAT_DXT1, &snappy_bytes(&tex));
        // A cut packet is an error or is left to FFmpeg, never a wrong picture.
        assert!(
            blocks(&packet[..packet.len() - 4], 64, 32).is_none_or(|found| found.is_err()),
            "cut"
        );
    }
}
