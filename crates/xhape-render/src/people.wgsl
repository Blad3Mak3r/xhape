// The people of a live picture (`xhape_core::people`), over nothing or over a background: the whole picture and a small one
// that says where they are, and what is behind them, read smoothly. `OnlyPeople::rgba_into` does the same sums.

@group(0) @binding(0) var whole: texture_2d<f32>;
// Values as they are kept (sRGB encoded), not light, with how much of each pixel is a person in the alpha.
@group(0) @binding(1) var small: texture_2d<f32>;
@group(0) @binding(2) var small_sampler: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    // One triangle that covers the target.
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

fn around(at: vec2f) -> vec4f {
    return textureSampleLevel(small, small_sampler, at / vec2f(textureDimensions(whole)), 0.0);
}

@fragment
fn over_nothing(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let picture = textureLoad(whole, vec2i(at.xy), 0);
    return vec4f(picture.rgb, picture.a * around(at.xy).a);
}

// The two are mixed as the values they are kept as, and the textures give and take light.
@fragment
fn over_background(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let picture = textureLoad(whole, vec2i(at.xy), 0);
    let behind = around(at.xy);
    let l = picture.rgb;
    let kept = select(1.055 * pow(l, vec3f(1.0 / 2.4)) - 0.055, l * 12.92, l <= vec3f(0.0031308));
    let v = mix(behind.rgb, kept, behind.a * picture.a);
    let light = select(pow((v + 0.055) / 1.055, vec3f(2.4)), v / 12.92, v <= vec3f(0.04045));
    return vec4f(light, 1.0);
}
