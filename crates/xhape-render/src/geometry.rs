use super::*;

/// Where a picture of `picture` pixels goes in a window of `window` pixels: as large as it fits
/// with its shape kept, centred. `(x, y, width, height)`.
pub fn fit(picture: (u32, u32), window: (u32, u32)) -> (f32, f32, f32, f32) {
    let (pw, ph) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
    let (ww, wh) = (window.0 as f32, window.1 as f32);
    let scale = (ww / pw).min(wh / ph);
    let (w, h) = (pw * scale, ph * scale);
    ((ww - w) / 2.0, (wh - h) / 2.0, w, h)
}

/// The quad that shows the whole picture fitted to the window, as [`fit`] places it.
pub fn fitted_quad(picture: (u32, u32), window: (u32, u32)) -> Quad {
    let (x, y, w, h) = fit(picture, window);
    let (ww, wh) = (window.0.max(1) as f32, window.1.max(1) as f32);
    let (left, top, right, bottom) = (x / ww, y / wh, (x + w) / ww, (y + h) / wh);
    Quad {
        input: [0.0, 0.0, 1.0, 1.0],
        rotation: 0.0,
        aspect: 1.0,
        corners: [[left, top], [right, top], [right, bottom], [left, bottom]],
        mesh: None,
        shape: None,
        soft: [0.0; 4],
        gamma: 1.0,
        source: None,
    }
}

/// The two triangles of `quad`. Each corner's texture coordinate is weighted by how far it is from
/// where the quad's diagonals cross, relative to the opposite corner; the fragment shader divides
/// the weight out again, which maps the rectangle onto the four corners in perspective instead of
/// folding it along the diagonal the triangles share.
pub fn vertices(quad: &Quad) -> [Vertex; 6] {
    let uv = input_corners(quad);
    let local = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let p = quad.corners.map(clip);
    let weights = diagonal_weights(&p);
    triangles(std::array::from_fn(|i| {
        vertex(quad, p[i], uv[i], local[i], weights[i])
    }))
}

/// What draws `quad`: its two triangles, or those of its shape or of every small cell of its mesh. The fade of its edges runs over
/// the whole of it either way.
pub(super) fn quad_vertices(quad: &Quad) -> Vec<Vertex> {
    let [origin, right, _, below] = input_corners(quad);
    let of = |u: f32, v: f32| {
        [0, 1].map(|i| origin[i] + u * (right[i] - origin[i]) + v * (below[i] - origin[i]))
    };
    if let Some(shape) = &quad.shape {
        return shape
            .iter()
            .map(|(at, p)| vertex(quad, clip([at.x, at.y]), of(p.x, p.y), [p.x, p.y], 1.0))
            .collect();
    }
    let Some(mesh) = &quad.mesh else {
        return vertices(quad).to_vec();
    };
    let (columns, rows, points) = mesh.flattened();
    let at = |column: usize, row: usize| {
        let (u, v) = (column as f32 / columns as f32, row as f32 / rows as f32);
        let point = points[row * (columns + 1) + column];
        vertex(quad, clip([point.x, point.y]), of(u, v), [u, v], 1.0)
    };
    (0..rows)
        .flat_map(|row| (0..columns).map(move |column| (column, row)))
        .flat_map(|(c, r)| triangles([at(c, r), at(c + 1, r), at(c + 1, r + 1), at(c, r + 1)]))
        .collect()
}

/// A place of the window in clip space.
fn clip([x, y]: [f32; 2]) -> [f32; 2] {
    [x * 2.0 - 1.0, 1.0 - y * 2.0]
}

fn triangles([a, b, c, d]: [Vertex; 4]) -> [Vertex; 6] {
    [a, b, c, a, c, d]
}

fn vertex(quad: &Quad, pos: [f32; 2], uv: [f32; 2], local: [f32; 2], weight: f32) -> Vertex {
    Vertex {
        pos,
        uvq: [uv[0] * weight, uv[1] * weight, weight],
        local: local.map(|v| v * weight),
        soft: quad.soft.map(|v| v.clamp(0.0, 1.0)),
        gamma: quad.gamma,
        place: [0.0, 0.0, 1.0, 1.0],
        opacity: 1.0,
        shading: 0.0,
        fx: 0.0,
        crop: [0.0, 0.0, 1.0, 1.0],
    }
}

