// Bars, lines and particles (`xhape_core::shapes`), drawn into a picture's texture. The arithmetic is that of
// `Mask` and `lit` there.

struct Look {
    size: vec2f,
    // How far the first colour reaches, and how much farther the second starts.
    inner_reach: vec2f,
    middle: vec2f,
    axes: vec2f,
    colour: vec4f,
    other: vec4f,
};
@group(0) @binding(0) var<uniform> look: Look;
// Two texels a particle: its middle, radius and edge, and its colour and how solid it is.
@group(0) @binding(1) var dots: texture_2d<f32>;

struct Out {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) ends: vec4f,
    @location(1) @interpolate(flat) more: vec2f,
};

fn placed(at: vec2f, ends: vec4f, more: vec2f) -> Out {
    let share = at / look.size;
    return Out(vec4f(share.x * 2.0 - 1.0, 1.0 - share.y * 2.0, 0.0, 1.0), ends, more);
}

fn corner(i: u32) -> vec2f {
    return vec2f(f32(i & 1u), f32(i >> 1u));
}

fn light(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

// A mark: its ends, and half of its width, or less than 0 for an upright rectangle. What it draws goes a pixel past it,
// clear and with its colour, for a screen that stretches the picture to mix.
@vertex
fn mark(@builtin(vertex_index) i: u32, @location(0) ends: vec4f, @location(1) more: vec2f) -> Out {
    if more.x < 0.0 {
        return placed(mix(floor(ends.xy) - 1.0, ceil(ends.zw) + 1.0, corner(i)), ends, more);
    }
    let way = ends.zw - ends.xy;
    let long = length(way);
    let along = select(vec2f(1.0, 0.0), way / max(long, 1e-9), long > 0.0) * (more.x + 2.0);
    let side = vec2f(-along.y, along.x) * (corner(i).y * 2.0 - 1.0);
    return placed(mix(ends.xy - along, ends.zw + along, corner(i).x) + side, ends, more);
}

@fragment
fn marked(in: Out) -> @location(0) vec4f {
    let p = in.pos.xy;
    var cover: f32;
    if in.more.x < 0.0 {
        let inside = saturate(min(p + 0.5, in.ends.zw) - max(p - 0.5, in.ends.xy));
        cover = inside.x * inside.y;
    } else {
        let way = in.ends.zw - in.ends.xy;
        let start = p - in.ends.xy;
        let t = saturate(dot(start, way) / max(dot(way, way), 1e-9));
        cover = saturate(in.more.x + 0.5 - length(start - way * t));
    }
    let away = length((p - look.middle) * look.axes);
    let t = saturate((away - look.inner_reach.x) / look.inner_reach.y);
    return vec4f(light(mix(look.colour.rgb, look.other.rgb, t)), cover);
}

// A tile: its sides, and the first of its particles and how many there are.
@vertex
fn tile(@builtin(vertex_index) i: u32, @location(0) area: vec4f, @location(1) more: vec2f) -> Out {
    return placed(mix(area.xy, area.zw, corner(i)), area, more);
}

@fragment
fn dotted(in: Out) -> @location(0) vec4f {
    let width = textureDimensions(dots).x;
    var colour = vec3f(0.0);
    var alpha = 0.0;
    let first = 2u * u32(in.more.x);
    for (var i = first; i < first + 2u * u32(in.more.y); i += 2u) {
        // The width is even, so both texels of a particle are in one row.
        let at = vec2u(i % width, i / width);
        let place = textureLoad(dots, at, 0);
        let away = distance(in.pos.xy, place.xy);
        if away >= place.z + 2.0 {
            continue;
        }
        let ink = textureLoad(dots, at + vec2u(1u, 0u), 0);
        let cover = saturate((place.z + 0.5 - away) / place.w) * ink.a;
        if cover > 0.0 {
            // They add up, as lights do, their colours by their weight.
            colour = (colour * alpha + ink.rgb * cover) / (alpha + cover);
            alpha = min(alpha + cover, 1.0);
        } else if alpha == 0.0 {
            colour = ink.rgb;
        }
    }
    return vec4f(light(colour), alpha);
}
