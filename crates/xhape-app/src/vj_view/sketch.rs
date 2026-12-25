//! The still sketch a generator's cell shows (plan item V2): what it draws, as a few layers of gradients and
//! blocks, so a screen of cells never flashes or waits on the GPU. Nothing here knows Slint.
//!
//! The layers are in a 160 x 90 space whatever size they are drawn at, and are laid over the dark of an empty
//! composition, bottom layer first.

use xhape_project::vj::Generator;

use super::cells::hex;

/// The dark of an empty composition, which a sketch is laid over.
const GROUND: [u8; 3] = [5, 6, 7];
/// The size the layers are drawn for.
const SPACE: (f32, f32) = (160.0, 90.0);
const CLEAR: [u8; 4] = [0, 0, 0, 0];

const BARS: [[u8; 3]; 7] = [
    [255, 255, 255],
    [255, 255, 0],
    [0, 255, 255],
    [0, 255, 0],
    [255, 0, 255],
    [255, 0, 0],
    [0, 0, 255],
];

/// Where a colour stop sits along its gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    /// A fraction of the gradient's length (its radius, for a radial one).
    Frac(f32),
    /// Pixels of the 160 x 90 space.
    Px(f32),
    /// Degrees around a conic gradient.
    Deg(f32),
}

/// How far a radial gradient reaches.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Reach {
    /// A circle to the farthest corner.
    Circle,
    /// An ellipse to the farthest corner, in the proportions of the farthest sides.
    Ellipse,
    /// An ellipse of these fractions of the box's width and height.
    Sized(f32, f32),
    /// A circle of this radius.
    Radius(f32),
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    /// Along `angle` degrees, 0 up and 90 right (as CSS).
    Linear(f32),
    /// Out from the point (fractions of the box) to `Reach`.
    Radial(f32, f32, Reach),
    /// Around the point, starting at `from` degrees.
    Conic(f32, f32, f32),
    /// Rectangles (x, y, width, height) of the colour of the first stop.
    Blocks(Vec<[f32; 4]>),
}

#[derive(Debug, Clone, PartialEq)]
struct Layer {
    shape: Shape,
    stops: Vec<([u8; 4], At)>,
    /// The stops start over where they end, as a repeating gradient does.
    repeat: bool,
    /// The part of the space it fills, as fractions: x, y, width, height.
    area: [f32; 4],
    /// The size of the tile it repeats in, when it is a pattern.
    tile: Option<(f32, f32)>,
}

impl Layer {
    fn new(shape: Shape, stops: &[([u8; 4], At)]) -> Self {
        Self {
            shape,
            stops: stops.to_vec(),
            repeat: false,
            area: [0.0, 0.0, 1.0, 1.0],
            tile: None,
        }
    }

    fn repeating(mut self) -> Self {
        self.repeat = true;
        self
    }

    fn tiled(mut self, w: f32, h: f32) -> Self {
        self.tile = Some((w, h));
        self
    }

    fn within(mut self, area: [f32; 4]) -> Self {
        self.area = area;
        self
    }

    fn blocks(rects: Vec<[f32; 4]>, colour: [u8; 3]) -> Self {
        Self::new(Shape::Blocks(rects), &[(opaque(colour), At::Frac(0.0))])
    }

