// The filters of a graph (see `graph_passes.rs`), added to the shared graph code of the passes
// that have them. Each reads whole pictures that earlier passes drew, as premultiplied light, and
// answers one pixel. The picture a blur reads has a chain of mip levels (`p.c.z` is the last), so
// a wide blur takes a few taps of prefiltered light rather than ghosts of sharp ones. `p.c.y` is
// the height in pixels and `p.c.w` the seconds since the last frame.

const LUMA_WEIGHTS = vec3f(0.2126, 0.7152, 0.0722);
const FILTER_TAPS = 32u;
const GOLDEN_ANGLE = 2.39996323;

fn picture_pixels() -> vec2f {
    return vec2f(p.b.w * p.c.y, p.c.y);
}

fn tap(tex: texture_2d<f32>, uv: vec2f, lod: f32) -> vec4f {
    return textureSampleLevel(tex, linear_sampler, uv, lod);
}

// A Gaussian over a disc of `radius` (a share of the height, in percent): taps spread by the
// golden angle, each reading the mip level that is as wide as the gap between them.
fn blur_image(tex: texture_2d<f32>, uv: vec2f, radius: f32) -> vec4f {
    let reach = clamp(radius, 0.0, 10.0) * 0.01 * p.c.y;
    if reach < 0.25 {
        return tap(tex, uv, 0.0);
    }
    let lod = clamp(log2(max(reach * 0.31, 1.0)), 0.0, p.c.z);
    let size = picture_pixels();
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var i = 0u; i < FILTER_TAPS; i++) {
        let t = (f32(i) + 0.5) / f32(FILTER_TAPS);
        let angle = f32(i) * GOLDEN_ANGLE;
        let at = vec2f(cos(angle), sin(angle)) * (reach * sqrt(t)) / size;
        let weight = exp(-2.0 * t);
        sum += tap(tex, uv + at, lod) * weight;
        total += weight;
    }
    return sum / total;
}

// What is brighter than `threshold` (on the scale of the colour steps, as the composition's bloom).
fn bright_image(tex: texture_2d<f32>, uv: vec2f, threshold: f32) -> vec4f {
    let c = tap(tex, uv, 0.0);
    let seen = pow(max(dot(LUMA_WEIGHTS, c.rgb), 0.0), 1.0 / 2.2);
    let level = clamp(threshold, 0.0, 1.0);
    return c * clamp((seen - level) / max(1.0 - level, 0.05), 0.0, 1.0);
}

fn bloom_image(tex: texture_2d<f32>, glow: texture_2d<f32>, uv: vec2f, radius: f32, intensity: f32) -> vec4f {
    return min(tap(tex, uv, 0.0) + blur_image(glow, uv, radius) * clamp(intensity, 0.0, 4.0), vec4f(1.0));
}

// A Sobel filter over the brightness and the transparency, drawn as white light.
fn edges_image(tex: texture_2d<f32>, uv: vec2f, strength: f32) -> vec4f {
    let pixel = 1.0 / picture_pixels();
    var luma: array<f32, 9>;
    var alpha: array<f32, 9>;
    for (var n = 0u; n < 9u; n++) {
        let c = tap(tex, uv + vec2f(f32(n % 3u) - 1.0, f32(n / 3u) - 1.0) * pixel, 0.0);
        luma[n] = dot(LUMA_WEIGHTS, c.rgb);
        alpha[n] = c.a;
    }
    let luma_x = (luma[2] + 2.0 * luma[5] + luma[8]) - (luma[0] + 2.0 * luma[3] + luma[6]);
    let luma_y = (luma[6] + 2.0 * luma[7] + luma[8]) - (luma[0] + 2.0 * luma[1] + luma[2]);
    let alpha_x = (alpha[2] + 2.0 * alpha[5] + alpha[8]) - (alpha[0] + 2.0 * alpha[3] + alpha[6]);
    let alpha_y = (alpha[6] + 2.0 * alpha[7] + alpha[8]) - (alpha[0] + 2.0 * alpha[1] + alpha[2]);
    let edge = max(length(vec2f(luma_x, luma_y)), length(vec2f(alpha_x, alpha_y)));
    let level = clamp(edge * 0.25 * clamp(strength, 0.0, 4.0), 0.0, 1.0);
    return vec4f(vec3f(level), level);
}

// An unsharp mask: the picture plus its difference from a blur of one pixel, `amount` times.
fn sharpen_image(tex: texture_2d<f32>, uv: vec2f, amount: f32) -> vec4f {
    let pixel = 1.0 / picture_pixels();
    let c = tap(tex, uv, 0.0);
    let around = tap(tex, uv + vec2f(pixel.x, 0.0), 0.0) + tap(tex, uv - vec2f(pixel.x, 0.0), 0.0)
        + tap(tex, uv + vec2f(0.0, pixel.y), 0.0) + tap(tex, uv - vec2f(0.0, pixel.y), 0.0);
    let soft = 0.5 * c + 0.125 * around;
    let rgb = c.rgb + (c.rgb - soft.rgb) * clamp(amount, 0.0, 4.0);
    return vec4f(clamp(rgb, vec3f(0.0), vec3f(c.a)), c.a);
}

// What is kept of the old frame after `dt`: `share` every 60th of a second.
fn kept_share(share: f32, dt: f32) -> f32 {
    let kept = clamp(share, 0.0, 1.0);
    return select(0.0, pow(kept, dt * 60.0), kept > 0.0);
}

