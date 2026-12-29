// A signal that breaks up and comes back as the incoming picture. The two pictures run the same
// code, h is 1 for the one arriving. The numbers are a: blocks down the height, b: shift, c:
// progress, d: colour split, e: speed of the jumps, in jumps a second.

fn hash(p: vec2f) -> f32 {
    var q = fract(vec3f(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn shade(uv: vec2f, size: vec2f, time: f32, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32) -> vec4f {
    let arriving = h > 0.5;
    if (c >= 1.0) {
        return source(uv);
    }
    if (c <= 0.0) {
        return select(source(uv), vec4f(0.0), arriving);
    }
    // Worst half way.
    let force = pow(4.0 * c * (1.0 - c), 0.7);
    // Small whole numbers keep the noise sharp after hours of show.
    let jump = floor(time * e) % 977.0;
    let n = clamp(round(a), 4.0, 64.0);
    // Bands of uneven height: some of the rows go together in threes.
    let fine = floor(uv.y * n);
    let coarse = floor(fine / 3.0);
    let band = select(fine, 500.0 + coarse, hash(vec2f(coarse, jump + 3.0)) < 0.55);
    // Blocks as wide as they are long, or up to four times as much.
    let wide = 1.0 + floor(4.0 * hash(vec2f(band, 7.0)));
    let column = floor(uv.x * n * size.x / size.y / (2.0 * wide));
    let block = vec2f(column + 61.0 * wide, band);

    // A few of the bands slide, more of them as it gets worse.
    let slides = step(hash(vec2f(band, jump)), 0.65 * force);
    let slide = slides * (hash(vec2f(band, jump + 41.0)) - 0.5) * 0.5 * b * force;
    // A few blocks repeat a piece of the picture from elsewhere.
    let lost = step(hash(block + vec2f(jump, 13.0)), 0.16 * force);
    let stray = lost * b * 0.35 * (vec2f(hash(block + jump), hash(block + jump + 5.0)) - 0.5);
    var at = uv + vec2f(slide, 0.0) + stray;
    // And a few lose their detail.
    let coarse_block = step(hash(block + vec2f(jump, 29.0)), 0.13 * force);
    let grid = vec2f(size.x / size.y, 1.0) * n * 2.0;
    at = mix(at, (floor(at * grid) + 0.5) / grid, coarse_block);
    at = fract(at);

    // Each block changes picture at its own moment, flickering just before and after.
    let moment = 0.12 + 0.76 * hash(block + 101.0);
    let flicker = 0.24 * (hash(block + vec2f(jump, 53.0)) - 0.5);
    let arrived = c + flicker * force > moment;
    if (arrived != arriving) {
        return vec4f(0.0);
    }

    let split = d * 0.03 * force * (0.35 + slides) * (0.4 + hash(vec2f(jump, 71.0)));
    let green = source(at);
    let red = source(clamp(at + vec2f(split, 0.0), vec2f(0.0), vec2f(1.0)));
    let blue = source(clamp(at - vec2f(split, 0.0), vec2f(0.0), vec2f(1.0)));
    let cover = max(green.a, max(red.a, blue.a));
    // Lines of the screen show while the signal is weak.
    let line = 1.0 - 0.22 * d * force * step(0.5, fract(uv.y * size.y / 4.0));
    return vec4f(vec3f(red.r, green.g, blue.b) * line, cover);
}
