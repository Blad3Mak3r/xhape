//! BC7 (BPTC) textures: 4x4 pixel blocks of 16 bytes, as in HAP R. Decoded here, on the CPU, for
//! the consumers that need RGBA and for GPUs without BC textures.

use crate::bc3::bc3_len;

/// Bytes of a BC7 texture of `width` x `height` pixels, both multiples of 4.
pub fn bc7_len(width: u32, height: u32) -> usize {
    bc3_len(width, height)
}

/// Decodes a BC7 texture to packed RGBA into `out`, which is cleared and resized. `width` and
/// `height` are multiples of 4; blocks missing from a short `blocks` decode as zeros.
pub fn bc7_to_rgba_into(blocks: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    out.clear();
    out.resize(w * h * 4, 0);
    let across = w / 4;
    for (n, block) in blocks
        .as_chunks::<16>()
        .0
        .iter()
        .take(across * (h / 4))
        .enumerate()
    {
        let at = (n / across * 4 * w + n % across * 4) * 4;
        bcdec_rs::bc7(block, &mut out[at..], w * 4);
    }
}

/// [`bc7_to_rgba_into`] into a new buffer.
pub fn bc7_to_rgba(blocks: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    bc7_to_rgba_into(blocks, width, height, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mode 6 block (one subset, 7 bits a channel and a P-bit an end point) whose indices are all 0
    /// reads as its first end point.
    #[test]
    fn a_flat_mode_6_block_should_give_its_end_point() {
        // Mode 6: bit 6 set (0b1000000), then r0,r1,g0,g1,b0,b1,a0,a1 (7 bits each), p0, p1, indices.
        let mut bits = [0u8; 16];
        let mut at = 0usize;
        let mut put = |value: u32, count: usize| {
            for i in 0..count {
                if value >> i & 1 == 1 {
                    bits[at / 8] |= 1 << (at % 8);
                }
                at += 1;
            }
        };
        put(0b1000000, 7);
        // red 0: 100, red 1: 0, green 0: 50, green 1: 0, blue 0: 10, blue 1: 0, alpha 0: 127, alpha 1: 0.
        for value in [100, 0, 50, 0, 10, 0, 127, 0] {
            put(value, 7);
        }
        put(1, 1);
        put(1, 1);
        // Index 0 of the anchor pixel has 3 bits, the rest 4: all zero.
        let rgba = bc7_to_rgba(&bits, 4, 4);
        assert_eq!(rgba.len(), 64);
        // 7 bits and the P-bit make 8: (100 << 1) | 1, (50 << 1) | 1, (10 << 1) | 1, (127 << 1) | 1.
        assert_eq!(&rgba[..4], &[201, 101, 21, 255]);
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .all(|px| px == &[201, 101, 21, 255])
        );
    }
}
