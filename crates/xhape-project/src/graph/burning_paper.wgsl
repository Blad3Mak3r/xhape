// The outgoing picture burns away like a sheet of paper. The two pictures run the same code, h is
// 1 for the one arriving. The numbers are a: angle the fire comes from, b: raggedness, c: progress,
// d: scorch (how far the paper browns ahead of the fire), e: embers.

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

// About 0 to 1, each octave turned so that the grid of the noise never shows.
fn cloud(p: vec2f) -> f32 {
    let turn = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var at = p;
    var sum = 0.0;
    var part = 0.5;
    for (var octave = 0; octave < 5; octave++) {
        sum += part * noise(at);
        at = turn * at * 2.03 + 19.7;
        part *= 0.5;
    }
    return sum;
}

fn shade(uv: vec2f, size: vec2f, time: f32, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32) -> vec4f {
    let picture = source(uv);
    let arriving = h > 0.5;
    if (c >= 1.0) {
        return picture;
    }
    if (c <= 0.0) {
        return select(picture, vec4f(0.0), arriving);
    }
    let aspect = size.x / size.y;
    let p = uv * vec2f(aspect, 1.0);
    let dir = vec2f(cos(radians(a)), sin(radians(a)));
    let along = 0.5 + dot(uv - 0.5, dir) / (abs(dir.x) + abs(dir.y));
    // When the fire gets here, 0 to 1. The big patches open holes ahead of it, the small ones fray
    // the edge.
    let big = smoothstep(0.2, 0.8, cloud(p * 2.6 + 7.0));
    let small = cloud(p * 17.0) - 0.5;
    let at = clamp(mix(along, 0.35 * along + 0.65 * big, 0.75 * b) + 0.09 * (0.3 + b) * small, 0.0, 1.0);

    let scorch = 0.02 + 0.2 * d;
    let glow = 0.028;
    // The fire starts with its scorch out of the picture and ends with its embers out of it.
    let fire = c * (1.0 + scorch + glow) - scorch;
    // How far ahead of the fire this place is; below 0 it has burnt.
    let ahead = at - fire;
    let px = 1.5 / size.y;
    let paper = smoothstep(-px, px, ahead);

    let flicker = 0.65 + 0.35 * sin(time * 9.0 + 6.0 * noise(p * 3.0));
    // Thin worms of fire where the noise crosses its middle.
    let vein = 1.0 - smoothstep(0.0, 0.05, abs(cloud(p * 13.0 + vec2f(0.0, time * 0.12)) - 0.48));
    if (arriving) {
        // The heat of the edge lights the picture under it for a moment.
        let heat = e * exp(min(ahead, 0.0) / (0.6 * glow)) * flicker;
        return vec4f(picture.rgb + picture.a * heat * vec3f(0.5, 0.11, 0.01), picture.a) * (1.0 - paper);
    }
    let near = clamp(1.0 - ahead / scorch, 0.0, 1.0);
    // Paper yellows, browns and turns to char.
    let light = dot(picture.rgb, vec3f(0.2126, 0.7152, 0.0722));
    var colour = mix(picture.rgb, light * vec3f(0.95, 0.55, 0.22), smoothstep(0.0, 0.5, near));
    let char_at = near + 0.5 * (cloud(p * 11.0) - 0.5);
    colour *= 1.0 - 0.97 * smoothstep(0.3, 0.85, char_at);
    // A thin line of fire at the very edge, and embers alive in the char behind it.
    let line = exp(-max(ahead, 0.0) / (0.16 * glow));
    let embers = exp(-max(ahead, 0.0) / glow) * vein;
    let hot = e * flicker * (1.6 * line + 0.5 * embers);
    colour += picture.a * hot * mix(vec3f(1.0, 0.16, 0.01), vec3f(1.0, 0.62, 0.2), line);
    return vec4f(colour, picture.a) * paper;
}
