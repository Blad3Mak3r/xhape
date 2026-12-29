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
// How many phases go by before the same copies fall again.
const RAIN_LOOPS = 256.0;
// How far the eye is from a copy, in copies high.
const RAIN_EYE = 4.0;
// The most places a ray looks for the picture inside the plate of a copy.
const RAIN_STEPS = 128u;
// How bright the rim of a copy is with no light, next to its face.
const RAIN_RIM = 0.45;
// Where the light comes from: above, to the left and in front.
const RAIN_LAMP = vec3f(-0.587, -0.342, -0.734);

fn rain_hash(at: vec3f) -> vec4f {
    var q = fract(vec4f(at.xyzx) * vec4f(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}

// The one of the pictures of `tex` a copy shows: `grid` says how many it has across and down, all of a size, `corner`
// which it is, and `last` the smallest level that still tells it from the ones beside it.
struct RainSheet {
    corner: vec2f,
    grid: vec2f,
    last: f32,
};

// The picture at `st`, 0 to 1 of its own sides, read no nearer to its edge than what a pixel of `lod` takes in.
fn rain_tap(tex: texture_2d<f32>, sheet: RainSheet, st: vec2f, lod: f32) -> vec4f {
    let edge = min(0.5 * exp2(ceil(lod)) * sheet.grid / vec2f(textureDimensions(tex)), vec2f(0.5));
    return tap(tex, (sheet.corner + clamp(st, edge, 1.0 - edge)) / sheet.grid, lod);
}

// The picture `sheet` of `tex` inside its own rectangle: its edge is smoothed over a pixel of a copy that is
// `pixels` wide and high on the output.
fn rain_picture(tex: texture_2d<f32>, sheet: RainSheet, st: vec2f, pixels: vec2f, lod: f32) -> vec4f {
    let border = min(st, 1.0 - st) * pixels;
    return rain_tap(tex, sheet, st, lod) * clamp(min(border.x, border.y) + 0.5, 0.0, 1.0);
}

// How a copy stands in space. `stand` takes its own axes (across, down and away from us through
// its thickness) to those of the output; `half_depth` is half its thickness, in copies high, and
// `light` how much of the lamp it takes.
struct RainPose {
    stand: mat3x3f,
    half_depth: f32,
    light: f32,
};

// The angle of a copy about one axis: about `turns` whole turns in a phase, at its own pace, from
// its own start and either way round, on top of rocking to either side by `rock` of a quarter turn.
// It meets itself after a phase, and is 0 with both at 0. `own` is what tells the copy from others.
fn rain_angle(turn: f32, turns: f32, rock: f32, own: vec4f) -> f32 {
    let whole = round(clamp(turns, 0.0, 40.0));
    let round_trip = max(round(whole * (0.7 + 0.6 * own.x)), min(whole, 1.0));
    let way = select(-1.0, 1.0, own.y < 0.5);
    let start = select(0.0, own.z, whole > 0.0);
    let rocking = 0.25 * clamp(rock, 0.0, 1.0) * sin(GRAPH_TAU * (turn * round(4.0 + 4.0 * own.y) + own.w));
    return GRAPH_TAU * (way * turn * round_trip + start + rocking);
}

// A copy turned by `angle` about each axis: first about its own upright one, then tumbling about
// the one across, and last in the plane of the output.
fn rain_stand(angle: vec3f) -> mat3x3f {
    let s = sin(angle);
    let c = cos(angle);
    let about_y = mat3x3f(vec3f(c.y, 0.0, s.y), vec3f(0.0, 1.0, 0.0), vec3f(-s.y, 0.0, c.y));
    let about_x = mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, c.x, s.x), vec3f(0.0, -s.x, c.x));
    let about_z = mat3x3f(vec3f(c.z, s.z, 0.0), vec3f(-s.z, c.z, 0.0), vec3f(0.0, 0.0, 1.0));
    return about_z * about_x * about_y;
}

// What a pixel sees of a plate: its face and, behind it, its rim, both with no light on them, and
// at which points, 0 to 1 of the sides of the picture.
struct PlateView {
    face: vec4f,
    face_normal: vec3f,
    face_at: vec2f,
    rim: vec4f,
    rim_at: vec2f,
};

