// A screen sent with a transparent background is drawn through its slices with its light multiplied
// by its alpha; this gives it back straight, as what receives it expects.
@group(0) @binding(0) var drawn: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = textureLoad(drawn, vec2i(pos.xy), 0);
    return vec4f(clamp(c.rgb / max(c.a, 0.00001), vec3f(0.0), vec3f(1.0)), c.a);
}
