// The letters of a text (`xhape_text::Lettering`), each over the ones before it. They mix as the values of sRGB, so a
// picture whose letters differ in colour is drawn into `letters.rs`'s own texture first, and `settle` writes it. The
// arithmetic is that of `Lettering::rgba_into`.

// The coverage of the glyphs, and premultiplied RGBA for those with their own colours.
@group(0) @binding(0) var ink: texture_2d<f32>;
@group(0) @binding(1) var coloured: texture_2d<f32>;

struct Row {
    // How far a pixel of the glyph goes on the canvas, a row across and a row down.
    @location(0) to: vec4f,
    // Where its corner is, on the canvas and in the texture.
    @location(1) start_corner: vec4f,
    // The size of the glyph and of the canvas.
    @location(2) size_canvas: vec4f,
    @location(3) colour: vec4f,
    // How much steeper its edge is made; 0 for a glyph with its own colours.
    @location(4) edge: f32,
};

struct Out {
    @builtin(position) pos: vec4f,
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) corner_size: vec4f,
    @location(2) @interpolate(flat) colour: vec4f,
    @location(3) @interpolate(flat) edge: f32,
};

@vertex
fn vs(@builtin(vertex_index) i: u32, row: Row) -> Out {
    let size = row.size_canvas.xy;
    // Half a pixel more on each side, which its edges fade over.
    let at = mix(vec2f(-0.5), size + 0.5, vec2f(f32(i & 1u), f32(i >> 1u)));
    let place = (row.start_corner.xy + vec2f(dot(row.to.xy, at), dot(row.to.zw, at))) / row.size_canvas.zw;
    var out: Out;
    out.pos = vec4f(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0);
    out.at = at;
    out.corner_size = vec4f(row.start_corner.zw, size);
    out.colour = row.colour;
    out.edge = row.edge;
    return out;
}

fn texel(in: Out, at: vec2i) -> vec4f {
    if any(at < vec2i(0)) || any(at >= vec2i(in.corner_size.zw)) {
        return vec4f(0.0);
    }
    let place = vec2i(in.corner_size.xy) + at;
    if in.edge == 0.0 {
        return textureLoad(coloured, place, 0);
    }
    return vec4f(textureLoad(ink, place, 0).r);
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    let at = in.at - 0.5;
    let first = floor(at);
    let part = at - first;
    let p = vec2i(first);
    let above = mix(texel(in, p), texel(in, p + vec2i(1, 0)), part.x);
    let below = mix(texel(in, p + vec2i(0, 1)), texel(in, p + vec2i(1, 1)), part.x);
    let seen = mix(above, below, part.y);
    if in.edge == 0.0 {
        return seen * in.colour.a;
    }
    let cover = saturate((seen.a - 0.5) * in.edge + 0.5);
    return cover * vec4f(in.colour.rgb, 1.0) * in.colour.a;
}

@vertex
fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn light(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

// The letters drawn before, here in `ink`, as colours that are not premultiplied.
@fragment
fn settle(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let seen = textureLoad(ink, vec2i(pos.xy), 0);
    if seen.a <= 0.0 {
        discard;
    }
    return vec4f(light(saturate(seen.rgb / seen.a)), seen.a);
}

// Only for how opaque the letters are all together, which the blending applies.
@fragment
fn fade() -> @location(0) vec4f {
    return vec4f(0.0);
}