// The picture `sheet` of `tex`, seen from RAIN_EYE copies away (more for a wide one, whose ends would come
// past the eye as it turns), at `q` from its middle in copies high: the picture cut
// out of a plate. The ray of the pixel is taken to the plate, where it meets the face or enters by
// the rim and walks through the plate until it finds the picture.
fn plate_view(tex: texture_2d<f32>, sheet: RainSheet, q: vec2f, pose: RainPose, pixels: vec2f, lod: f32, steps: u32) -> PlateView {
    var view = PlateView();
    let aspect = pixels.x / pixels.y;
    let away = RAIN_EYE * max(0.5 * aspect, 1.0);
    // A vector times the matrix goes the other way: from the output to the copy.
    let eye = vec3f(0.0, 0.0, -away) * pose.stand;
    var ray = vec3f(q, away) * pose.stand;
    ray = select(ray, vec3f(0.00001), abs(ray) < vec3f(0.00001));
    // Where the ray is inside the plate, which is a pixel wider for its smooth edge.
    let half_size = vec3f(0.5 * aspect, 0.5, pose.half_depth) + vec3f(1.0, 1.0, 0.0) / pixels.y;
    let one = (-half_size - eye) / ray;
    let two = (half_size - eye) / ray;
    let enter = min(one, two);
    let leave = max(one, two);
    let start = max(enter.z, max(enter.x, enter.y));
    let end = min(leave.z, min(leave.x, leave.y));
    if end < start {
        return view;
    }
    let shape = vec2f(aspect, 1.0);
    if enter.z >= start {
        // Seen at a slant the picture is narrower, so a smaller copy of it is read.
        let slant = max(abs(pose.stand[2].z), 0.1);
        view.face_at = (eye + ray * start).xy / shape + 0.5;
        view.face = rain_picture(tex, sheet, view.face_at, pixels * slant, min(lod - 0.5 * log2(slant), sheet.last));
        view.face_normal = -pose.stand[2] * sign(ray.z);
    }
    let path = ray.xy * (end - start);
    let run = length(path);
    if view.face.a > 0.99 || run * pixels.y < 0.25 {
        return view;
    }
    // The walk reads small copies of the picture first: where one is empty, so is all it stands for,
    // and the ray jumps over it. Only next to the picture does it go a pixel at a time, except in
    // the last steps, which share what is left so that no ray stops half way.
    let highest = min(lod + 5.0, sheet.last);
    var level = min(lod + 2.0, highest);
    var gone = 0.0;
    var found = vec4f(0.0);
    var hit = vec2f(0.0);
    for (var i = 0u; i < steps && gone <= run; i++) {
        let here = (eye + ray * mix(start, end, gone / run)).xy;
        if level > lod && rain_tap(tex, sheet, here / shape + 0.5, level).a > 0.0 {
            level = max(level - 1.0, lod);
            continue;
        }
        let rest = select(0.0, 2.0 * (run - gone) / f32(steps - i), i >= steps * 3u / 4u);
        let least = max(0.75 / pixels.y, rest);
        if level > lod {
            gone += max(0.5 * exp2(level) * sheet.grid.y / f32(textureDimensions(tex).y), least);
            level = min(level + 1.0, highest);
            continue;
        }
        let c = rain_picture(tex, sheet, here / shape + 0.5, pixels, lod);
        if c.a > found.a {
            found = c;
            hit = here;
        }
        if found.a > 0.95 {
            break;
        }
        gone += least;
        level = min(lod + 1.0, highest);
    }
    if found.a <= 0.0 {
        return view;
    }
    view.rim = found;
    view.rim_at = hit / shape + 0.5;
    return view;
}

// Where the picture ends around `at`, looking `reach` pixels away in `count` places: outwards, and 0 where it goes on
// all around.
fn outline_slope(tex: texture_2d<f32>, sheet: RainSheet, at: vec2f, pixels: vec2f, reach: f32, count: u32, lod: f32) -> vec2f {
    var slope = vec2f(0.0);
    for (var i = 0u; i < count; i++) {
        let angle = GRAPH_TAU * f32(i) / f32(count);
        let to = vec2f(cos(angle), sin(angle));
        slope -= to * rain_picture(tex, sheet, at + to * reach / pixels, pixels, min(lod, sheet.last)).a;
    }
    return slope * 2.0 / f32(count);
}

