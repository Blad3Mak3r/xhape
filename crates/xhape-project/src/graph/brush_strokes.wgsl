// The incoming picture painted over the outgoing one in two coats of rows. The numbers are
// a: strokes per coat, b: angle, c: progress, d: dryness, e: paint (relief and smear).

// Not the usual sine hash, which bands on some GPUs at the large coordinates of the bristles.
fn hash(p: vec2f) -> f32 {
    var q = fract(vec3f(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let k = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i), hash(i + vec2f(1.0, 0.0)), k.x),
        mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), k.x),
        k.y);
}

// Stretched far more along the stroke than across it: each bristle leaves its own streak.
fn bristles(across: f32, along: f32) -> f32 {
    return 0.62 * noise(vec2f(across, along * 2.2))
        + 0.38 * noise(vec2f(across * 2.7 + 17.0, along * 5.0));
}

fn shade(uv: vec2f, size: vec2f, time: f32, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32) -> vec4f {
    let aspect = size.x / size.y;
    let dir = vec2f(cos(radians(b)), sin(radians(b)));
    let p = (uv - 0.5) * vec2f(aspect, 1.0);
    let l = dot(p, dir);
    let y = dot(p, vec2f(-dir.y, dir.x));
    let half_l = 0.5 * (abs(dir.x) * aspect + abs(dir.y));
    let half_w = 0.5 * (abs(dir.y) * aspect + abs(dir.x));
    let n = clamp(round(a), 2.0, 16.0);
    let spacing = 2.0 * half_w / n;
    let width = 0.75 * spacing;
    // Finer bristles on narrow brushes, though not in proportion, or wide ones look like planks.
    let fine = 7.0 + 45.0 * width;
    let px = 1.0 / size.y;
    // How far the ends fray: capped, or a few huge brushes end in needles longer than the picture.
    let fray = min(width, 0.17);

    var cover = 0.0;
    // The shadow a stroke's lower edge casts on what is under it.
    var shadow = 0.0;
    // The stroke on top: its place in the bristle noise, the noise there, and its state.
    var top_at = vec2f(0.0);
    var top_bristle = 0.5;
    var top_side = 0.0;
    var top_wet = 0.0;
    var top_heading = 0.0;

    // Nothing is left to paint at 1, where a layer's mixer stays for good.
    if (c < 1.0) {
        for (var coat = 0; coat < 2; coat++) {
            let second = f32(coat);
            // The second coat sits between the rows of the first, to close what it left.
            let row = floor((y + half_w) / spacing - 0.5 * second);
            for (var step = -1; step <= 1; step++) {
                let i = row + f32(step);
                if (i < -second || i > n - 1.0) {
                    continue;
                }
                let seed = vec2f(i * 13.7 + second * 71.3 + 3.1, i * 5.3 + second * 29.9 + 1.7);
                let order = (i + second) / max(n - 1.0 + second, 1.0);
                let start = mix(0.0, 0.35, second) + order * mix(0.34, 0.32, second) + 0.025 * hash(seed);
                let q = clamp((c - start) / max(0.24, (1.0 - second) * 0.34 / (n - 1.0)), 0.0, 1.0);
                if (q <= 0.0) {
                    continue;
                }
                // Rows go back and forth, and the second coat the other way round.
                let heading = 1.0 - 2.0 * abs((i + second) % 2.0);
                let u = l * heading;
                // The first coat starts and stops inside the picture; the second crosses it whole.
                let reach = half_l + second * 2.4 * fray;
                let from_u = -reach + (1.0 - second) * 0.3 * half_l * hash(seed + 1.0);
                let to_u = reach - (1.0 - second) * 0.3 * half_l * hash(seed + 2.0);
                let head = mix(from_u, to_u, 1.0 - (1.0 - q) * (1.0 - q));
                if (u < from_u || u > head) {
                    continue;
                }
                let t = (u - from_u) / (to_u - from_u);
                // A slight tilt and a gentle curve: no hand draws a ruled line.
                let line = -half_w + (i + 0.5 + 0.5 * second) * spacing
                    + spacing * (0.2 * (hash(seed + 3.0) - 0.5) * (2.0 * t - 1.0)
                        + 0.22 * (hash(seed + 4.0) - 0.5) * sin(3.14159 * t));
                let across = y - line;
                let wide = width * (0.86 + 0.28 * noise(vec2f(u * 7.0, seed.y)));
                let fall = 0.16 * width;
                if (across < -wide - px || across > wide + fall) {
                    continue;
                }
                let side = across / wide;
                let at = vec2f(across / width * fine + seed.x, u + seed.y);
                // Each bristle starts and stops at its own place, the outer ones short: a round brush.
                let lag = 0.6 * noise(vec2f(at.x * 0.7, seed.y)) + 0.4 * noise(vec2f(at.x * 2.3, seed.x));
                let round_off = 0.7 * side * side * side * side;
                let ahead = head - u - fray * (round_off + 1.7 * lag * lag);
                let behind = u - from_u - fray * (round_off + 1.3 * (1.0 - lag) * (1.0 - lag));
                let ends = smoothstep(-px, px, min(ahead, behind));
                if (ends <= 0.0) {
                    continue;
                }
                let bristle = bristles(at.x, at.y);
                // The paint runs out on the way, sooner at the sides.
                let dry = d * (0.14 + 0.72 * t * t + 0.3 * side * side * side * side);
                let soft = clamp(fine * px / width, 0.02, 0.2);
                let paint = ends
                    * smoothstep(-px, px, wide - abs(across))
                    * smoothstep(dry - soft, dry + soft, bristle);
                cover = paint + cover * (1.0 - paint);
                let fallen = ends * clamp(1.0 - (across - wide) / fall, 0.0, 1.0)
                    * smoothstep(wide - 2.0 * px, wide, across);
                shadow = max(shadow * (1.0 - paint), fallen);
                if (paint > 0.5) {
                    top_at = at;
                    top_bristle = bristle;
                    top_side = side;
                    // Wettest just behind a moving brush.
                    top_wet = exp(-max(ahead, 0.0) / 0.22) * (1.0 - smoothstep(0.75, 1.0, q));
                    top_heading = heading;
                }
            }
        }
    }

    // What the brush missed fills in along the strokes, and the relief settles flat.
    let rest = clamp((c - 0.85) / 0.15, 0.0, 1.0);
    let flat_out = 1.0 - rest * rest * (3.0 - 2.0 * rest);
    if (rest > 0.0) {
        let grain = noise(vec2f(y * 28.0, l * 2.5));
        cover = max(cover, clamp((rest * 1.25 - grain) * 4.0, 0.0, 1.0));
    }

    var light = 0.0;
    var drag = 0.0;
    if (top_heading != 0.0) {
        // The slope between two bristles, lit from above like thick paint.
        let slope = bristles(top_at.x + 0.45, top_at.y) - top_bristle;
        let rim = smoothstep(0.6, 1.0, abs(top_side));
        light = e * flat_out * (slope * (0.9 + 1.3 * top_wet) - sign(top_side) * rim * 0.4);
        drag = e * flat_out * top_wet * (0.035 + 0.02 * top_bristle) * top_heading;
    }

    // The wet head drags the new picture along with it.
    let picture = source(clamp(uv - dir * drag / vec2f(aspect, 1.0), vec2f(0.0), vec2f(1.0)));
    let colour = picture * cover;
    // Barely any light of its own: black pictures must stay black on stage, not turn grey.
    let lit = colour.rgb * (1.0 + light) + max(light, 0.0) * 0.06 * colour.a;
    // Where the picture is clear there is no paint to cast a shadow.
    let dark = 0.7 * e * flat_out * shadow * picture.a;
    return vec4f(max(lit, vec3f(0.0)) * (1.0 - dark), colour.a + dark * (1.0 - colour.a));
}
