//! Scaled YCoCg (HAP Q, HAP Q Alpha): a BC3 texture whose red and green hold the chroma, blue a
//! scale and alpha the luma, then an optional BC4 texture with the picture's alpha. Decoded here,
//! on the CPU, as FFmpeg's `dxt5ys_block` does, for the consumers that need RGBA and for GPUs
//! without BC textures.

use crate::bc3::{alphas, bc3_len, bc3_to_rgba_into};

/// Bytes of a BC4 texture of `width` x `height` pixels, both multiples of 4.
pub fn bc4_len(width: u32, height: u32) -> usize {
    (width / 4) as usize * (height / 4) as usize * 8
}

/// Bytes of a scaled YCoCg texture, with the BC4 alpha texture after it when `alpha`.
pub fn ycocg_len(width: u32, height: u32, alpha: bool) -> usize {
    bc3_len(width, height) + if alpha { bc4_len(width, height) } else { 0 }
}

/// Decodes `blocks` (see [`ycocg_len`]: the BC3 blocks, then the BC4 alpha blocks when `alpha`) to
/// packed RGBA into `out`, which is cleared and resized.
pub fn ycocg_to_rgba_into(blocks: &[u8], width: u32, height: u32, alpha: bool, out: &mut Vec<u8>) {
    let colour = bc3_len(width, height).min(blocks.len());
    bc3_to_rgba_into(&blocks[..colour], width, height, out);
    for px in out.as_chunks_mut::<4>().0 {
        let (luma, scale) = (i32::from(px[3]), (i32::from(px[2]) >> 3) + 1);
        let co = (i32::from(px[0]) - 128) / scale;
        let cg = (i32::from(px[1]) - 128) / scale;
        let clip = |v: i32| v.clamp(0, 255) as u8;
        px[0] = clip(luma + co - cg);
        px[1] = clip(luma + cg);
        px[2] = clip(luma - co - cg);
        px[3] = 255;
    }
    if alpha {
        let across = (width / 4) as usize;
        let w = width as usize;
        for (n, block) in blocks[colour..]
            .as_chunks::<8>()
            .0
            .iter()
            .take(across * (height / 4) as usize)
            .enumerate()
        {
            let values = alphas(block);
            let at = n / across * 4 * w + n % across * 4;
            for (i, value) in values.into_iter().enumerate() {
                out[(at + i / 4 * w + i % 4) * 4 + 3] = value;
            }
        }
    }
}