// Where the rim of a plate that stands as `stand` looks to, from its slope.
fn rim_normal(stand: mat3x3f, slope: vec2f) -> vec3f {
    return stand * vec3f(slope / max(length(slope), 0.0001), 0.0);
}

// The way from the pixel at `q` of a copy `pixels` wide and high to the eye.
fn plate_look(q: vec2f, pixels: vec2f) -> vec3f {
    return -normalize(vec3f(q, RAIN_EYE * max(0.5 * pixels.x / pixels.y, 1.0)));
}

// One copy of the rain (see `plate_view`) under its lamp.
fn rain_copy(tex: texture_2d<f32>, sheet: RainSheet, q: vec2f, pose: RainPose, pixels: vec2f, lod: f32) -> vec4f {
    let view = plate_view(tex, sheet, q, pose, pixels, lod, RAIN_STEPS);
    let gleam = normalize(RAIN_LAMP + plate_look(q, pixels));
    var face = view.face;
    if face.a > 0.0 {
        let level = 0.3 + 0.7 * max(dot(view.face_normal, RAIN_LAMP), 0.0) / -RAIN_LAMP.z;
        let shine = pow(max(dot(view.face_normal, gleam), 0.0), 60.0);
        face = rain_lit(face, level, shine, pose.light);
    }
    if view.rim.a <= 0.0 {
        return face;
    }
    let normal = rim_normal(pose.stand, outline_slope(tex, sheet, view.rim_at, pixels, 3.0, 4u, lod + 1.5));
    let lit = 0.15 + 0.75 * max(dot(normal, RAIN_LAMP), 0.0);
    let shine = 0.25 * pow(max(dot(normal, gleam), 0.0), 20.0);
    let rim = rain_lit(vec4f(view.rim.rgb * RAIN_RIM, view.rim.a), lit / RAIN_RIM, shine, pose.light);
    return face + rim * (1.0 - face.a);
}

// Premultiplied light `c` under a lamp: `level` times as bright, with a white `shine` on top.
fn rain_lit(c: vec4f, level: f32, shine: f32, light: f32) -> vec4f {
    let share = clamp(light, 0.0, 1.0);
    return vec4f(min(c.rgb * mix(1.0, level, share) + shine * share * c.a, vec3f(c.a)), c.a);
}

