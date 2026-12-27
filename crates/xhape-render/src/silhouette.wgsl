// The effects of a silhouette, what is not transparent of a picture (see `silhouette.rs`), added to
// the shared graph code and its filters. `p.controls` holds the settings, `p.c.y` is the height in
// pixels and `p.c.w` the seconds since the last frame.

// How much each pixel is of the silhouette, in the alpha.
fn shape_image(uv: vec2f) -> vec4f {
    return vec4f(0.0, 0.0, 0.0, tap(composition, uv, 0.0).a);
}

// The line on the edge of the silhouette: a blur of it is half way there, and near nothing or whole
// away from it.
fn outline_image(shape: texture_2d<f32>, uv: vec2f) -> vec4f {
    let level = blur_image(shape, uv, 0.15 + 3.0 * p.controls[0].w).a;
    return vec4f(0.0, 0.0, 0.0, smoothstep(0.3, 0.8, 4.0 * level * (1.0 - level)));
}

// The picture with a neon tube along its edge: a near white core and its light around.
fn neon_image(line: texture_2d<f32>, uv: vec2f) -> vec4f {
    let colour = p.controls[0].rgb;
    let width = 0.15 + 3.0 * p.controls[0].w;
    let reach = width + 9.0 * p.controls[1].y;
    let core = tap(line, uv, 0.0).a;
    // The wider a line is spread the fainter it gets, which the reach over the width makes up for.
    let spread = blur_image(line, uv, reach).a * (1.0 + reach / width);
    let picture = scene(uv) * p.controls[1].z;
    // Over the picture the glow is held back, so a face keeps its features.
    let veil = 1.0 - 0.6 * picture.a;
    let halo = (1.0 - exp(-2.0 * p.controls[1].x * spread)) * veil * (1.0 - core);
    let light = halo + core;
    let rgb = colour * halo + mix(colour, vec3f(1.0), 0.6) * core + picture.rgb * (1.0 - core);
    let cover = light + picture.a * (1.0 - light);
    return vec4f(rgb / max(cover, 0.00001), cover);
}

// The old trail at `at` as a straight colour. Clear pixels have no colour to give, so the four
// around are weighed by their alpha.
fn old_trail(past: texture_2d<f32>, at: vec2f) -> vec4f {
    if !inside(at) {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(past));
    let q = at * vec2f(size) - 0.5;
    let first = vec2i(floor(q));
    let f = fract(q);
    var rgb = vec3f(0.0);
    var cover = 0.0;
    for (var n = 0; n < 4; n++) {
        let o = vec2i(n % 2, n / 2);
        let c = textureLoad(past, clamp(first + o, vec2i(0), size - 1), 0);
        let near = mix(1.0 - f, f, vec2f(o));
        rgb += c.rgb * c.a * near.x * near.y;
        cover += c.a * near.x * near.y;
    }
    return vec4f(rgb / max(cover, 0.00001), cover);
}

// The silhouettes so far as straight colours, whose alpha is the time they have left.
fn trail_image(past: texture_2d<f32>, uv: vec2f) -> vec4f {
    let dt = p.c.w;
    let scale = pow(max(p.controls[1].z, 0.1), dt);
    let old = old_trail(past, history_at(uv, scale, 0.0, vec2f(0.0)));
    // A frame of a long trail takes away less than a step of 8 bits, so which pixels lose one is random.
    let chance = fract(sin(dot(uv * p.c.y, vec2f(12.9898, 78.233)) + fract(p.a.x) * 43.0) * 43758.5453);
    let left = max(old.a - dt / max(p.controls[1].x, 0.05) + (chance - 0.5) / 255.0, 0.0) * step(0.002, old.a);
    let fresh = tap(composition, uv, 0.0);
    let kept = left * (1.0 - fresh.a);
    let rgb = (fresh.rgb * fresh.a + old.rgb * kept) / max(fresh.a + kept, 0.00001);
    return vec4f(rgb, max(fresh.a, left));
}

// The picture over its trail, which is painted and fades.
fn trailed_image(trail: texture_2d<f32>, uv: vec2f) -> vec4f {
    let past = tap(trail, uv, 0.0);
    let cover = past.a * past.a * p.controls[1].y;
    let painted = vec4f(mix(past.rgb, p.controls[0].rgb, p.controls[0].w) * cover, cover);
    let c = over_image(scene(uv), painted);
    return vec4f(c.rgb / max(c.a, 0.00001), c.a);
}