// Where the old frame is read for the pixel at `uv`: drawn `scale` times as large, turned and
// moved about the centre of the frame (as the composition's feedback, `post.wgsl`).
fn history_at(uv: vec2f, scale: f32, angle: f32, shift: vec2f) -> vec2f {
    let q = vec2f((uv.x - 0.5) * p.b.w / scale, (uv.y - 0.5) / scale);
    let s = sin(-angle);
    let c = cos(-angle);
    let r = vec2f(c * q.x - s * q.y, s * q.x + c * q.y);
    return vec2f(r.x / p.b.w + 0.5 - shift.x, r.y + 0.5 - shift.y);
}

fn old_frame(past: texture_2d<f32>, at: vec2f) -> vec4f {
    if !inside(at) {
        return vec4f(0.0);
    }
    return tap(past, at, 0.0);
}

// The new frame over the old one, which is zoomed by `zoom` every 60th of a second, turned by
// `rotation` degrees a second and moved by `shift` frames a second, and fades by `amount`.
fn feedback_image(tex: texture_2d<f32>, past: texture_2d<f32>, uv: vec2f, amount: f32, zoom: f32, rotation: f32, shift: vec2f) -> vec4f {
    let dt = p.c.w;
    let scale = pow(clamp(zoom, 0.5, 2.0), dt * 60.0);
    let old = old_frame(past, history_at(uv, scale, radians(rotation) * dt, shift * dt));
    let c = tap(tex, uv, 0.0);
    return c + old * kept_share(amount, dt) * (1.0 - c.a);
}

// The brighter of the new frame and the old one faded by `decay`.
fn trails_image(tex: texture_2d<f32>, past: texture_2d<f32>, uv: vec2f, decay: f32) -> vec4f {
    return max(tap(tex, uv, 0.0), old_frame(past, uv) * kept_share(decay, p.c.w));
}

const RAIN_LAYERS = 4u;

fn rain_hash(at: vec3f) -> vec4f {
    var q = fract(vec4f(at.xyzx) * vec4f(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}

// Copies of the picture falling, each `size` of the output, in layers from the nearest to the
// farthest. A layer is a grid of columns that fall at their own speed, with a drop in `density` of
// the cells. `phase` 1 is a whole number of rows for every column and of swings for every drop, and
// the rows repeat after it, so the rain meets itself there.
fn rain_image(tex: texture_2d<f32>, uv: vec2f, phase: f32, size: f32, density: f32, depth: f32, tilt: f32, sway: f32) -> vec4f {
    let turn = fract(phase);
    let at = vec2f(uv.x * p.b.w, uv.y);
    let far = clamp(depth, 0.0, 1.0);
    var sum = vec4f(0.0);
    for (var layer = 0u; layer < RAIN_LAYERS; layer++) {
        let back = far * f32(layer) / f32(RAIN_LAYERS - 1u);
        let near = 1.0 - 0.7 * back;
        let drop = vec2f(p.b.w, 1.0) * clamp(size, 0.02, 0.6) * near;
        // A cell is never smaller than half a diagonal of a drop, so that one turned any way only
        // reaches the cells beside its own.
        let cell = max(drop * vec2f(1.1, 1.2), vec2f(0.5 * length(drop)));
        // The smaller a drop is, the smaller the copy of the picture it is read from.
        let lod = clamp(-log2(drop.y) - 0.5, 0.0, p.c.z);
        let seed = f32(layer) * 37.0;
        let x = at.x / cell.x + rain_hash(vec3f(seed, 1.0, 7.0)).x;
        for (var i = -1; i <= 1; i++) {
            let column = floor(x) + f32(i);
            let own = rain_hash(vec3f(column, seed, 3.0));
            let rows = max(round(5.0 * near * (0.8 + 0.5 * own.x) / cell.y), 1.0);
            let y = at.y / cell.y - turn * rows + own.y;
            for (var j = -1; j <= 1; j++) {
                let row = floor(y) + f32(j);
                let dice = rain_hash(vec3f(column, row - rows * floor(row / rows), seed + 11.0));
                if dice.x >= density {
                    continue;
                }
                let more = rain_hash(vec3f(dice.yz * 91.0, seed + 23.0));
                let swing = GRAPH_TAU * (turn * round(4.0 + 4.0 * more.x) + more.y);
                let middle = 0.5 + 0.6 * (dice.yz - 0.5) + vec2f(0.15 * clamp(sway, 0.0, 1.0) * sin(swing), 0.0);
                let away = (vec2f(x, y) - vec2f(column, row) - middle) * cell;
                let angle = radians((dice.w * 2.0 - 1.0) * tilt + 20.0 * clamp(sway, 0.0, 1.0) * cos(swing));
                let s = sin(angle);
                let c = cos(angle);
                let st = vec2f(c * away.x + s * away.y, c * away.y - s * away.x) / drop + 0.5;
                // How far inside the picture this is, in pixels: its edge is smoothed over one.
                let border = min(st, 1.0 - st) * drop * p.c.y;
                let cover = clamp(min(border.x, border.y) + 0.5, 0.0, 1.0);
                if cover > 0.0 {
                    sum += tap(tex, st, lod) * (cover * (1.0 - 0.6 * back) * (1.0 - sum.a));
                }
            }
        }
        if sum.a > 0.995 {
            break;
        }
    }
    return sum;
}
