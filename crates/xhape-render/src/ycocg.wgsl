// Scaled YCoCg (HAP Q) and its alpha (HAP Q Alpha) to RGB, drawn into a picture's texture the size
// of the picture, so every other pass reads it like any RGBA picture. The colour texture is BC3
// with the chroma in red and green, a scale in blue and the luma in alpha; the alpha texture is BC4.
// The picture's texture is sRGB: the conversion gives the encoded values, so they are turned to
// light here for the texture to encode them back. The arithmetic is that of
// `xhape_core::ycocg_to_rgba_into`, in the units of bytes.

struct Params {
    // x is 1.0 when the alpha texture is the picture's alpha.
    alpha: vec4f,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var colour: texture_2d<f32>;
@group(0) @binding(2) var alpha: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    // One triangle that covers the target.
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let at = vec2i(pos.xy);
    let t = round(textureLoad(colour, at, 0) * 255.0);
    let scale = floor(t.b / 8.0) + 1.0;
    let co = trunc((t.r - 128.0) / scale);
    let cg = trunc((t.g - 128.0) / scale);
    let v = clamp(vec3f(t.a + co - cg, t.a + cg, t.a - co - cg), vec3f(0.0), vec3f(255.0)) / 255.0;
    let light = select(pow((v + 0.055) / 1.055, vec3f(2.4)), v / 12.92, v <= vec3f(0.04045));
    let a = select(1.0, textureLoad(alpha, at, 0).r, params.alpha.x > 0.5);
    return vec4f(light, a);
}