    /// The colour (premultiplied RGBA, 0 to 1) at the pixel `(x, y)` of the 160 x 90 space.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let [ax, ay, aw, ah] = self.area;
        let (ox, oy) = (ax * SPACE.0, ay * SPACE.1);
        let (mut bw, mut bh) = (aw * SPACE.0, ah * SPACE.1);
        let (mut lx, mut ly) = (x - ox, y - oy);
        if lx < 0.0 || ly < 0.0 || lx >= bw || ly >= bh {
            return [0.0; 4];
        }
        if let Some((tw, th)) = self.tile {
            (lx, ly, bw, bh) = (lx.rem_euclid(tw), ly.rem_euclid(th), tw, th);
        }
        if let Shape::Blocks(rects) = &self.shape {
            let lit = rects
                .iter()
                .any(|r| lx >= r[0] && lx < r[0] + r[2] && ly >= r[1] && ly < r[1] + r[3]);
            return if lit {
                premultiplied(self.stops[0].0)
            } else {
                [0.0; 4]
            };
        }
        let (t, scale) = match self.shape {
            Shape::Linear(angle) => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let length = (bw * sin).abs() + (bh * cos).abs();
                let (dx, dy) = (lx - bw / 2.0, ly - bh / 2.0);
                ((dx * sin - dy * cos) + length / 2.0, length.max(1.0))
            }
            Shape::Radial(cx, cy, reach) => {
                let (dx, dy) = (lx - cx * bw, ly - cy * bh);
                let (fx, fy) = ((cx * bw).max(bw - cx * bw), (cy * bh).max(bh - cy * bh));
                let (rx, ry) = match reach {
                    Reach::Circle => {
                        let r = fx.hypot(fy);
                        (r, r)
                    }
                    Reach::Ellipse => {
                        (fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2)
                    }
                    Reach::Sized(w, h) => (w * bw, h * bh),
                    Reach::Radius(r) => (r, r),
                };
                ((dx / rx).hypot(dy / ry) * rx, rx.max(1.0))
            }
            Shape::Conic(from, cx, cy) => {
                let (dx, dy) = (lx - cx * bw, ly - cy * bh);
                let turn = dx.atan2(-dy).to_degrees() - from;
                (turn.rem_euclid(360.0), 360.0)
            }
            Shape::Blocks(_) => return [0.0; 4],
        };
        self.colour(t, scale)
    }

    fn position(at: At, scale: f32) -> f32 {
        match at {
            At::Frac(f) => f * scale,
            At::Px(p) => p,
            At::Deg(d) => d,
        }
    }

    /// The colour at `t` along the gradient, where `scale` is what a fraction of it is worth: the stops blend,
    /// and two at one place make a hard edge.
    fn colour(&self, t: f32, scale: f32) -> [f32; 4] {
        let mut at = f32::MIN;
        let stops: Vec<(f32, [f32; 4])> = self
            .stops
            .iter()
            .map(|(colour, pos)| {
                // A stop never sits before the one ahead of it.
                at = at.max(Self::position(*pos, scale));
                (at, premultiplied(*colour))
            })
            .collect();
        let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
        let t = if self.repeat && last > first {
            first + (t - first).rem_euclid(last - first)
        } else {
            t
        };
        let Some(next) = stops.iter().position(|stop| t < stop.0) else {
            return stops[stops.len() - 1].1;
        };
        if next == 0 {
            return stops[0].1;
        }
        let (a, b) = (stops[next - 1], stops[next]);
        let k = (t - a.0) / (b.0 - a.0);
        std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * k)
    }
}

fn opaque(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
}

fn premultiplied(c: [u8; 4]) -> [f32; 4] {
    let a = f32::from(c[3]) / 255.0;
    [
        f32::from(c[0]) / 255.0 * a,
        f32::from(c[1]) / 255.0 * a,
        f32::from(c[2]) / 255.0 * a,
        a,
    ]
}

/// A generator's sketch in a cell: its colours when it has them, a picture of what it draws otherwise.
#[derive(Debug, Clone, PartialEq)]
pub struct Swatch {
    layers: Vec<Layer>,
}

/// The stops `(#rrggbb or "" for clear, where)` as colours.
fn stops(list: &[(&str, At)]) -> Vec<([u8; 4], At)> {
    list.iter()
        .map(|(colour, at)| {
            (
                if colour.is_empty() {
                    CLEAR
                } else {
                    opaque(hex(colour))
                },
                *at,
            )
        })
        .collect()
}

/// A gradient of `list` as a layer.
fn layer(shape: Shape, list: &[(&str, At)]) -> Layer {
    Layer {
        stops: stops(list),
        ..Layer::new(shape, &[])
    }
}

