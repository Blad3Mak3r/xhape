//! HAP read as textures: HAP (DXT1), HAP Alpha (DXT5), HAP Q (scaled YCoCg in DXT5), HAP Q Alpha
//! (that and a BC4 alpha texture) and HAP R (BC7). A HAP frame is a texture under Snappy, cut into
//! chunks that decode side by side or left as they are. Undoing only that compression leaves the
//! blocks the GPU takes as they are: an eighth (BC1) or a quarter (BC3, BC7) of the size of RGBA,
//! with no block decoding on the CPU. The format follows FFmpeg's `hapdec` and the HAP
//! specification (FFmpeg itself cannot read HAP Q Alpha or HAP R); sizes that are not multiples of 4
//! and the float variants are left to FFmpeg (see [`blocks`]).

use crate::decode::{Texture, VideoError};
use crate::dxv::Blocks;

const FORMAT_DXT1: u8 = 0x0B;
const FORMAT_DXT5: u8 = 0x0E;
const FORMAT_YCOCG: u8 = 0x0F;
const FORMAT_BC7: u8 = 0x0C;
const FORMAT_BC4: u8 = 0x01;
/// The top-level section that holds two textures, HAP Q Alpha's.
const MULTIPLE_IMAGES: u8 = 0x0D;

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

/// What a single texture section holds, and which kind of picture it is on its own.
#[derive(Clone, Copy, PartialEq)]
enum Format {
    Bc1,
    Bc3,
    Bc7,
    Ycocg,
    /// BC4, only as the second half of HAP Q Alpha.
    Alpha,
}

impl Format {
    fn texture(self) -> Option<Texture> {
        match self {
            Self::Bc1 => Some(Texture::Bc1),
            Self::Bc3 => Some(Texture::Bc3),
            Self::Bc7 => Some(Texture::Bc7),
            Self::Ycocg => Some(Texture::Ycocg),
            Self::Alpha => None,
        }
    }

    fn len(self, width: u32, height: u32) -> usize {
        match self {
            Self::Alpha => xhape_core::bc4_len(width, height),
            other => other.texture().map_or(0, |t| t.len(width, height)),
        }
    }
}

/// The format and second-stage compressor of a texture section's type byte, or `None` for one that
/// is not read here.
fn kind(byte: u8) -> Option<(Format, u8)> {
    let format = match byte & 0x0F {
        FORMAT_DXT1 => Format::Bc1,
        FORMAT_DXT5 => Format::Bc3,
        FORMAT_YCOCG => Format::Ycocg,
        FORMAT_BC7 => Format::Bc7,
        FORMAT_BC4 => Format::Alpha,
        _ => return None,
    };
    let compressor = byte >> 4;
    matches!(
        compressor,
        COMPRESSOR_NONE | COMPRESSOR_SNAPPY | COMPRESSOR_COMPLEX
    )
    .then_some((format, compressor))
}

/// The blocks of a HAP packet of a `width` x `height` video, row by row of blocks, and their kind.
/// HAP Q Alpha's are the BC3 blocks followed by the BC4 ones.
///
/// `None` when the packet is not for this path: a float variant, alpha only or a size that is not
/// a multiple of 4. Those go through FFmpeg.
pub fn blocks(packet: &[u8], width: u32, height: u32) -> Option<Result<Blocks, VideoError>> {
    if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        return None;
    }
    let top = section(packet).ok()?;
    if top.kind == MULTIPLE_IMAGES {
        return multiple(top.data, width, height);
    }
    let (format, compressor) = kind(top.kind)?;
    let texture = format.texture()?;
    Some(decode(top.data, compressor, format.len(width, height)).map(|data| (texture, data.into())))
}

/// HAP Q Alpha: a scaled YCoCg section and a BC4 alpha section, in either order.
fn multiple(data: &[u8], width: u32, height: u32) -> Option<Result<Blocks, VideoError>> {
    let first = section(data).ok()?;
    let second = section(first.rest).ok()?;
    if !second.rest.is_empty() {
        return None;
    }
    let ((a, a_compressor), (b, b_compressor)) = (kind(first.kind)?, kind(second.kind)?);
    let ((colour, colour_compressor), (alpha, alpha_compressor)) = match (a, b) {
        (Format::Ycocg, Format::Alpha) => ((&first, a_compressor), (&second, b_compressor)),
        (Format::Alpha, Format::Ycocg) => ((&second, b_compressor), (&first, a_compressor)),
        _ => return None,
    };
    Some((|| {
        let mut blocks = decode(
            colour.data,
            colour_compressor,
            Format::Ycocg.len(width, height),
        )?;
        blocks.extend(decode(
            alpha.data,
            alpha_compressor,
            Format::Alpha.len(width, height),
        )?);
        Ok((Texture::YcocgAlpha, blocks.into()))
    })())
}