// Copies of the pictures of `tex` falling, each one of the `grid` it holds and `size` of the output, in layers from the nearest to the
// farthest. A layer is a grid of columns that fall at their own speed, with a drop in `density` of
// the cells. `phase` 1 is a whole number of rows for every column and of swings for every drop, so
// each goes on from there; the rows repeat after RAIN_LOOPS of them, where the rain meets itself. `turns` is how many times a copy
// turns round each axis in a phase, about, and `rock` how far it rocks about the first two. They, `thickness` and `light` stand
// the copies in space (see `rain_copy`); at 0 they are flat pictures.
fn rain_image(tex: texture_2d<f32>, uv: vec2f, phase: f32, size: f32, density: f32, depth: f32, tilt: f32, sway: f32, turns: vec3f, rock: vec2f, thickness: f32, light: f32, pictures: vec2f) -> vec4f {
    let grid = max(round(pictures), vec2f(1.0));
    // A level where a picture is at least four pixels wide and high.
    let whole = vec2f(textureDimensions(tex));
    let sides = whole / grid;
    let last = clamp(log2(min(sides.x, sides.y)) - 2.0, 0.0, f32(textureNumLevels(tex) - 1u));
    let turn = fract(phase);
    let fallen = phase - RAIN_LOOPS * floor(phase / RAIN_LOOPS);
    let at = vec2f(uv.x * p.b.w, uv.y);
    let far = clamp(depth, 0.0, 1.0);
    var sum = vec4f(0.0);
    // How much of what is behind is covered: a dim far copy still hides the ones after it.
    var hidden = 0.0;
    for (var layer = 0u; layer < RAIN_LAYERS; layer++) {
        let back = far * f32(layer) / f32(RAIN_LAYERS - 1u);
        let near = 1.0 - 0.7 * back;
        let drop = vec2f(p.b.w * grid.y / grid.x, 1.0) * clamp(size, 0.02, 0.6) * near;
        // A cell is never smaller than half a diagonal of a drop, so that one turned any way only
        // reaches the cells beside its own.
        let cell = max(drop * vec2f(1.1, 1.2), vec2f(0.5 * length(drop)));
        // The smaller a drop is, the smaller the copy of the picture it is read from.
        let lod = clamp(log2(sides.y / (drop.y * p.c.y)) - 0.5, 0.0, last);
        let seed = f32(layer) * 37.0;
        let x = at.x / cell.x + rain_hash(vec3f(seed, 1.0, 7.0)).x;
        for (var i = -1; i <= 1; i++) {
            let column = floor(x) + f32(i);
            let own = rain_hash(vec3f(column, seed, 3.0));
            let rows = max(round(5.0 * near * (0.8 + 0.5 * own.x) / cell.y), 1.0);
            let y = at.y / cell.y - fallen * rows + own.y;
            let lap = rows * RAIN_LOOPS;
            for (var j = -1; j <= 1; j++) {
                let row = floor(y) + f32(j);
                let dice = rain_hash(vec3f(column, row - lap * floor(row / lap), seed + 11.0));
                if dice.x >= density {
                    continue;
                }
                let more = rain_hash(vec3f(dice.yz * 91.0, seed + 23.0));
                let swing = GRAPH_TAU * (turn * round(4.0 + 4.0 * more.x) + more.y);
                let middle = 0.5 + 0.6 * (dice.yz - 0.5) + vec2f(0.15 * clamp(sway, 0.0, 1.0) * sin(swing), 0.0);
                let away = (vec2f(x, y) - vec2f(column, row) - middle) * cell;
                let angle = radians((dice.w * 2.0 - 1.0) * tilt + 20.0 * clamp(sway, 0.0, 1.0) * cos(swing));
                let other = rain_hash(vec3f(more.zw * 73.0, seed + 41.0));
                let pose = RainPose(
                    rain_stand(vec3f(
                        rain_angle(turn, turns.x, rock.x, other),
                        rain_angle(turn, turns.y, rock.y, vec4f(more.wz, dice.y * 7.0, more.w)),
                        rain_angle(turn, turns.z, 0.0, other.zwxy) + angle,
                    )),
                    0.25 * clamp(thickness, 0.0, 1.0),
                    light,
                );
                let picked = floor(rain_hash(vec3f(dice.wy * 57.0, seed + 59.0)).x * grid.x * grid.y);
                let sheet = RainSheet(vec2f(picked % grid.x, floor(picked / grid.x)), grid, last);
                let q = away / drop.y;
                let copy = rain_copy(tex, sheet, q, pose, drop * p.c.y, lod) * (1.0 - hidden);
                sum += copy * (1.0 - 0.6 * back);
                hidden += copy.a;
            }
        }
        if hidden > 0.995 {
            break;
        }
    }
    return sum;
}

// How much bigger a hit at full makes the piece of Extrude, with all its punch.
const EXTRUDE_PUNCH = 0.5;
// How far from its edge the face of the piece starts to round off, in pieces high.
const EXTRUDE_BEVEL = 0.012;
// As RAIN_STEPS, for a piece that may be as wide as the output.
const EXTRUDE_STEPS = 320u;
// How far around a point the piece looks for where its outline goes, in pixels of the output, and in how many places.
const EXTRUDE_REACH = 2.5;
const EXTRUDE_AROUND = 12u;
// Where the two lamps of Extrude are: to the right, a little above and in front; the other one is its reflection.
const EXTRUDE_LAMP = vec3f(0.864, -0.21, -0.457);

// A lamp of `hue` degrees, white with no `saturation`.
fn lamp_colour(hue: f32, saturation: f32) -> vec3f {
    let wheel = abs(fract(vec3f(hue / 360.0) + vec3f(0.0, 2.0, 1.0) / 3.0) * 6.0 - 3.0) - 1.0;
    return mix(vec3f(1.0), clamp(wheel, vec3f(0.0), vec3f(1.0)), clamp(saturation, 0.0, 1.0));
}