/// The sketch of a bundled generator graph, by its id: what it draws, held still.
fn graph(patch: &str) -> Vec<Layer> {
    use At::{Deg, Frac, Px};
    let line =
        |angle, a: &str, b: &str| layer(Shape::Linear(angle), &[(a, Frac(0.0)), (b, Frac(1.0))]);
    // A pair of colours with a clear band, as repeating rings and lines are drawn.
    let rings = |shape: Shape, ink: &str, width: f32, gap: f32, ground: &str| {
        layer(
            shape,
            &[
                (ink, Px(0.0)),
                (ink, Px(width)),
                (ground, Px(width + 1.0)),
                (ground, Px(gap)),
            ],
        )
        .repeating()
    };
    let spots = |cx, cy, ink: &str, inner, outer| {
        layer(
            Shape::Radial(cx, cy, Reach::Ellipse),
            &[(ink, Frac(0.0)), (ink, Frac(inner)), ("", Frac(outer))],
        )
    };
    // Stops are listed top layer first, as a style sheet writes them; the sketch wants the bottom first.
    let mut layers = match patch {
        "builtin/line-weave" => vec![
            layer(
                Shape::Linear(112.0),
                &[
                    ("", Px(0.0)),
                    ("", Px(11.0)),
                    ("#050b16", Px(11.0)),
                    ("#050b16", Px(16.0)),
                ],
            )
            .repeating(),
            line(125.0, "#6df3f3", "#ee6aad"),
        ],
        "builtin/chromatic-drift" => vec![layer(
            Shape::Linear(125.0),
            &[
                ("#292052", Frac(0.0)),
                ("#717fb1", Frac(0.56)),
                ("#f39488", Frac(1.0)),
            ],
        )],
        "builtin/radial-rings" => vec![
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("", Px(0.0)),
                    ("", Px(3.0)),
                    ("#060211", Px(4.0)),
                    ("#060211", Px(8.0)),
                ],
            )
            .repeating(),
            line(125.0, "#ff7d18", "#ef218a"),
        ],
        "builtin/tilted-checkerboard" => vec![
            layer(
                Shape::Conic(26.0, 0.5, 0.5),
                &[
                    ("#470a21", Deg(0.0)),
                    ("#470a21", Deg(90.0)),
                    ("#ffad66", Deg(90.0)),
                    ("#ffad66", Deg(180.0)),
                ],
            )
            .repeating()
            .tiled(28.0, 23.0),
        ],
        "builtin/line-landscape" => vec![
            rings(
                Shape::Radial(0.45, 1.3, Reach::Sized(1.2, 0.76)),
                "#3bcfc2",
                1.0,
                6.0,
                "",
            )
            .within([0.0, 0.47, 1.0, 0.53]),
            layer(
                Shape::Linear(180.0),
                &[("#040b1f", Frac(0.0)), ("#381447", Frac(1.0))],
            ),
        ],
        "builtin/crossing-waves" => vec![
            rings(
                Shape::Radial(0.92, -0.6, Reach::Ellipse),
                "#c288fc",
                1.0,
                6.0,
                "",
            ),
            rings(
                Shape::Radial(0.14, 1.45, Reach::Ellipse),
                "#6be8ff",
                1.0,
                6.0,
                "#0f0942",
            ),
        ],
        "builtin/spiral-bloom" => vec![
            layer(
                Shape::Radial(0.46, 0.56, Reach::Ellipse),
                &[
                    ("", Px(0.0)),
                    ("", Px(3.0)),
                    ("#1b0426", Px(5.0)),
                    ("#1b0426", Px(7.0)),
                    ("", Px(10.0)),
                    ("", Px(12.0)),
                ],
            )
            .repeating(),
            layer(
                Shape::Conic(-50.0, 0.5, 0.5),
                &[
                    ("#1b0426", Frac(0.0)),
                    ("#f2247a", Frac(0.2)),
                    ("#a88cff", Frac(0.4)),
                    ("#1b0426", Frac(0.6)),
                    ("#f2247a", Frac(0.8)),
                    ("#1b0426", Frac(1.0)),
                ],
            ),
        ],
        "builtin/pulse-tunnel" => vec![
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("#020a08", Frac(0.0)),
                    ("#020a08", Frac(0.08)),
                    ("", Frac(0.55)),
                ],
            ),
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("#020a08", Frac(0.0)),
                    ("#020a08", Frac(0.04)),
                    ("#048a66", Frac(0.06)),
                    ("#9ef038", Frac(0.09)),
                    ("#020a08", Frac(0.10)),
                    ("#020a08", Frac(0.12)),
                ],
            )
            .repeating(),
        ],
        "builtin/geometric-tiles" => vec![
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[("#70ebad", Px(0.0)), ("#70ebad", Px(2.0)), ("", Px(2.5))],
            )
            .tiled(16.0, 14.0),
            layer(
                Shape::Conic(45.0, 0.5, 0.5),
                &[
                    ("#090a0e", Frac(0.0)),
                    ("#090a0e", Frac(0.25)),
                    ("#ef752b", Frac(0.25)),
                    ("#ef752b", Frac(0.5)),
                    ("#090a0e", Frac(0.5)),
                    ("#090a0e", Frac(0.75)),
                    ("#ef752b", Frac(0.75)),
                    ("#ef752b", Frac(1.0)),
                ],
            )
            .tiled(16.0, 14.0),
        ],
        "builtin/noise-field" => vec![
            spots(0.28, 0.62, "#0b8f8a", 0.0, 0.38),
            spots(0.74, 0.3, "#f06a4e", 0.0, 0.42),
            layer(
                Shape::Linear(125.0),
                &[
                    ("#7a1f9a", Frac(0.0)),
                    ("#2b3b8f", Frac(0.6)),
                    ("#c64a8a", Frac(1.0)),
                ],
            ),
        ],
        "builtin/voronoi-cells" => vec![
            spots(0.22, 0.3, "#3b1a9a", 0.14, 0.15),
            spots(0.7, 0.24, "#3b1a9a", 0.12, 0.13),
            spots(0.46, 0.74, "#3b1a9a", 0.16, 0.17),
            line(125.0, "#f0a0a0", "#ffd98a"),
        ],
        "builtin/kaleido-bloom" => vec![
            layer(
                Shape::Conic(0.0, 0.5, 0.5),
                &[
                    ("#fb5c48", Deg(0.0)),
                    ("#fb5c48", Deg(9.0)),
                    ("", Deg(9.0)),
                    ("", Deg(22.0)),
                    ("#70ebad", Deg(22.0)),
                    ("#70ebad", Deg(26.0)),
                    ("", Deg(26.0)),
                    ("", Deg(45.0)),
                ],
            )
            .repeating(),
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[("#04021a", Frac(0.0)), ("#3b1a9a", Frac(1.0))],
            ),
        ],
        "builtin/glow-rings" => vec![
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("#01030d", Frac(0.0)),
                    ("#01030d", Frac(0.05)),
                    ("#66e0ff", Frac(0.07)),
                    ("#ff4fb8", Frac(0.10)),
                    ("#01030d", Frac(0.12)),
                    ("#01030d", Frac(0.14)),
                ],
            )
            .repeating(),
        ],
        "builtin/feedback-tunnel" => vec![
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("#8ae4ff", Frac(0.0)),
                    ("#8ae4ff", Frac(0.05)),
                    ("", Frac(0.06)),
                ],
            ),
            layer(
                Shape::Radial(0.5, 0.5, Reach::Circle),
                &[
                    ("#1a0d3a", Frac(0.0)),
                    ("#1a0d3a", Frac(0.06)),
                    ("#8a3a9a", Frac(0.09)),
                    ("#1a0d3a", Frac(0.14)),
                ],
            )
            .repeating(),
        ],
        "builtin/shader-plasma" => vec![
            spots(0.24, 0.34, "#ff4fd8", 0.16, 0.3),
            spots(0.7, 0.66, "#5fe8ff", 0.14, 0.3),
            spots(0.76, 0.22, "#ffe14f", 0.1, 0.24),
            layer(
                Shape::Linear(120.0),
                &[
                    ("#c05cff", Frac(0.0)),
                    ("#ff8ad8", Frac(0.5)),
                    ("#7ad0ff", Frac(1.0)),
                ],
            ),
        ],
        _ => vec![
            layer(
                Shape::Linear(135.0),
                &[
                    ("#222638", Px(0.0)),
                    ("#222638", Px(10.0)),
                    ("#2f3b52", Px(10.0)),
                    ("#2f3b52", Px(11.0)),
                    ("#222638", Px(11.0)),
                    ("#222638", Px(17.0)),
                ],
            )
            .repeating(),
        ],
    };
    layers.reverse();
    layers
}