fn decode(data: &[u8], compressor: u8, size: usize) -> Result<Vec<u8>, VideoError> {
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
    Ok(out)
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
    let (sizes, _) = sizes.as_chunks::<4>();
    for (&compressor, &size) in compressors.iter().zip(sizes) {
        let length = u32::from_le_bytes(size) as usize;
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
        let packet = framed(0xB0 | 0x02, &snappy_bytes(&texture(2048)));
        assert!(blocks(&packet, 64, 32).is_none(), "BC6U");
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

    #[test]
    fn a_hap_q_alpha_frame_should_give_the_colour_blocks_then_the_alpha_ones() {
        let colour = texture(64 * 32);
        let alpha = texture(64 * 32 / 2);
        // The two sections, the alpha first, as the specification permits.
        let mut body = framed(0xB0 | FORMAT_BC4, &snappy_bytes(&alpha));
        body.extend(framed(0xA0 | FORMAT_YCOCG, &colour));
        let packet = framed(MULTIPLE_IMAGES, &body);
        let (kind, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(kind, Texture::YcocgAlpha);
        assert_eq!(&data[..colour.len()], &colour[..]);
        assert_eq!(&data[colour.len()..], &alpha[..]);
        // Two colour sections, or a third, are not a combination the specification has.
        let mut two = framed(0xA0 | FORMAT_YCOCG, &colour);
        two.extend(framed(0xA0 | FORMAT_YCOCG, &colour));
        assert!(blocks(&framed(MULTIPLE_IMAGES, &two), 64, 32).is_none());
    }

    #[test]
    fn a_hap_r_frame_should_give_bc7_blocks() {
        let tex = texture(64 * 32);
        let packet = framed(0xB0 | FORMAT_BC7, &snappy_bytes(&tex));
        let (kind, data) = blocks(&packet, 64, 32).unwrap().unwrap();
        assert_eq!(kind, Texture::Bc7);
        assert_eq!(&*data, &tex[..]);
    }

    /// HAP Q as FFmpeg writes it, read as textures and by FFmpeg's own decoder: the same picture.
    #[test]
    fn a_hap_q_file_should_be_read_as_textures_and_match_ffmpeg() {
        use crate::{Decoding, VideoFile};
        use ffmpeg_next::{format, frame};
        if !crate::hap_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.mov");
        let mut output = format::output_as(&path, "mov").unwrap();
        let (mut encoder, time_base) =
            crate::hap::video_encoder(&mut output, (64, 32), (25, 1), "hap_q", Some(2)).unwrap();
        output.write_header().unwrap();
        let base = output.stream(0).map_or(time_base, |s| s.time_base());
        for index in 0..3 {
            let mut picture = frame::Video::new(format::Pixel::RGBA, 64, 32);
            let stride = picture.stride(0);
            for (y, row) in picture.data_mut(0).chunks_mut(stride).take(32).enumerate() {
                for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().take(64).enumerate() {
                    let at = (x + y + index * 9) as u8;
                    px.copy_from_slice(&[at.wrapping_mul(4), (y * 8) as u8, 255 - at, 255]);
                }
            }
            picture.set_pts(Some(index as i64));
            encoder.send_frame(&picture).unwrap();
            crate::hap::write_packets(&mut encoder, &mut output, time_base, base).unwrap();
        }
        encoder.send_eof().unwrap();
        crate::hap::write_packets(&mut encoder, &mut output, time_base, base).unwrap();
        output.write_trailer().unwrap();

        let mut reference = VideoFile::open(&path).unwrap();
        let mut direct = VideoFile::open_accelerated(&path).unwrap();
        assert_eq!(direct.decoding(), Decoding::Texture("ycocg"));
        for index in [2, 0, 1] {
            let want = reference.frame(index).unwrap();
            let got = direct.frame(index).unwrap();
            assert!(got.texture.is_some() && got.rgba.is_empty(), "{index}");
            assert_eq!(got.rgba(), &want.rgba[..], "frame {index}");
        }
    }

    /// Writes `packets` as the frames of a HAP file of `size` pixels.
    fn write_file(path: &std::path::Path, size: (u32, u32), packets: &[Vec<u8>]) {
        use ffmpeg_next::{Packet, format};
        let mut output = format::output_as(path, "mov").unwrap();
        let (_, time_base) =
            crate::hap::video_encoder(&mut output, size, (25, 1), "hap_q", None).unwrap();
        output.write_header().unwrap();
        let base = output.stream(0).map_or(time_base, |s| s.time_base());
        for (index, data) in packets.iter().enumerate() {
            let mut packet = Packet::copy(data);
            packet.set_stream(0);
            packet.set_pts(Some(index as i64));
            packet.set_dts(Some(index as i64));
            packet.set_duration(1);
            packet.rescale_ts(time_base, base);
            packet.write_interleaved(&mut output).unwrap();
        }
        output.write_trailer().unwrap();
    }

    /// A BC4 block of 8 bytes whose 16 values are all `value`.
    fn flat_bc4(value: u8) -> [u8; 8] {
        [value, value, 0, 0, 0, 0, 0, 0]
    }

    /// HAP Q Alpha and HAP R, which FFmpeg cannot read, played from a file: the picture is the
    /// blocks' own, and a Q Alpha picture has the alpha of its BC4 half.
    #[test]
    fn hap_q_alpha_and_hap_r_files_should_be_read_as_textures() {
        use crate::{Decoding, VideoFile};
        if !crate::hap_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let blocks = 16 * 8;
        // Q Alpha: every colour block has luma 100 and, as RGB565, red 132, green 130 and blue 0
        // (Co 132 - 128, Cg 130 - 128, scale 1), which is the colour (102, 102, 94).
        let colour: Vec<u8> = (0..blocks)
            .flat_map(|_| {
                let word = (16u16 << 11) | (32 << 5);
                let [lo, hi] = word.to_le_bytes();
                [100, 100, 0, 0, 0, 0, 0, 0, lo, hi, lo, hi, 0, 0, 0, 0]
            })
            .collect();
        let alpha: Vec<u8> = (0..blocks)
            .flat_map(|n| flat_bc4(if n / 16 % 2 == 0 { 255 } else { 40 }))
            .collect();
        let mut body = framed(0xA0 | FORMAT_YCOCG, &colour);
        body.extend(framed(0xB0 | FORMAT_BC4, &snappy_bytes(&alpha)));
        let q_alpha = framed(MULTIPLE_IMAGES, &body);
        let path = dir.path().join("qa.mov");
        write_file(&path, (64, 32), &[q_alpha.clone(), q_alpha]);
        let mut file = VideoFile::open_accelerated(&path).unwrap();
        assert_eq!(file.decoding(), Decoding::Texture("ycocg+alpha"));
        assert!(file.info().alpha);
        let frame = file.frame(1).unwrap();
        assert!(frame.alpha && frame.rgba.is_empty());
        let rgba = frame.rgba();
        let at = |x: usize, y: usize| &rgba[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
        assert_eq!(at(1, 1)[3], 255, "the first row of blocks");
        assert_eq!(at(1, 5)[3], 40, "the second row of blocks");
        assert_eq!(at(1, 1)[..3], [102, 102, 94]);

        // R: every block a mode 6 block with indices 0, so a flat colour.
        let mut bc7 = [0u8; 16];
        let mut bits = 0usize;
        for (value, count) in [
            (0b1000000u32, 7),
            (100, 7),
            (0, 7),
            (50, 7),
            (0, 7),
            (10, 7),
            (0, 7),
        ] {
            for i in 0..count {
                bc7[bits / 8] |= u8::from(value >> i & 1 == 1) << (bits % 8);
                bits += 1;
            }
        }
        for (value, count) in [(127u32, 7), (0, 7), (1, 1), (1, 1)] {
            for i in 0..count {
                bc7[bits / 8] |= u8::from(value >> i & 1 == 1) << (bits % 8);
                bits += 1;
            }
        }
        let texture: Vec<u8> = bc7.iter().copied().cycle().take(64 * 32).collect();
        let packet = framed(0xB0 | FORMAT_BC7, &snappy_bytes(&texture));
        let path = dir.path().join("r.mov");
        write_file(&path, (64, 32), &[packet.clone(), packet]);
        let mut file = VideoFile::open_accelerated(&path).unwrap();
        assert_eq!(file.decoding(), Decoding::Texture("bc7"));
        let frame = file.frame(1).unwrap();
        assert_eq!(&frame.rgba()[..4], &[201, 101, 21, 255]);
    }

    /// Writes three sample files (HAP Q, HAP Q Alpha, HAP R) of 1280 x 720 into the folder in
    /// `XHAPE_SAMPLE_DIR`: `cargo test -p xhape-video write_sample_files -- --ignored`.
    #[test]
    #[ignore = "writes files for trying the codecs by hand"]
    fn write_sample_files() {
        use ffmpeg_next::{format, frame};
        let dir = std::path::PathBuf::from(std::env::var("XHAPE_SAMPLE_DIR").unwrap());
        let (w, h, frames) = (1280u32, 720u32, 75usize);
        let (bw, bh) = ((w / 4) as usize, (h / 4) as usize);
        // HAP Q through FFmpeg: a moving gradient with a bar.
        let scratch = dir.join("q.mov");
        let mut output = format::output_as(&scratch, "mov").unwrap();
        let (mut encoder, time_base) =
            crate::hap::video_encoder(&mut output, (w, h), (25, 1), "hap_q", Some(4)).unwrap();
        output.write_header().unwrap();
        let base = output.stream(0).map_or(time_base, |s| s.time_base());
        let mut q_packets = Vec::new();
        for n in 0..frames {
            let mut picture = frame::Video::new(format::Pixel::RGBA, w, h);
            let stride = picture.stride(0);
            for (y, row) in picture
                .data_mut(0)
                .chunks_mut(stride)
                .take(h as usize)
                .enumerate()
            {
                for (x, px) in row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .take(w as usize)
                    .enumerate()
                {
                    let bar = (x + n * 16) % 320 < 40;
                    *px = if bar {
                        [255, 255, 255, 255]
                    } else {
                        [
                            (x * 255 / w as usize) as u8,
                            (y * 255 / h as usize) as u8,
                            (128 + 127 * (n % 50) / 50) as u8,
                            255,
                        ]
                    };
                }
            }
            picture.set_pts(Some(n as i64));
            encoder.send_frame(&picture).unwrap();
            crate::hap::write_packets(&mut encoder, &mut output, time_base, base).unwrap();
        }
        encoder.send_eof().unwrap();
        crate::hap::write_packets(&mut encoder, &mut output, time_base, base).unwrap();
        output.write_trailer().unwrap();
        let mut input = format::input(&scratch).unwrap();
        for (_, packet) in input.packets() {
            q_packets.push(packet.data().unwrap().to_vec());
        }
        assert_eq!(q_packets.len(), frames);

        // HAP Q Alpha: the same colour blocks and a BC4 alpha with a soft moving disc.
        let mut qa_packets = Vec::new();
        for (n, packet) in q_packets.iter().enumerate() {
            let (kind, blocks) = blocks(packet, w, h).unwrap().unwrap();
            assert_eq!(kind, Texture::Ycocg);
            let (cx, cy) = ((n * 17 % bw) as f32, bh as f32 / 2.0);
            let alpha: Vec<u8> = (0..bw * bh)
                .flat_map(|i| {
                    let (x, y) = ((i % bw) as f32, (i / bw) as f32);
                    let d = ((x - cx).powi(2) + ((y - cy) * 1.5).powi(2)).sqrt();
                    flat_bc4((255.0 - (d * 3.0 - 150.0).clamp(0.0, 255.0)) as u8)
                })
                .collect();
            let mut body = framed(0xB0 | FORMAT_YCOCG, &snappy_bytes(&blocks));
            body.extend(framed(0xB0 | FORMAT_BC4, &snappy_bytes(&alpha)));
            qa_packets.push(framed(MULTIPLE_IMAGES, &body));
        }
        write_file(&dir.join("hap_q_alpha.mov"), (w, h), &qa_packets);

        // HAP R: BC7 mode 6 blocks, a flat colour each (a mosaic of 4 x 4 pixels), opaque.
        let mut r_packets = Vec::new();
        for n in 0..frames {
            let texture: Vec<u8> = (0..bw * bh)
                .flat_map(|i| {
                    let (x, y) = ((i % bw) as u32, (i / bw) as u32);
                    let mut block = [0u8; 16];
                    let mut at = 0usize;
                    let mut put = |value: u32, count: usize| {
                        for bit in 0..count {
                            block[at / 8] |= u8::from(value >> bit & 1 == 1) << (at % 8);
                            at += 1;
                        }
                    };
                    put(0b1000000, 7);
                    let red = (x * 127 / bw as u32 + n as u32) % 128;
                    for value in [red, red, y * 127 / bh as u32, y * 127 / bh as u32] {
                        put(value, 7);
                    }
                    for value in [
                        (64 + n as u32 * 2) % 128,
                        (64 + n as u32 * 2) % 128,
                        127,
                        127,
                    ] {
                        put(value, 7);
                    }
                    put(1, 1);
                    put(1, 1);
                    block
                })
                .collect();
            r_packets.push(framed(0xB0 | FORMAT_BC7, &snappy_bytes(&texture)));
        }
        write_file(&dir.join("hap_r.mov"), (w, h), &r_packets);
        std::fs::rename(&scratch, dir.join("hap_q.mov")).unwrap();
        for (name, texture) in [
            ("hap_q", "ycocg"),
            ("hap_q_alpha", "ycocg+alpha"),
            ("hap_r", "bc7"),
        ] {
            let mut file =
                crate::VideoFile::open_accelerated(&dir.join(format!("{name}.mov"))).unwrap();
            assert_eq!(file.decoding(), crate::Decoding::Texture(texture), "{name}");
            assert_eq!(file.info().frames, frames as u64, "{name}");
            assert!(file.frame(40).unwrap().texture.is_some(), "{name}");
        }
    }
}