// Premultiplied light `c` of a surface looking to `normal`, seen from `look`: `front` of its own light, and
// what the lamps to the `left` and `right` throw on it. They leave a little of their colour on a black surface too.
fn extrude_lit(c: vec4f, normal: vec3f, look: vec3f, front: f32, left: vec3f, right: vec3f) -> vec4f {
    let to_left = EXTRUDE_LAMP * vec3f(-1.0, 1.0, 1.0);
    let thrown = left * max(dot(normal, to_left), 0.0) + right * max(dot(normal, EXTRUDE_LAMP), 0.0);
    let shine = left * pow(max(dot(normal, normalize(to_left + look)), 0.0), 40.0)
        + right * pow(max(dot(normal, normalize(EXTRUDE_LAMP + look)), 0.0), 40.0);
    return vec4f(min(c.rgb * front + (c.rgb + 0.08 * c.a) * thrown + 0.6 * c.a * shine, vec3f(c.a)), c.a);
}

// The picture of `tex` as one thick piece in the middle, `size` of the output high, lit from both sides. `phase` 1 is
// `turns` whole turns round each axis and some whole swings of `rock`, a share of a quarter turn, so it meets itself.
// `hit`, 0 to 1, is the blow of the music: `punch` is how much bigger it makes the piece, and `follow` how much of the
// light of the sides, `side`, waits for it.
fn extrude_image(tex: texture_2d<f32>, uv: vec2f, phase: f32, size: f32, turns: vec3f, rock: vec2f, thickness: f32, hit: f32, punch: f32, front: f32, side: f32, follow: f32, hues: vec2f, saturation: f32) -> vec4f {
    let blow = clamp(hit, 0.0, 1.0);
    let high = clamp(size, 0.02, 2.0) * (1.0 + EXTRUDE_PUNCH * clamp(punch, 0.0, 1.0) * blow);
    let pixels = vec2f(p.b.w, 1.0) * high * p.c.y;
    let whole = vec2f(textureDimensions(tex));
    let last = clamp(log2(min(whole.x, whole.y)) - 2.0, 0.0, f32(textureNumLevels(tex) - 1u));
    let lod = clamp(log2(whole.y / pixels.y) - 0.5, 0.0, last);
    let turn = GRAPH_TAU * fract(phase);
    let rocking = 0.25 * GRAPH_TAU * clamp(rock, vec2f(0.0), vec2f(1.0)) * sin(turn * vec2f(4.0, 3.0));
    let half_depth = 0.25 * clamp(thickness, 0.0, 1.0);
    let pose = RainPose(rain_stand(turn * round(turns) + vec3f(rocking, 0.0)), half_depth, 0.0);
    let sheet = RainSheet(vec2f(0.0), vec2f(1.0), last);
    let q = (uv - 0.5) * vec2f(p.b.w, 1.0) / high;
    let view = plate_view(tex, sheet, q, pose, pixels, lod, EXTRUDE_STEPS);
    if view.face.a + view.rim.a <= 0.0 {
        return vec4f(0.0);
    }
    let look = plate_look(q, pixels);
    let level = 1.5 * clamp(side, 0.0, 1.0) * mix(1.0, blow, clamp(follow, 0.0, 1.0));
    let left = level * lamp_colour(hues.x, saturation);
    let right = level * lamp_colour(hues.y, saturation);
    let own = clamp(front, 0.0, 1.0);
    var face = view.face;
    if face.a > 0.0 {
        // The edge of a thick face rounds off, so the lamps draw its outline.
        let reach = max(EXTRUDE_BEVEL * pixels.y, 1.0);
        let slope = 1.5 * smoothstep(0.0, 0.04, half_depth)
            * outline_slope(tex, sheet, view.face_at, pixels, reach, EXTRUDE_AROUND, lod + max(log2(reach) - 1.0, 0.0));
        face = extrude_lit(face, normalize(view.face_normal + pose.stand * vec3f(slope, 0.0)), look, own, left, right);
    }
    if view.rim.a <= 0.0 {
        return face;
    }
    // Where the walk stopped just short of the picture, the rim is as solid as beside it.
    let solid = view.rim * min(2.0, 1.0 / max(view.rim.a, 0.0001));
    // What is seen of a rim looks to the eye, which tells the two sides of a thin line apart.
    let slope = outline_slope(tex, sheet, view.rim_at, pixels, EXTRUDE_REACH, EXTRUDE_AROUND, lod + 0.5) + 0.15 * normalize((look * pose.stand).xy + 0.00001);
    let rim = extrude_lit(vec4f(solid.rgb * RAIN_RIM, solid.a), rim_normal(pose.stand, slope), look, own, 1.6 * left, 1.6 * right);
    return face + rim * (1.0 - face.a);
}