/// A generator's picture in a cell: its colours when it has them, a sketch of what it draws otherwise.
pub fn swatch(generator: &Generator) -> Swatch {
    use At::{Frac, Px};
    let flat = |c: [u8; 3]| {
        vec![Layer::new(
            Shape::Linear(0.0),
            &[(opaque(c), Frac(0.0)), (opaque(c), Frac(1.0))],
        )]
    };
    let lit = |colour: &str, rects: Vec<[f32; 4]>| vec![Layer::blocks(rects, hex(colour))];
    let layers = match generator {
        Generator::Solid { colour } => flat(hex(colour)),
        Generator::Strobe { colour, .. } => vec![Layer::new(
            Shape::Linear(135.0),
            &[
                (opaque(hex(colour)), Frac(0.0)),
                (opaque(hex(colour)), Frac(0.43)),
                (opaque([5, 6, 7]), Frac(0.43)),
                (opaque([5, 6, 7]), Frac(1.0)),
            ],
        )],
        Generator::Gradient { from, to, angle } => vec![Layer::new(
            Shape::Linear(angle + 90.0),
            &[(opaque(hex(from)), Frac(0.0)), (opaque(hex(to)), Frac(1.0))],
        )],
        Generator::Bars => vec![Layer::new(
            Shape::Linear(90.0),
            &BARS
                .iter()
                .enumerate()
                .flat_map(|(i, c)| {
                    let n = BARS.len() as f32;
                    [
                        (opaque(*c), Frac(i as f32 / n)),
                        (opaque(*c), Frac((i + 1) as f32 / n)),
                    ]
                })
                .collect::<Vec<_>>(),
        )],
        Generator::Noise { colour, .. } => vec![Layer::new(
            Shape::Linear(125.0),
            &[
                (opaque([20, 22, 26]), Frac(0.0)),
                (opaque(hex(colour)), Frac(1.0)),
            ],
        )],
        Generator::Graph { patch, .. } => graph(patch),
        // A centred typography icon, independent of the block's text colour.
        Generator::Text { .. } => lit(
            "#dce2e5",
            vec![
                [56.0, 23.0, 48.0, 5.0],
                [56.0, 28.0, 5.0, 8.0],
                [99.0, 28.0, 5.0, 8.0],
                [77.0, 28.0, 6.0, 35.0],
                [68.0, 63.0, 24.0, 5.0],
            ],
        ),
        Generator::Outline { colour, .. } => lit(
            colour,
            vec![
                [30.0, 18.0, 100.0, 5.0],
                [30.0, 67.0, 100.0, 5.0],
                [30.0, 18.0, 5.0, 54.0],
                [125.0, 18.0, 5.0, 54.0],
            ],
        ),
        // A row of four, the second lit.
        Generator::Chaser { colour, .. } => {
            let at = |i: f32| [14.0 + i * 36.0, 28.0, 28.0, 34.0];
            vec![
                Layer::blocks([0.0, 2.0, 3.0].map(at).to_vec(), [0x2a, 0x30, 0x36]),
                Layer::blocks(vec![at(1.0)], hex(colour)),
            ]
        }
        Generator::Spectrum { from, to, .. } => {
            let heights = [22.0f32, 40.0, 58.0, 46.0, 30.0, 36.0, 20.0, 12.0];
            let bar = |i: usize, foot: f32, top: f32| {
                [18.0 + i as f32 * 16.0, 76.0 - top, 11.0, top - foot]
            };
            let (low, high): (Vec<_>, Vec<_>) = heights
                .iter()
                .enumerate()
                .map(|(i, &h)| (bar(i, 0.0, h.min(28.0)), bar(i, 28.0, h.max(28.0))))
                .unzip();
            vec![Layer::blocks(low, hex(from)), Layer::blocks(high, hex(to))]
        }
        Generator::Waveform { colour, .. } => lit(
            colour,
            (0..64)
                .map(|i| {
                    let along = i as f32 / 63.0;
                    let swell = (along * std::f32::consts::PI).sin();
                    let y = 45.0 - (along * 22.0).sin() * swell * 26.0;
                    [16.0 + i as f32 * 2.0, y - 3.0, 2.0, 6.0]
                })
                .collect(),
        ),
        // A handful of them, here and there.
        Generator::Particles { from, to, .. } => {
            let dots = |odd: usize| {
                (0..24)
                    .filter(|i| i % 2 == odd)
                    .map(|i| {
                        let side = [3.0, 5.0, 8.0][i % 3];
                        [
                            (i * 61 % 140) as f32 + 8.0,
                            (i * 31 % 74) as f32 + 5.0,
                            side,
                            side,
                        ]
                    })
                    .collect::<Vec<_>>()
            };
            vec![
                Layer::blocks(dots(0), hex(from)),
                Layer::blocks(dots(1), hex(to)),
            ]
        }
        // A camera: its body and lens.
        Generator::LiveInput { .. } => {
            let grey = "#8a929a";
            let mut body = lit(
                grey,
                vec![
                    [46.0, 28.0, 68.0, 4.0],
                    [46.0, 64.0, 68.0, 4.0],
                    [46.0, 28.0, 4.0, 40.0],
                    [110.0, 28.0, 4.0, 40.0],
                ],
            );
            body.push(layer(
                Shape::Radial(80.0 / SPACE.0, 48.0 / SPACE.1, Reach::Radius(13.0)),
                &[
                    ("", Px(0.0)),
                    ("", Px(9.0)),
                    (grey, Px(9.0)),
                    (grey, Px(13.0)),
                    ("", Px(13.0)),
                ],
            ));
            body
        }
    };
    Swatch { layers }
}

