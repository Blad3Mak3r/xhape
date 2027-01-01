//! What a screen shows, drawn on the CPU for a monitor in the editor: the composition cut by the
//! screen's slices onto their corners and darkened by its soft edges and masks, as the GPU draws
//! the output window.

use crate::composite::tap;
use crate::geometry::quad_vertices;
use crate::{Mask, Quad};

fn ramp(t: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return 1.0;
    }
    let s = (t / width).clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

/// Even-odd rule: whether `p` is inside the outline.
fn inside(points: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut odd = false;
    let mut j = points.len().saturating_sub(1);
    for (i, a) in points.iter().enumerate() {
        let b = points[j];
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// The `src` picture (`sw` x `sh` pixels of RGBA) drawn through `quads`, the first at the bottom,
/// then hidden by `masks`, over black into `width` x `height` pixels of RGBA.
pub fn map_screen(
    src: &[u8],
    size: (usize, usize),
    quads: &[Quad],
    masks: &[Mask],
    out_size: (usize, usize),
) -> Vec<u8> {
    map_screen_from(&[(None, src, size)], quads, masks, out_size)
}

/// A picture to cut: the source it is for, its RGBA pixels and its width and height.
pub type SourcePicture<'a> = (Option<usize>, &'a [u8], (usize, usize));

/// [`map_screen`] with a picture for each source a quad can cut (see [`Quad::source`]): each
/// quad takes the picture listed under its own source; one with none shows nothing.
pub fn map_screen_from(
    pictures: &[SourcePicture<'_>],
    quads: &[Quad],
    masks: &[Mask],
    (width, height): (usize, usize),
) -> Vec<u8> {
    let mut out = vec![0u8; width * height * 4];
    for pixel in out.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    if width == 0 || height == 0 {
        return out;
    }
    // The last quad that drew each pixel: the triangles of one share edges, which must not fade twice.
    let mut drawn = vec![0usize; width * height];
    for (index, quad) in quads.iter().enumerate() {
        let Some(&(_, src, (sw, sh))) = pictures.iter().find(|(source, ..)| *source == quad.source)
        else {
            continue;
        };
        if src.len() < sw * sh * 4 || sw == 0 || sh == 0 {
            continue;
        }
        let sample = |u: f32, v: f32| {
            let (x, y) = (tap(u, sw), tap(v, sh));
            let at = |px: usize, py: usize, c: usize| f32::from(src[(py * sw + px) * 4 + c]);
            let mut rgb = [0.0; 4];
            for (c, v) in rgb.iter_mut().enumerate() {
                let top = at(x.a, y.a, c) * (1.0 - x.t) + at(x.b, y.a, c) * x.t;
                let bottom = at(x.a, y.b, c) * (1.0 - x.t) + at(x.b, y.b, c) * x.t;
                *v = top * (1.0 - y.t) + bottom * y.t;
            }
            rgb
        };
        let v = quad_vertices(quad);
        let soft = v[0].soft;
        for &tri in v.as_chunks::<3>().0 {
            // Window coordinates in pixels.
            let p = tri.map(|t| {
                [
                    (t.pos[0] + 1.0) / 2.0 * width as f32,
                    (1.0 - t.pos[1]) / 2.0 * height as f32,
                ]
            });
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
            if area.abs() < 1e-6 {
                continue;
            }
            let min = |i: usize, hi: usize| {
                p.iter()
                    .map(|q| q[i])
                    .fold(f32::MAX, f32::min)
                    .floor()
                    .clamp(0.0, hi as f32) as usize
            };
            let max = |i: usize, hi: usize| {
                p.iter()
                    .map(|q| q[i])
                    .fold(f32::MIN, f32::max)
                    .ceil()
                    .clamp(0.0, hi as f32) as usize
            };
            for y in min(1, height)..max(1, height) {
                for x in min(0, width)..max(0, width) {
                    let c = [x as f32 + 0.5, y as f32 + 0.5];
                    let w1 = ((c[0] - p[0][0]) * (p[2][1] - p[0][1])
                        - (p[2][0] - p[0][0]) * (c[1] - p[0][1]))
                        / area;
                    let w2 = ((p[1][0] - p[0][0]) * (c[1] - p[0][1])
                        - (c[0] - p[0][0]) * (p[1][1] - p[0][1]))
                        / area;
                    let w0 = 1.0 - w1 - w2;
                    // A hair outside counts, so that rounding leaves no gap between two triangles.
                    if w0.min(w1).min(w2) < -1e-5 || drawn[y * width + x] == index + 1 {
                        continue;
                    }
                    drawn[y * width + x] = index + 1;
                    let mix = |f: fn(&crate::Vertex) -> [f32; 3]| {
                        let a = f(&tri[0]);
                        let b = f(&tri[1]);
                        let d = f(&tri[2]);
                        [0, 1, 2].map(|i| a[i] * w0 + b[i] * w1 + d[i] * w2)
                    };
                    let uvq = mix(|t| t.uvq);
                    let local = mix(|t| [t.local[0], t.local[1], 0.0]);
                    let q = uvq[2];
                    if q.abs() < 1e-9 {
                        continue;
                    }
                    let (l, u) = ([local[0] / q, local[1] / q], [uvq[0] / q, uvq[1] / q]);
                    let edge = ramp(l[0], soft[0])
                        * ramp(1.0 - l[0], soft[1])
                        * ramp(l[1], soft[2])
                        * ramp(1.0 - l[1], soft[3]);
                    if edge <= 0.0 {
                        continue;
                    }
                    // Past the picture's edges there is nothing to show.
                    if !u.iter().all(|v| (0.0..=1.0).contains(v)) {
                        continue;
                    }
                    let rgb = sample(u[0], u[1]);
                    // A layer or group is transparent where it draws nothing.
                    let cover = if quad.source.is_some() {
                        rgb[3] / 255.0
                    } else {
                        1.0
                    };
                    let shown = edge.powf(1.0 / quad.gamma.max(0.01)) * cover;
                    let at = (y * width + x) * 4;
                    for (k, value) in rgb.iter().take(3).enumerate() {
                        let below = f32::from(out[at + k]);
                        out[at + k] = (below * (1.0 - shown) + value * shown).round() as u8;
                    }
                }
            }
        }
    }
    for mask in masks.iter().filter(|m| m.points.len() >= 3) {
        for y in 0..height {
            for x in 0..width {
                let p = [
                    (x as f32 + 0.5) / width as f32,
                    (y as f32 + 0.5) / height as f32,
                ];
                if inside(&mask.points, p) != mask.invert {
                    out[(y * width + x) * 4..][..3].fill(0);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fitted_quad;

    fn picture(w: usize, h: usize) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                [
                    (i * 7 % 256) as u8,
                    (i * 13 % 256) as u8,
                    (i * 3 % 256) as u8,
                    255,
                ]
            })
            .collect()
    }

    #[test]
    fn a_full_slice_should_reproduce_the_picture() {
        let src = picture(16, 9);
        let quad = fitted_quad((16, 9), (16, 9));
        let out = map_screen(&src, (16, 9), &[quad], &[], (16, 9));
        let worst = src
            .iter()
            .zip(&out)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 1, "{worst}");
    }

    #[test]
    fn a_quad_should_cut_the_picture_of_its_own_source() {
        let (red, blue) = ([255, 0, 0, 255].repeat(4), [0, 0, 255, 128].repeat(4));
        let half = |x: f32, source| Quad {
            input: [0.0, 0.0, 1.0, 1.0],
            rotation: 0.0,
            aspect: 1.0,
            corners: [[x, 0.0], [x + 0.5, 0.0], [x + 0.5, 1.0], [x, 1.0]],
            mesh: None,
            shape: None,
            soft: [0.0; 4],
            gamma: 1.0,
            source,
        };
        let pictures = [(None, &red[..], (2, 2)), (Some(3), &blue[..], (2, 2))];
        let quads = [half(0.0, None), half(0.5, Some(3)), half(0.5, Some(9))];
        let out = map_screen_from(&pictures, &quads, &[], (8, 4));
        assert_eq!(&out[..4], [255, 0, 0, 255]);
        // The routed picture is half transparent over black; a quad whose source has no picture
        // shows nothing, so it leaves what was drawn.
        assert_eq!(&out[28..32], [0, 0, 128, 255]);
        let out = map_screen_from(&pictures, &[half(0.5, Some(9))], &[], (8, 4));
        assert_eq!(&out[28..32], [0, 0, 0, 255]);
    }

    #[test]
    fn a_flat_mesh_should_draw_what_the_corners_do_and_a_bent_one_should_not() {
        let src = picture(32, 18);
        let mut quad = fitted_quad((16, 9), (16, 9));
        quad.soft = [0.5, 0.0, 0.0, 0.0];
        let plain = map_screen(&src, (32, 18), &[quad.clone()], &[], (32, 18));
        let mut mesh =
            xhape_project::mapping::Mesh::flat(3, 2, xhape_project::mapping::FULL_CORNERS);
        quad.mesh = Some(mesh.clone());
        let flat = map_screen(&src, (32, 18), &[quad.clone()], &[], (32, 18));
        let worst = plain.iter().zip(&flat).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(worst <= Some(1), "{worst:?}");
        // The middle of the top edge pulled down leaves black above it.
        mesh.points[1].y = 0.5;
        mesh.points[2].y = 0.5;
        quad.mesh = Some(mesh);
        let bent = map_screen(&src, (32, 18), &[quad], &[], (32, 18));
        assert_eq!(&bent[(2 * 32 + 16) * 4..][..3], [0, 0, 0]);
        assert_ne!(&bent[(16 * 32 + 16) * 4..][..3], [0, 0, 0]);
    }

    #[test]
    fn a_shape_should_cut_the_picture_and_take_it_where_its_points_go() {
        use xhape_project::mapping::{MappingOp, MaskShape, Point, Size, apply};
        let src = picture(64, 64);
        let size = Size {
            width: 64.0,
            height: 64.0,
        };
        let mut slices = Vec::new();
        apply(&mut slices, MappingOp::Add, || "s".into()).unwrap();
        let diamond = MappingOp::SetShape {
            id: "s".into(),
            shape: MaskShape::Diamond,
            size,
        };
        apply(&mut slices, diamond, String::new).unwrap();
        let drawn = |slice: &xhape_project::mapping::Slice| {
            let mut quad = fitted_quad((64, 64), (64, 64));
            quad.shape = slice.shape.as_ref().map(|shape| shape.triangles().into());
            map_screen(&src, (64, 64), &[quad], &[], (64, 64))
        };
        let out = drawn(&slices[0]);
        let pixel = |out: &[u8], x: usize, y: usize| [0, 1, 2].map(|c| out[(y * 64 + x) * 4 + c]);
        assert_eq!(pixel(&out, 4, 4), [0, 0, 0]);
        for (x, y) in [(32, 32), (32, 6), (20, 40), (56, 32)] {
            let (is, want) = (pixel(&out, x, y), pixel(&src, x, y));
            assert!(
                is.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2),
                "{x} {y}: {is:?} {want:?}"
            );
        }
        // No holes between its triangles.
        let inside = (0..64 * 64)
            .filter(|i| {
                let (x, y) = ((i % 64) as f32 - 31.5, (i / 64) as f32 - 31.5);
                x.abs() + y.abs() < 31.0
            })
            .all(|i| out[i * 4..][..3] != [0, 0, 0] || src[i * 4..][..3] == [0, 0, 0]);
        assert!(inside);
        // The top point pulled down leaves black above it.
        let mut points = slices[0].output_points();
        points[0] = Point { x: 0.5, y: 0.25 };
        slices[0].set_output_points(&points).unwrap();
        let pulled = drawn(&slices[0]);
        assert_eq!(pixel(&pulled, 32, 6), [0, 0, 0]);
        assert_ne!(pixel(&pulled, 32, 20), [0, 0, 0]);
    }

    #[test]
    fn a_picture_fitted_to_a_taller_screen_should_leave_black_bars() {
        let src = vec![200u8; 16 * 9 * 4];
        let quad = fitted_quad((16, 9), (16, 16));
        let out = map_screen(&src, (16, 9), &[quad], &[], (16, 16));
        assert_eq!(out[0], 0);
        assert_eq!(out[(8 * 16 + 8) * 4], 200);
    }

    #[test]
    fn a_mask_should_black_out_its_shape() {
        let src = vec![200u8; 8 * 8 * 4];
        let quad = fitted_quad((8, 8), (8, 8));
        let mask = Mask {
            points: vec![[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
            invert: false,
        };
        let out = map_screen(&src, (8, 8), &[quad], &[mask], (8, 8));
        assert_eq!(out[(4 * 8 + 1) * 4], 0);
        assert_eq!(out[(4 * 8 + 6) * 4], 200);
    }

    #[test]
    fn a_slice_past_the_picture_should_leave_what_is_below() {
        let src = vec![200u8; 8 * 8 * 4];
        let mut quad = fitted_quad((8, 8), (8, 8));
        quad.input = [0.5, 0.0, 1.0, 1.0];
        let out = map_screen(&src, (8, 8), &[quad], &[], (8, 8));
        assert_eq!((out[(4 * 8 + 3) * 4], out[(4 * 8 + 4) * 4]), (200, 0));
    }
}