/// The corners of the part of the picture the quad shows, turned as it is.
fn input_corners(quad: &Quad) -> [[f32; 2]; 4] {
    let [x, y, w, h] = quad.input;
    if quad.rotation == 0.0 {
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    } else {
        // The corners turned about the middle in pixels: a width counts `aspect` times a height.
        let (sin, cos) = quad.rotation.to_radians().sin_cos();
        let aspect = quad.aspect.max(f32::EPSILON);
        let (mx, my) = (x + w / 2.0, y + h / 2.0);
        [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[cx, cy]| {
            let (px, py) = (cx * w * aspect, cy * h);
            [
                mx + (px * cos - py * sin) / aspect,
                my + px * sin + py * cos,
            ]
        })
    }
}

/// For corners `p` in order around the quad: `(d[i] + d[i+2]) / d[i+2]`, with `d` each corner's
/// distance to where the diagonals cross. All ones when the diagonals do not cross inside (a
/// folded or degenerate quad), which draws it without perspective rather than not at all.
pub(super) fn diagonal_weights(p: &[[f32; 2]; 4]) -> [f32; 4] {
    let sub = |a: [f32; 2], b: [f32; 2]| [a[0] - b[0], a[1] - b[1]];
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    let (r, s) = (sub(p[2], p[0]), sub(p[3], p[1]));
    let denominator = cross(r, s);
    if denominator.abs() < 1e-9 {
        return [1.0; 4];
    }
    let q0 = sub(p[1], p[0]);
    let t = cross(q0, s) / denominator;
    let u = cross(q0, r) / denominator;
    if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&u) {
        return [1.0; 4];
    }
    let center = [p[0][0] + t * r[0], p[0][1] + t * r[1]];
    let d = p.map(|corner| {
        let [dx, dy] = sub(corner, center);
        (dx * dx + dy * dy).sqrt()
    });
    std::array::from_fn(|i| {
        let opposite = d[(i + 2) % 4];
        if opposite < 1e-9 {
            1.0
        } else {
            (d[i] + opposite) / opposite
        }
    })
}

pub(super) fn vertex_bytes(vertices: &[Vertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * VERTEX_SIZE as usize);
    for v in vertices {
        for part in [
            &v.pos[..],
            &v.uvq,
            &v.local,
            &v.soft,
            &[v.gamma],
            &v.place,
            &[v.opacity, v.shading, v.fx],
            &v.crop,
        ] {
            for f in part {
                bytes.extend_from_slice(&f.to_ne_bytes());
            }
        }
    }
    bytes
}

pub(super) fn effect_bytes(effects: &[[f32; effects::FX_FLOATS]]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(effects.len() * effects::FX_FLOATS * 4);
    bytes.extend(effects.iter().flatten().flat_map(|f| f.to_ne_bytes()));
    bytes
}

/// The masks' uniform for a window of `window` pixels: at most [`MAX_MASKS`] masks of 3 to
/// [`MAX_MASK_POINTS`] points; others are left out.
pub(super) fn mask_bytes(masks: &[Mask], window: (u32, u32)) -> Vec<u8> {
    let shown: Vec<&Mask> = masks
        .iter()
        .filter(|m| (3..=MAX_MASK_POINTS).contains(&m.points.len()))
        .take(MAX_MASKS)
        .collect();
    let mut bytes = Vec::with_capacity(MASKS_SIZE as usize);
    for f in [window.0 as f32, window.1 as f32, shown.len() as f32, 0.0] {
        bytes.extend_from_slice(&f.to_ne_bytes());
    }
    let mut first = 0u32;
    for index in 0..MAX_MASKS {
        let (count, invert) = shown
            .get(index)
            .map_or((0, false), |m| (m.points.len() as u32, m.invert));
        for u in [first, count, u32::from(invert), 0] {
            bytes.extend_from_slice(&u.to_ne_bytes());
        }
        first += count;
    }
    let points = shown.iter().flat_map(|m| m.points.iter().flatten());
    for f in points
        .copied()
        .chain(std::iter::repeat(0.0))
        .take(2 * MAX_MASKS * MAX_MASK_POINTS)
    {
        bytes.extend_from_slice(&f.to_ne_bytes());
    }
    bytes
}