impl Swatch {
    /// The sketch as `w` x `h` RGBA pixels.
    pub fn pixels(&self, w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (
                    (x as f32 + 0.5) * SPACE.0 / w as f32,
                    (y as f32 + 0.5) * SPACE.1 / h as f32,
                );
                let mut colour = GROUND.map(|c| f32::from(c) / 255.0);
                for layer in &self.layers {
                    let over = layer.at(px, py);
                    for (c, o) in colour.iter_mut().zip(over) {
                        *c = o + *c * (1.0 - over[3]);
                    }
                }
                out.extend(colour.map(|c| (c * 255.0 + 0.5) as u8));
                out.push(255);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    }

    fn graph_of(patch: &str) -> Swatch {
        swatch(&Generator::Graph {
            patch: patch.into(),
            values: Default::default(),
        })
    }

    fn from_json(json: &str) -> Swatch {
        swatch(&serde_json::from_str(json).expect("a generator"))
    }

    #[test]
    fn a_swatch_should_run_from_its_first_colour_to_its_last() {
        let gradient = swatch(&Generator::Gradient {
            from: "#000000".into(),
            to: "#ffffff".into(),
            angle: 0.0,
        });
        // 0 degrees of the backend is left to right, which the swatch says as 90.
        let pixels = gradient.pixels(8, 2);
        assert!(pixels[0] < 40, "the left is dark");
        assert!(pixels[7 * 4] > 215, "the right is light");
        let bars = swatch(&Generator::Bars).pixels(14, 1);
        assert_eq!(&bars[..3], &[255, 255, 255]);
        assert_eq!(&bars[13 * 4..13 * 4 + 3], &[0, 0, 255]);
    }

