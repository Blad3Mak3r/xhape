// A picture coloured by a cube of colours (after `blend.wgsl`, for the encoding the cube works in).
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var cube: texture_3d<f32>;
@group(0) @binding(2) var<uniform> amount: f32;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y, 0.0, 1.0);
}

fn point(at: vec3f) -> vec3f {
    return textureLoad(cube, vec3i(at), 0).rgb;
}

// Between the four points of the tetrahedron the colour falls in, so that greys stay grey.
fn look_up(colour: vec3f) -> vec3f {
    let last = f32(textureDimensions(cube).x - 1u);
    let along = clamp(colour, vec3f(0.0), vec3f(1.0)) * last;
    let base = min(floor(along), vec3f(last - 1.0));
    let f = along - base;
    var first = vec3f(0.0, 0.0, 1.0);
    if f.r >= f.g && f.r >= f.b {
        first = vec3f(1.0, 0.0, 0.0);
    } else if f.g >= f.b {
        first = vec3f(0.0, 1.0, 0.0);
    }
    var third = vec3f(1.0, 0.0, 0.0);
    if f.b <= f.g && f.b <= f.r {
        third = vec3f(0.0, 0.0, 1.0);
    } else if f.g <= f.r {
        third = vec3f(0.0, 1.0, 0.0);
    }
    let high = max(f.r, max(f.g, f.b));
    let low = min(f.r, min(f.g, f.b));
    let middle = f.r + f.g + f.b - high - low;
    return (1.0 - high) * point(base) + (high - middle) * point(base + first)
        + (middle - low) * point(base + 1.0 - third) + low * point(base + 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = textureLoad(picture, vec2i(pos.xy), 0);
    let encoded = to_gamma(c.rgb);
    return vec4f(from_gamma(mix(encoded, look_up(encoded), amount)), c.a);
}
