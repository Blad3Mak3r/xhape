// The outgoing picture is a pane that cracks from a point and falls to pieces. The two pictures run
// the same code, h is 1 for the one arriving. The numbers are a: pieces across the height, b and d:
// where it is hit, c: progress, e: force (how far the pieces fly), f: shine.

const CRACKED = 0.22;

fn hash2(p: vec2f) -> vec2f {
    var q = fract(vec3f(p.xyx) * vec3f(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

// The pieces are cells round points scattered on a grid, drawn denser near the hit.
fn to_grid(p: vec2f) -> vec2f {
    let r = length(p);
    return p * pow(max(r, 1e-4), -0.3);
}

fn from_grid(p: vec2f) -> vec2f {
    let r = length(p);
    return p * pow(max(r, 1e-4), 0.3 / 0.7);
}

fn seed_of(cell: vec2f) -> vec2f {
    return cell + 0.04 + 0.92 * hash2(cell);
}

// The cell `q` is in (xy) and how far it is from the edge with the next one (z), in cells.
fn piece(q: vec2f) -> vec3f {
    let home = floor(q);
    var best = 9.0;
    var cell = home;
    var to_best = vec2f(0.0);
    for (var i = 0; i < 9; i++) {
        let other = home + vec2f(f32(i % 3) - 1.0, f32(i / 3) - 1.0);
        let to = seed_of(other) - q;
        let far = dot(to, to);
        if (far < best) {
            best = far;
            cell = other;
            to_best = to;
        }
    }
    var edge = 9.0;
    for (var i = 0; i < 9; i++) {
        let other = home + vec2f(f32(i % 3) - 1.0, f32(i / 3) - 1.0);
        let to = seed_of(other) - q;
        let apart = to - to_best;
        if (dot(apart, apart) > 1e-5) {
            edge = min(edge, dot(0.5 * (to + to_best), normalize(apart)));
        }
    }
    return vec3f(cell, edge);
}

fn shade(uv: vec2f, size: vec2f, time: f32, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32) -> vec4f {
    let arriving = h > 0.5;
    if (c >= 1.0) {
        return source(uv);
    }
    if (c <= 0.0) {
        return select(source(uv), vec4f(0.0), arriving);
    }
    let shape = vec2f(size.x / size.y, 1.0);
    let hit = vec2f(b, d);
    let p = (uv - hit) * shape;
    let n = clamp(a, 2.0, 24.0);
    let px = n / size.y;

    if (c < CRACKED) {
        if (arriving) {
            return vec4f(0.0);
        }
        // The cracks run out from the hit, fast and then slower.
        let run = 1.0 - pow(1.0 - c / CRACKED, 2.0);
        let reach = run * 1.2 * length(shape);
        let own = piece(to_grid(p) * n);
        let turn = hash2(own.xy + 5.0);
        let broken = 1.0 - smoothstep(0.75 * reach, reach, length(p) + 0.2 * (turn.x - 0.5));
        // Each piece sits a little askew once it is loose.
        let askew = broken * 0.012 * (turn - 0.5);
        let picture = source(clamp(uv + askew, vec2f(0.0), vec2f(1.0)));
        // A finer crack crosses each piece without parting it.
        let slant = 6.2831853 * turn.x;
        let cross_at = abs(dot(to_grid(p) * n - seed_of(own.xy), vec2f(cos(slant), sin(slant))));
        let line = broken * max(
            1.0 - smoothstep(0.5 * px, 0.004 + 1.5 * px, own.z),
            (0.3 + 0.3 * turn.y) * (1.0 - smoothstep(0.3 * px, 1.4 * px, cross_at)));
        let glint = f * (line * (0.1 + 0.6 * turn.y * turn.y) + 0.03 * broken * (turn.x - 0.4));
        return vec4f(max(picture.rgb * (1.0 - 0.45 * line) + picture.a * glint, vec3f(0.0)), picture.a);
    }

    let t = (c - CRACKED) / (1.0 - CRACKED);
    // They fly out and fall: the same for all, so that undoing it leads back to the grid.
    let spread = 1.0 + e * 0.9 * (1.0 - pow(1.0 - t, 2.0));
    let drop = vec2f(0.0, e * 0.55 * t * t);
    let loose = to_grid((p - drop) / spread) * n;
    let home = floor(loose);
    let grow = pow(spread, 0.7);

    var cover = 0.0;
    var top = -1.0;
    var at = vec2f(0.0);
    var glint = 0.0;
    for (var i = 0; i < 9; i++) {
        let cell = home + vec2f(f32(i % 3) - 1.0, f32(i / 3) - 1.0);
        let one = hash2(cell + 11.0);
        let two = hash2(cell + 31.0);
        let seed = seed_of(cell);
        // Those by the hit leave first.
        let far = min(1.7 * length(from_grid(seed / n)) / length(shape), 1.0);
        let start = 0.5 * far * (0.7 + 0.3 * one.x);
        let gone = clamp((t - start) / (0.44 + 0.06 * two.x), 0.0, 1.0);
        let scale = 1.0 - gone * gone * (0.4 + 0.6 * gone);
        if (scale < 0.02 || one.y < top) {
            continue;
        }
        // It tumbles: turned in the plane, and narrowed along an axis as it shows its side.
        let spin = (two.x - 0.5) * 5.0 * gone;
        let axis = 6.2831853 * two.y;
        let side = vec2f(cos(axis), sin(axis));
        let tilt = cos(gone * (2.0 + 4.0 * one.x));
        var v = (loose - seed) * grow / scale;
        v = vec2f(cos(spin) * v.x + sin(spin) * v.y, cos(spin) * v.y - sin(spin) * v.x);
        let across = dot(v, side);
        v += side * (across / max(abs(tilt), 0.08) - across);
        // Too far to be in the piece, whatever its shape.
        if (dot(v, v) > 2.6) {
            continue;
        }
        let own = piece(seed + v);
        if (any(own.xy != cell)) {
            continue;
        }
        let soft = px * grow / scale;
        // Whole while it has not moved, so that nothing shows through the cracks yet.
        let inside = mix(1.0, smoothstep(0.0, 1.5 * soft, own.z), min(gone * 40.0, 1.0));
        cover = inside;
        top = one.y;
        at = seed + v;
        let bevel = 1.0 - smoothstep(0.6 * px, 0.004 + 2.0 * soft, own.z);
        // Seen from the side it catches the light.
        let flash = pow(1.0 - abs(tilt), 3.0) * 0.6 + 0.03 * (one.x - 0.4);
        glint = f * (bevel * (0.25 + 0.75 * one.y) + flash);
    }
    if (arriving) {
        return source(uv) * (1.0 - cover);
    }
    let from_uv = hit + from_grid(at / n) / shape;
    let picture = source(clamp(from_uv, vec2f(0.0), vec2f(1.0)));
    return vec4f(max(picture.rgb + picture.a * glint, vec3f(0.0)), picture.a) * cover;
}
