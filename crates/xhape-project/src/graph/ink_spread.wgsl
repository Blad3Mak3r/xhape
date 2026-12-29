// The incoming picture carried by drops of ink that fall, spread and run into each other. The
// numbers are a: drops, b: tendrils, c: progress, d: ink (how dark the wet edge is), e: bleed.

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

// About -0.5 to 0.5, each octave turned so that the grid of the noise never shows.
fn cloud(p: vec2f) -> f32 {
    let turn = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var at = p;
    var sum = 0.0;
    var part = 0.5;
    for (var octave = 0; octave < 4; octave++) {
        sum += part * (noise(at) - 0.5);
        at = turn * at * 2.03 + 19.7;
        part *= 0.5;
    }
    return sum;
}

fn shade(uv: vec2f, size: vec2f, time: f32, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32) -> vec4f {
    let picture = source(uv);
    if (c <= 0.0) {
        return vec4f(0.0);
    }
    if (c >= 1.0) {
        return picture;
    }
    let aspect = size.x / size.y;
    let p = uv * vec2f(aspect, 1.0);
    let n = clamp(round(a), 1.0, 24.0);
    // How far one drop has to run for all of them to cover the picture.
    let reach = 1.15 * sqrt(aspect / n);
    let fine = 2.2 / reach;
    // The water pushes the ink about: a noise moved by another one draws the curls.
    let push = vec2f(cloud(p * fine + 3.1), cloud(p * fine + 47.3));
    let curl = cloud(p * fine * 1.7 + 2.6 * push);
    // Fine fingers at the edge, on top of the big curls.
    let finger = cloud(p * fine * 5.0 + 4.0 * push);
    let q = p + reach * b * (0.7 * push + 0.4 * curl);

    // When the ink gets here, 0 to 1: that of the first drop to come, with the meeting of two rounded.
    var at = 9.0;
    for (var i = 0.0; i < n; i += 1.0) {
        // Evenly spread places that never line up.
        let drop = fract(vec2f(0.5) + i * vec2f(0.7548777, 0.5698403));
        let falls = 0.4 * fract(i * 0.618034) * min(n - 1.0, 1.0);
        let far = length(q - drop * vec2f(aspect, 1.0)) / reach;
        let comes = falls + (1.0 - falls) * far * (0.35 + 0.65 * far);
        let near = max(0.09 - abs(at - comes), 0.0) / 0.09;
        at = min(at, comes) - 0.0225 * near * near;
    }
    // Paper drinks the ink unevenly.
    let grain = noise(p * 190.0) - 0.5 + 0.8 * (noise(p * 71.0) - 0.5);
    at = clamp(at + 0.22 * b * finger + 0.06 * e * grain, 0.0, 1.0);

    let soft = 0.012 + 0.16 * e;
    // The wet edge comes first, and the picture shows as it thins out.
    let wet = 0.03 + 0.3 * d;
    let front = c * (1.0 + soft + wet) - soft;
    let ink = 1.0 - smoothstep(front, front + soft, at);
    let clear = 1.0 - smoothstep(front - wet, front - 0.3 * wet, at + 0.5 * wet * curl);
    // The ink is gone by the end, however wide its edge.
    let dark = smoothstep(0.0, 0.25, d) * (1.0 - smoothstep(0.9, 1.0, c));
    let shown = mix(ink, ink * clear, dark);
    let cover = shown * picture.a + ink - shown;
    return vec4f(picture.rgb * shown, clamp(cover, 0.0, 1.0));
}
