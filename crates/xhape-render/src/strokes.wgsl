// The lines and fills along the edges of slices (`xhape_core::strokes`), drawn into a picture's texture, which the pass
// clears to their colour: only how opaque each pixel is gets written. The arithmetic is that of `Piece::cover` there.

// Two texels a line: its ends, and how far along the edge it starts.
@group(0) @binding(0) var sides: texture_2d<f32>;

struct Row {
    @location(0) area: vec4f,
    // The line's band, the fill and the perimeter.
    @location(1) band: vec4f,
    @location(2) middle_half: vec4f,
    // The sine and cosine of the turn, the length and what is drawn.
    @location(3) turn: vec4f,
    @location(4) parts: vec4f,
    @location(5) lines: vec2u,
    // The size of the picture.
    @location(6) size: vec2f,
};

struct Out {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) band: vec4f,
    @location(1) @interpolate(flat) middle_half: vec4f,
    @location(2) @interpolate(flat) turn: vec4f,
    @location(3) @interpolate(flat) parts: vec4f,
    @location(4) @interpolate(flat) lines: vec2u,
};

@vertex
fn vs(@builtin(vertex_index) i: u32, row: Row) -> Out {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u));
    let at = mix(row.area.xy, row.area.zw, corner) / row.size;
    var out: Out;
    out.pos = vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
    out.band = row.band;
    out.middle_half = row.middle_half;
    out.turn = row.turn;
    out.parts = row.parts;
    out.lines = row.lines;
    return out;
}

// How much of a pixel `at` from the start of a part `long` is in it, all in pixels.
fn part(at: f32, long: f32) -> f32 {
    return saturate(at + 0.5) * saturate(long - at + 0.5);
}

fn arc(along: f32, perimeter: f32, arc: vec2f) -> f32 {
    return part(fract(along / perimeter - arc.x) * perimeter, arc.y * perimeter);
}

fn sweep(at: f32, size: f32, length: f32, sweep: vec2f) -> f32 {
    let c = select(at, 1.0 - at, sweep.y > 0.5);
    return part((c - sweep.x) * size, length * size);
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    let p = in.pos.xy;
    let width = textureDimensions(sides).x;
    var far = 1e30;
    var along = 0.0;
    var inside = false;
    for (var i = 2u * in.lines.x; i < 2u * (in.lines.x + in.lines.y); i += 2u) {
        // The width is even, so both texels of a line are in one row.
        let at = vec2u(i % width, i / width);
        let ends = textureLoad(sides, at, 0);
        let way = ends.zw - ends.xy;
        let start = p - ends.xy;
        let t = saturate(dot(start, way) / dot(way, way));
        let off = start - way * t;
        let d = dot(off, off);
        if d < far {
            far = d;
            along = textureLoad(sides, at + vec2u(1u, 0u), 0).x + t * length(way);
        }
        if (ends.y > p.y) != (ends.w > p.y) && start.x > start.y / way.y * way.x {
            inside = !inside;
        }
    }
    let d = select(sqrt(far), -sqrt(far), inside);
    let perimeter = in.band.w;
    let long = in.turn.z;
    let kind = in.turn.w;
    var line = saturate(in.band.y - d + 0.5) * saturate(d - in.band.x + 0.5);
    if kind > 0.5 && kind < 2.5 {
        var drawn = arc(along, perimeter, in.parts.xy);
        if kind > 1.5 {
            drawn = max(drawn, arc(along, perimeter, in.parts.zw));
        }
        line *= drawn;
    }
    var cover = max(line, saturate(0.5 - d) * in.band.z);
    if kind > 2.5 {
        let down = kind > 4.5;
        let start = p - in.middle_half.xy;
        let place = vec2f(dot(start, in.turn.yx), dot(start, vec2f(-in.turn.x, in.turn.y)));
        let half = select(in.middle_half.z, in.middle_half.w, down);
        let at = (select(place.x, place.y, down) + half) / (2.0 * half);
        var drawn = sweep(at, 2.0 * half, long, in.parts.xy);
        if kind > 5.5 || (kind > 3.5 && !down) {
            drawn = max(drawn, sweep(at, 2.0 * half, long, in.parts.zw));
        }
        cover *= drawn;
    }
    return vec4f(0.0, 0.0, 0.0, cover);
}