    #[test]
    fn every_bundled_graph_should_sketch_more_than_the_dark_tint() {
        for patch in [
            "builtin/line-weave",
            "builtin/chromatic-drift",
            "builtin/radial-rings",
            "builtin/tilted-checkerboard",
            "builtin/line-landscape",
            "builtin/crossing-waves",
            "builtin/spiral-bloom",
            "builtin/pulse-tunnel",
            "builtin/geometric-tiles",
            "builtin/noise-field",
            "builtin/voronoi-cells",
            "builtin/kaleido-bloom",
            "builtin/glow-rings",
            "builtin/feedback-tunnel",
            "builtin/shader-plasma",
        ] {
            let pixels = graph_of(patch).pixels(160, 90);
            let bright = pixels
                .chunks(4)
                .filter(|p| p[0].max(p[1]).max(p[2]) > 120)
                .count();
            assert!(
                bright > 200,
                "{patch} has some light in it, not {bright} pixels"
            );
        }
    }

    #[test]
    fn a_checkerboard_should_alternate_its_two_colours() {
        let pixels = graph_of("builtin/tilted-checkerboard").pixels(160, 90);
        let colours: std::collections::HashSet<[u8; 3]> =
            (0..160).map(|x| at(&pixels, 160, x, 45)).collect();
        assert!(colours.contains(&[0x47, 0x0a, 0x21]) && colours.contains(&[0xff, 0xad, 0x66]));
    }

    #[test]
    fn a_text_block_should_show_a_centred_typography_icon() {
        let pixels = from_json(r##"{"kind": "text", "colour": "#ff8000"}"##).pixels(160, 90);
        let black = from_json(r##"{"kind": "text", "colour": "#000000"}"##).pixels(160, 90);
        let ink = [0xdc, 0xe2, 0xe5];
        assert_eq!(
            pixels, black,
            "the placeholder stays visible for any text colour"
        );
        assert_eq!(at(&pixels, 160, 1, 1), GROUND);
        assert_eq!(at(&pixels, 160, 65, 25), ink);
        assert_eq!(at(&pixels, 160, 80, 45), ink);
        assert_eq!(at(&pixels, 160, 80, 65), ink);
        assert_eq!(at(&pixels, 160, 65, 45), GROUND);
    }

    #[test]
    fn a_chaser_should_light_only_its_second_step() {
        let pixels = from_json(r##"{"kind": "chaser", "colour": "#00ff00"}"##).pixels(160, 90);
        assert_eq!(at(&pixels, 160, 60, 40), [0, 255, 0]);
        assert_eq!(at(&pixels, 160, 20, 40), [0x2a, 0x30, 0x36]);
    }
}
