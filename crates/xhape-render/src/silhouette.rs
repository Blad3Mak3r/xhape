//! The effects that follow the silhouette of a picture, what is not transparent of it: the people
//! of a live input, a text, a PNG. They need the pixels around or the frames before, so they run in
//! passes of their own, on the machinery of the graphs with filters (`graph_passes.rs`).

use xhape_project::vj_effects::{Effect, EffectKind};

use crate::effects::light;
use crate::graph::{PRELUDE, SIGNAL_VALUES};
use crate::graph_passes::{FILTERS, Plan, Read, Shape, Step, Target};

const SHADER: &str = include_str!("silhouette.wgsl");

/// A silhouette effect with what its shaders read of its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Silhouette {
    pub kind: Kind,
    controls: [f32; 8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Outline,
    Trail,
}

impl Silhouette {
    /// The silhouette effect `effect` is, when it is one that draws.
    pub fn of(effect: &Effect) -> Option<Self> {
        if effect.bypass {
            return None;
        }
        let (kind, colour, rest) = match &effect.kind {
            EffectKind::NeonOutline {
                colour,
                width,
                glow,
                radius,
                picture,
            } => (
                Kind::Outline,
                colour,
                [*width, *glow, *radius, *picture, 0.0],
            ),
            EffectKind::SilhouetteTrail {
                length,
                opacity,
                colour,
                tint,
                zoom,
            } => (Kind::Trail, colour, [*tint, *length, *opacity, *zoom, 0.0]),
            _ => return None,
        };
        let mut controls = [0.0; 8];
        controls[..3].copy_from_slice(&light(colour));
        controls[3..].copy_from_slice(&rest);
        Some(Self { kind, controls })
    }

    /// Puts the settings where the shaders read them.
    pub fn fill(&self, settings: &mut [f32]) {
        settings[SIGNAL_VALUES..][..self.controls.len()].copy_from_slice(&self.controls);
    }
}

impl Kind {
    pub fn plan(self) -> Plan {
        let draw = |made: &str, reads: Vec<Read>, to, input| {
            let pictures: String = (0..reads.len())
                .map(|at| {
                    let binding = crate::graph_passes::FIRST_PICTURE as usize + at;
                    format!("@group(0) @binding({binding}) var t{at}: texture_2d<f32>;\n")
                })
                .collect();
            Step::Draw {
                source: format!(
                    "{PRELUDE}{FILTERS}{SHADER}{pictures}@fragment fn fs(in: Out) -> @location(0) vec4f {{ return {made}; }}"
                ),
                reads,
                to,
                input,
            }
        };
        let texture = Target::Texture;
        match self {
            Self::Outline => Plan {
                steps: vec![
                    draw("shape_image(in.uv)", vec![], texture(0), true),
                    Step::Mips(0),
                    draw(
                        "outline_image(t0, in.uv)",
                        vec![Read::Texture(0)],
                        texture(1),
                        false,
                    ),
                    Step::Mips(1),
                    draw(
                        "neon_image(t0, in.uv)",
                        vec![Read::Texture(1)],
                        Target::Output,
                        true,
                    ),
                ],
                textures: vec![Shape::MIPS; 2],
                histories: 0,
                media: Vec::new(),
            },
            Self::Trail => Plan {
                steps: vec![
                    draw(
                        "trail_image(t0, in.uv)",
                        vec![Read::History(0)],
                        texture(0),
                        true,
                    ),
                    Step::Keep {
                        from: 0,
                        history: 0,
                    },
                    draw(
                        "trailed_image(t0, in.uv)",
                        vec![Read::Texture(0)],
                        Target::Output,
                        true,
                    ),
                ],
                textures: vec![Shape::default()],
                histories: 1,
                media: Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Blend, Effects, GraphEffects, Item, Picture, Pixels, Post, Screen, Time};

    const SIDE: usize = 64;

    fn effect(kind: EffectKind) -> Effect {
        Effect {
            id: "e".into(),
            bypass: false,
            solo: false,
            modulation: Default::default(),
            kind,
        }
    }

    /// A clear picture with a grey block over the columns `from` to `to`, in the middle rows.
    fn block(from: usize, to: usize) -> Vec<u8> {
        (0..SIDE * SIDE)
            .flat_map(|i| {
                let (x, y) = (i % SIDE, i / SIDE);
                let on = (from..to).contains(&x) && (16..48).contains(&y);
                if on { [90, 90, 90, 255] } else { [0; 4] }
            })
            .collect()
    }

    /// The middle row of `pixels` with `stack` at `seconds`, over black, by column.
    fn row(
        screen: &mut Screen,
        tag: u64,
        pixels: &[u8],
        stack: &[Effect],
        seconds: f64,
    ) -> Vec<[u8; 3]> {
        let time = Time {
            seconds,
            beats: 0.0,
        };
        let picture = Picture {
            id: tag,
            width: SIDE as u32,
            height: SIDE as u32,
            pixels: Pixels::Rgba(pixels),
            graph: None,
            graph_effects: GraphEffects::new(stack, None, time),
            projection: None,
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: Blend::Alpha,
            mixer: None,
            effects: Effects::new(stack, time),
            nearest: true,
        };
        let size = (SIDE as u32, SIDE as u32);
        let mut frames = screen.capture(&[Item::Picture(picture)], size, &Post::default(), tag);
        frames.extend(screen.capture_finish());
        assert!(screen.errors().lock().unwrap().is_none());
        let rgba = frames.pop().unwrap().rgba;
        rgba[SIDE / 2 * SIDE * 4..][..SIDE * 4]
            .chunks(4)
            .map(|p| [p[0], p[1], p[2]])
            .collect()
    }

    #[test]
    fn the_shaders_should_validate() {
        for kind in [Kind::Outline, Kind::Trail] {
            for step in kind.plan().steps {
                if let Step::Draw { source, .. } = step {
                    crate::graph::check_wgsl(&source).unwrap();
                }
            }
        }
    }

    #[test]
    fn a_neon_outline_should_light_the_edge_and_leave_the_picture() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: neon outline test skipped");
            return;
        };
        let neon = |glow, picture| {
            [effect(EffectKind::NeonOutline {
                colour: "#00ff00".into(),
                width: 1.0,
                glow,
                radius: 0.5,
                picture,
            })]
        };
        let pixels = block(16, 48);
        let lit = row(&mut screen, 1, &pixels, &neon(1.0, 1.0), 0.0);
        assert!(lit[16][1] > 200, "the edge is lit: {:?}", lit[16]);
        assert!(lit[12][1] > 40, "the glow goes out: {:?}", lit[12]);
        assert!(lit[1][1] < lit[12][1], "and fades: {:?}", lit[1]);
        assert!(lit[32][0].abs_diff(90) <= 6, "the inside stays: {lit:?}");
        let line = row(&mut screen, 2, &pixels, &neon(0.0, 0.0), 0.0);
        assert!(line[16][1] > 200 && line[32] == [0; 3] && line[8] == [0; 3]);
        // A picture with no clear part has no edge.
        let whole = [90, 90, 90, 255].repeat(SIDE * SIDE);
        let plain = row(&mut screen, 3, &whole, &neon(1.0, 1.0), 0.0);
        assert!(plain.iter().all(|p| p[1].abs_diff(90) <= 2), "{plain:?}");
    }

    #[test]
    fn a_silhouette_trail_should_stay_behind_and_run_out() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: silhouette trail test skipped");
            return;
        };
        let trail = [effect(EffectKind::SilhouetteTrail {
            length: 1.0,
            opacity: 1.0,
            colour: "#ff0000".into(),
            tint: 1.0,
            zoom: 1.0,
        })];
        let (left, right) = (block(8, 24), block(40, 56));
        let mut at = |tag, pixels: &[u8], seconds| row(&mut screen, tag, pixels, &trail, seconds);
        assert_eq!(at(1, &left, 0.0)[48], [0; 3]);
        // It moved: red is left where it was, and the picture shows where it is.
        let moved = at(2, &right, 0.2);
        assert!(moved[16][0] > 120 && moved[16][1] == 0, "{:?}", moved[16]);
        assert!(moved[48][1].abs_diff(90) <= 2, "{:?}", moved[48]);
        let later = at(3, &right, 0.4);
        assert!(later[16][0] < moved[16][0], "it fades");
        for tick in 0..5 {
            at(4 + tick, &right, 0.6 + tick as f64 * 0.2);
        }
        assert_eq!(at(10, &right, 1.6)[16], [0; 3], "and runs out");
        // The clip starts again: nothing is left of before.
        at(11, &left, 2.0);
        assert_eq!(at(12, &right, 0.0)[16], [0; 3]);
    }
}
