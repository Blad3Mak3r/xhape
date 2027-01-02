//! The pictures of the generators that follow the sound: the spectrum, the waveform and the
//! particles. Each is a pure function of the sound and the time, over a clear background. Here is only what to draw,
//! which the GPU does ([`xhape_core::shapes`]).

use std::f32::consts::{PI, TAU};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use xhape_core::shapes::{Dot, Mark, Paint, Shapes, Spot, What, between};
use xhape_project::generator::{
    Generator, PARTICLE_PULSE, ParticleFlow, SpectrumStyle, WaveformStyle, rgb,
};
use xhape_project::vj_modulation::Sound;

use super::{Moment, canvas_size, drawing};
use crate::decode::{Drawing, Frame};

/// The most pixels all the particles together may touch before their picture is made smaller: big soft particles
/// lose nothing when stretched, and a small GPU takes some milliseconds to draw this many.
const PARTICLE_PIXELS: f32 = 32_000_000.0;

/// Tells `hash` what the picture of `generator` depends on besides its settings: the same for the
/// same picture, so silence is drawn once.
pub(super) fn hash(generator: &Generator, moment: Moment<'_>, hash: &mut impl Hasher) {
    let sound = moment.sound;
    moment.size.hash(hash);
    match generator {
        Generator::Spectrum { .. } => {
            for level in sound.spectrum {
                ((level * 1024.0) as u16).hash(hash);
            }
        }
        Generator::Waveform { .. } => {
            for point in sound.wave {
                ((point * 1024.0) as i16).hash(hash);
            }
        }
        Generator::Particles {
            speed, band, push, ..
        } => {
            ((travel(*speed, *push, sound.travel[*band as usize], moment) * 4096.0) as i64)
                .hash(hash);
            ((sound.levels[*band as usize] * 256.0) as u16).hash(hash);
        }
        _ => {}
    }
}

/// The picture of `generator` for `index`.
pub(super) fn picture(generator: &Generator, index: u64, moment: Moment<'_>) -> Frame {
    let colour = |hex: &str| rgb(hex).unwrap_or([255, 255, 255]);
    let size = canvas_size(moment.size);
    let scale = size.0 as f32 / moment.size.0.max(1) as f32;
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (size, what) = match *generator {
        Generator::Spectrum {
            ref from,
            ref to,
            style,
            bars,
            gap,
            line_width,
            gain,
            mirror,
        } => {
            let levels = levels(moment.sound, bars as usize, gain);
            let colours = [colour(from), colour(to)];
            // How far up a level of 1 goes, and where 0 is.
            let (base, tall) = if mirror { (h / 2.0, h / 2.0) } else { (h, h) };
            let upwards = Paint {
                colours,
                middle: (0.0, base),
                axes: (0.0, 1.0),
                inner: 0.0,
                reach: tall,
            };
            let what = match style {
                SpectrumStyle::Bars => {
                    let room = w / levels.len() as f32;
                    let bar = |(at, level): (usize, &f32)| {
                        let x = at as f32 * room + room * gap / 2.0;
                        let up = level * tall;
                        let down = if mirror { up } else { 0.0 };
                        Mark::Block([x, base - up, x + room * (1.0 - gap), base + down])
                    };
                    What::Marks(levels.iter().enumerate().map(bar).collect(), upwards)
                }
                SpectrumStyle::Line => {
                    let last = (levels.len() - 1) as f32;
                    let half = line_width * scale / 2.0;
                    let sides: &[f32] = if mirror { &[-1.0, 1.0] } else { &[-1.0] };
                    let marks = sides.iter().flat_map(|side| {
                        // Kept whole at both ends of its reach.
                        let points: Vec<_> = levels
                            .iter()
                            .enumerate()
                            .map(|(at, level)| {
                                let y = base + side * level * tall;
                                (at as f32 / last * w, y.clamp(half, (h - half).max(half)))
                            })
                            .collect();
                        path(&points, half)
                    });
                    What::Marks(marks.collect(), upwards)
                }
                SpectrumStyle::Radial => {
                    let (inner, reach) = (0.2 * w.min(h), 0.28 * w.min(h));
                    let count = levels.len() * if mirror { 2 } else { 1 };
                    let half = (PI * inner / count as f32 * (1.0 - gap)).max(0.5);
                    let bar = |at: usize| {
                        let level = levels[if mirror { at.min(count - 1 - at) } else { at }];
                        // Clockwise from the top.
                        let (sin, cos) = ((at as f32 + 0.5) / count as f32 * TAU).sin_cos();
                        let point = |r: f32| (w / 2.0 + sin * r, h / 2.0 - cos * r);
                        Mark::Line {
                            ends: [point(inner), point(inner + level * reach)],
                            half,
                        }
                    };
                    let outwards = Paint {
                        colours,
                        middle: (w / 2.0, h / 2.0),
                        axes: (1.0, 1.0),
                        inner,
                        reach,
                    };
                    What::Marks((0..count).map(bar).collect(), outwards)
                }
            };
            (size, what)
        }
        Generator::Waveform {
            colour: ref c,
            style,
            line_width,
            gain,
        } => {
            let wave = moment.sound.wave;
            let half = line_width * scale / 2.0;
            let points: Vec<_> = match style {
                WaveformStyle::Line => wave
                    .iter()
                    .enumerate()
                    .map(|(at, v)| {
                        let y = h / 2.0 - (v * gain).clamp(-1.0, 1.0) * (h / 2.0 - half).max(0.0);
                        (at as f32 / (wave.len() - 1) as f32 * w, y)
                    })
                    .collect(),
                WaveformStyle::Circle => {
                    // The last eighth leans towards the start, so the circle closes.
                    let lean = wave.len() / 8;
                    (0..=wave.len())
                        .map(|at| {
                            let v = wave[at % wave.len()];
                            let close = (at + lean).saturating_sub(wave.len()) as f32 / lean as f32;
                            let v = v + (wave[0] - v) * close;
                            let r = (0.3 + (v * gain).clamp(-1.0, 1.0) * 0.18) * w.min(h);
                            let (sin, cos) = (at as f32 / wave.len() as f32 * TAU).sin_cos();
                            (w / 2.0 + sin * r, h / 2.0 - cos * r)
                        })
                        .collect()
                }
            };
            let even = Paint {
                colours: [colour(c); 2],
                middle: (0.0, 0.0),
                axes: (0.0, 0.0),
                inner: 0.0,
                reach: 1.0,
            };
            (size, What::Marks(path(&points, half), even))
        }
        Generator::Particles {
            ref from,
            ref to,
            count,
            particle_size,
            softness,
            flow,
            speed,
            band,
            push,
            pulse,
        } => {
            let most = particle_size * h * (1.0 + PARTICLE_PULSE);
            // By halves, so that a size or a count that moves hardly ever makes another texture.
            let mut smaller = 1;
            while count * (most / smaller as f32).powi(2) > PARTICLE_PIXELS {
                smaller *= 2;
            }
            let size = ((size.0 / smaller).max(1), (size.1 / smaller).max(1));
            let swarm = Swarm {
                count: count as u64,
                radius: particle_size / 2.0 * (1.0 + pulse * moment.sound.levels[band as usize]),
                softness,
                flow,
                travel: travel(speed, push, moment.sound.travel[band as usize], moment),
                colours: [colour(from), colour(to)],
            };
            (size, What::Dots(swarm.dots(size)))
        }
        _ => unreachable!("only the generators that hear are drawn here"),
    };
    drawing(
        Drawing::Shapes(Arc::new(Shapes { size, what })),
        size,
        index,
    )
}

/// The line through `points`, `half` to each side.
fn path(points: &[Spot], half: f32) -> Vec<Mark> {
    let lines = points.windows(2).map(|pair| Mark::Line {
        ends: [pair[0], pair[1]],
        half,
    });
    lines.collect()
}

/// How many times particles have gone across before the launch, so that going backwards never comes to a time before
/// the first: enough for years.
const CROSSED: f64 = 4_294_967_296.0;

/// How far particles have gone since the launch, in compositions: by themselves, and with the sound.
fn travel(speed: f32, push: f32, heard: f64, moment: Moment<'_>) -> f64 {
    let seconds = moment.flowed.unwrap_or(moment.elapsed.as_secs_f64());
    seconds * f64::from(speed) + heard * f64::from(push)
}

/// The spectrum in `bars` levels, each the loudest of the points it covers, times `gain`.
fn levels(sound: &Sound, bars: usize, gain: f32) -> Vec<f32> {
    let points = &sound.spectrum;
    let bars = bars.clamp(2, points.len());
    (0..bars)
        .map(|at| {
            let covered = at * points.len() / bars..(at + 1) * points.len() / bars;
            let loudest = points[covered].iter().copied().fold(0.0, f32::max);
            (loudest * gain).clamp(0.0, 1.0)
        })
        .collect()
}

/// Four numbers from 0 to 1 made from `a` and `b`, the same each time.
fn random(a: u64, b: u64) -> [f32; 4] {
    let mut z = (a << 32 ^ b).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    std::array::from_fn(|i| f32::from((z >> (16 * i)) as u16) / 65536.0)
}

/// The particles at one moment, in fractions of the picture's height.
struct Swarm {
    count: u64,
    radius: f32,
    softness: f32,
    flow: ParticleFlow,
    /// How far they have gone, in compositions.
    travel: f64,
    colours: [[u8; 3]; 2],
}

impl Swarm {
    /// Where particle `id` is in a picture `wide` times as wide as high, how big and how solid it is.
    fn particle(&self, id: u64, wide: f32) -> (f32, f32, f32, f32) {
        // What it keeps for its whole life: the far ones are smaller and slower.
        let [depth, start, turn, other] = random(id, u64::MAX);
        let near = 0.4 + 0.6 * depth;
        let gone = self.travel * f64::from(near) + f64::from(start) + CROSSED;
        let radius = self.radius * near;
        if self.flow == ParticleFlow::Drift {
            // Two slow waves whose paces do not match, so it hardly ever takes the same way twice.
            let wave = |pace: f64, from: f32| {
                let turns = (self.travel * f64::from(near) * pace + f64::from(from)).fract();
                0.5 + 0.5 * (turns as f32 * TAU).sin()
            };
            let x = wave(0.31 + 0.2 * f64::from(other), start);
            let y = wave(0.27 + 0.2 * f64::from(depth), turn);
            return (x * wide, y, radius, 1.0);
        }
        // Each time it goes across, it does so somewhere else.
        let along = gone.fract() as f32;
        let [side, ..] = random(id, gone as u64);
        // From just outside one edge to just outside the other.
        let across = |length: f32| along * (length + 2.0 * radius) - radius;
        let round = |along: f32| {
            let (sin, cos) = (side * TAU).sin_cos();
            let r = along * along * (wide.hypot(1.0) / 2.0 + radius);
            // It comes out of the middle small and faint.
            let grown = radius * (0.3 + 0.7 * along);
            (
                wide / 2.0 + cos * r,
                0.5 + sin * r,
                grown,
                (along * 8.0).min(1.0),
            )
        };
        match self.flow {
            ParticleFlow::Up => (side * wide, 1.0 - across(1.0), radius, 1.0),
            ParticleFlow::Down => (side * wide, across(1.0), radius, 1.0),
            ParticleFlow::Left => (wide - across(wide), side, radius, 1.0),
            ParticleFlow::Right => (across(wide), side, radius, 1.0),
            ParticleFlow::In => round(1.0 - along),
            ParticleFlow::Out | ParticleFlow::Drift => round(along),
        }
    }

    /// The particles in a picture of `width` x `height` pixels.
    fn dots(&self, (width, height): (u32, u32)) -> Vec<Dot> {
        let tall = height as f32;
        let dot = |id| {
            let (x, y, radius, strong) = self.particle(id, width as f32 / tall);
            let radius = (radius * tall).max(0.5);
            let [tone, ..] = random(id, u64::MAX - 1);
            Dot {
                middle: (x * tall, y * tall),
                radius,
                edge: radius * self.softness + 1.0,
                strong,
                colour: between(self.colours, tone),
            }
        };
        (0..self.count).map(dot).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::{index, picture};
    use super::*;

    const SIZE: (u32, u32) = (320, 180);

    fn generator(json: serde_json::Value) -> Generator {
        serde_json::from_value(json).unwrap()
    }

    fn at(sound: &Sound, millis: u64) -> Moment<'_> {
        Moment {
            elapsed: Duration::from_millis(millis),
            flowed: None,
            length: Duration::ZERO,
            beats: 0.0,
            size: SIZE,
            outlines: &[],
            sound,
            clocks: Default::default(),
        }
    }

    fn drawn(generator: &Generator, moment: Moment<'_>) -> Frame {
        picture(generator, index(generator, moment).unwrap(), moment)
    }

    fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
        frame.rgba().as_chunks::<4>().0[(y * frame.width + x) as usize]
    }

    fn lit(frame: &Frame) -> usize {
        let rgba = frame.rgba();
        rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count()
    }

    /// A sound whose low half is at `low` and whose high half is silent.
    fn low(low: f32) -> Sound {
        let mut sound = Sound::default();
        sound.spectrum[..64].fill(low);
        sound
    }

    #[test]
    fn a_spectrum_should_raise_the_bars_of_what_sounds() {
        let bars = generator(serde_json::json!({
            "kind": "spectrum", "bars": 4, "gap": 0, "from": "#0000ff", "to": "#ff0000",
        }));
        let sound = low(0.5);
        let frame = drawn(&bars, at(&sound, 0));
        assert_eq!((frame.width, frame.height), SIZE);
        assert_eq!(pixel(&frame, 80, 80)[3], 0, "above a half");
        let [r, _, b, a] = pixel(&frame, 80, 175);
        assert!(
            a == 255 && b > 240 && r < 15,
            "the first colour at the foot"
        );
        assert_eq!(pixel(&frame, 240, 175)[3], 0, "the high half is silent");

        let mirrored = generator(serde_json::json!({
            "kind": "spectrum", "bars": 4, "gap": 0, "mirror": true,
        }));
        let frame = drawn(&mirrored, at(&sound, 0));
        assert_eq!(pixel(&frame, 80, 50)[3], 255);
        assert_eq!(pixel(&frame, 80, 130)[3], 255);
        assert_eq!(pixel(&frame, 80, 175)[3], 0);
    }

    #[test]
    fn a_radial_spectrum_should_grow_out_of_its_circle() {
        let radial = |mirror: bool| {
            generator(serde_json::json!({
                "kind": "spectrum", "style": "radial", "gap": 0, "mirror": mirror,
            }))
        };
        let sound = low(1.0);
        // An eighth of the way round, and seven.
        let (right, left) = ((160 + 30, 90 - 30), (159 - 30, 90 - 30));
        let frame = drawn(&radial(false), at(&sound, 0));
        assert!(pixel(&frame, right.0, right.1)[3] > 150);
        assert_eq!(pixel(&frame, left.0, left.1)[3], 0);
        assert_eq!(pixel(&frame, 160, 90)[3], 0, "the middle is clear");
        let frame = drawn(&radial(true), at(&sound, 0));
        assert!(pixel(&frame, right.0, right.1)[3] > 150);
        assert!(pixel(&frame, left.0, left.1)[3] > 150);
    }

    #[test]
    fn a_waveform_should_follow_the_wave() {
        let line = generator(serde_json::json!({ "kind": "waveform", "lineWidth": 6 }));
        let quiet = Sound::default();
        let frame = drawn(&line, at(&quiet, 0));
        assert_eq!(pixel(&frame, 160, 90)[3], 255, "flat in silence");
        assert_eq!(pixel(&frame, 160, 40)[3], 0);
        let mut sound = Sound::default();
        sound.wave.fill(0.5);
        let frame = drawn(&line, at(&sound, 0));
        assert_eq!(pixel(&frame, 160, 90)[3], 0);
        assert_eq!(pixel(&frame, 160, 46)[3], 255, "up is positive");
        let circle =
            generator(serde_json::json!({ "kind": "waveform", "style": "circle", "lineWidth": 6 }));
        let frame = drawn(&circle, at(&quiet, 0));
        assert_eq!(pixel(&frame, 160 + 54, 90)[3], 255);
        assert_eq!(pixel(&frame, 160, 90)[3], 0);
    }

    #[test]
    fn silence_should_be_drawn_once_and_a_sound_anew() {
        let (quiet, loud) = (Sound::default(), low(0.7));
        for json in [
            serde_json::json!({ "kind": "spectrum" }),
            serde_json::json!({ "kind": "waveform" }),
            serde_json::json!({ "kind": "particles", "speed": 0 }),
        ] {
            let generator = generator(json);
            assert_eq!(
                index(&generator, at(&quiet, 0)),
                index(&generator, at(&quiet, 900)),
                "{generator:?}"
            );
        }
        let spectrum = generator(serde_json::json!({ "kind": "spectrum" }));
        assert_ne!(
            index(&spectrum, at(&quiet, 0)),
            index(&spectrum, at(&loud, 0))
        );
    }

    #[test]
    fn particles_should_move_with_time_and_the_sound_and_grow_with_it() {
        let particles = generator(serde_json::json!({ "kind": "particles", "band": "low" }));
        let quiet = Sound::default();
        let still = drawn(&particles, at(&quiet, 0));
        assert!(lit(&still) > 100);
        assert_eq!(still.drawing, drawn(&particles, at(&quiet, 0)).drawing);
        assert_ne!(still.drawing, drawn(&particles, at(&quiet, 500)).drawing);
        let mut heard = Sound::default();
        heard.travel[0] = 0.5;
        assert_ne!(still.drawing, drawn(&particles, at(&heard, 0)).drawing);
        let mut loud = Sound::default();
        loud.levels[0] = 1.0;
        assert!(lit(&drawn(&particles, at(&loud, 0))) > 2 * lit(&still));
        let mut other = Sound::default();
        other.levels[1] = 1.0;
        assert_eq!(still.drawing, drawn(&particles, at(&other, 0)).drawing);
    }

    #[test]
    fn particles_should_go_back_the_way_they_came_and_on_from_before_the_launch() {
        let particles = generator(serde_json::json!({ "kind": "particles" }));
        let quiet = Sound::default();
        let gone = |seconds| {
            let moment = Moment {
                flowed: Some(seconds),
                ..at(&quiet, 0)
            };
            drawn(&particles, moment)
        };
        assert_eq!(
            gone(2.0).drawing,
            drawn(&particles, at(&quiet, 2_000)).drawing
        );
        assert_ne!(gone(-2.0).drawing, gone(0.0).drawing);
        assert!(lit(&gone(-1000.0)) > 100);
        // Across the launch they move as little as at any other time.
        let swarm = |travel| Swarm {
            count: 1,
            radius: 0.01,
            softness: 0.0,
            flow: ParticleFlow::Up,
            travel,
            colours: [[0; 3]; 2],
        };
        let (before, after) = (
            swarm(-0.001).particle(3, 1.8),
            swarm(0.001).particle(3, 1.8),
        );
        assert_eq!(before.0, after.0);
        assert!((0.0..0.01).contains(&(before.1 - after.1)));
    }

    #[test]
    fn particles_should_go_where_their_flow_says() {
        let swarm = |flow, travel| Swarm {
            count: 1,
            radius: 0.01,
            softness: 0.0,
            flow,
            travel,
            colours: [[0; 3]; 2],
        };
        let moved = |flow| {
            // One that does not start its way again meanwhile.
            let id = (0..100)
                .find(|id| (0.2..0.5).contains(&random(*id, u64::MAX)[1]))
                .unwrap();
            let a = swarm(flow, 0.0).particle(id, 1.8);
            let b = swarm(flow, 0.2).particle(id, 1.8);
            let from_middle = |p: (f32, f32, f32, f32)| (p.0 - 0.9).hypot(p.1 - 0.5);
            (b.0 - a.0, b.1 - a.1, from_middle(b) - from_middle(a))
        };
        assert!(moved(ParticleFlow::Up).1 < 0.0);
        assert!(moved(ParticleFlow::Down).1 > 0.0);
        assert!(moved(ParticleFlow::Left).0 < 0.0);
        assert!(moved(ParticleFlow::Right).0 > 0.0);
        assert!(moved(ParticleFlow::Out).2 > 0.0);
        assert!(moved(ParticleFlow::In).2 < 0.0);
    }

    #[test]
    fn many_big_particles_should_be_drawn_smaller() {
        let sound = Sound::default();
        let most = generator(serde_json::json!({
            "kind": "particles", "count": 1000, "particleSize": 0.1,
        }));
        let moment = Moment {
            size: (3840, 2160),
            ..at(&sound, 0)
        };
        assert_eq!(drawn(&most, moment).width, 960);
        let few = generator(serde_json::json!({ "kind": "particles" }));
        assert_eq!(drawn(&few, moment).width, 3840);
    }

    /// How long each picture takes to make: `cargo test --release -p xhape-video sound_costs --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn sound_costs() {
        let mut sound = low(0.8);
        for (at, v) in sound.wave.iter_mut().enumerate() {
            *v = (at as f32 / 10.0).sin();
        }
        sound.levels = [1.0; 10];
        for json in [
            serde_json::json!({ "kind": "spectrum" }),
            serde_json::json!({ "kind": "spectrum", "style": "line" }),
            serde_json::json!({ "kind": "spectrum", "style": "radial", "bars": 128 }),
            serde_json::json!({ "kind": "waveform" }),
            serde_json::json!({ "kind": "waveform", "style": "circle" }),
            serde_json::json!({ "kind": "particles" }),
            serde_json::json!({ "kind": "particles", "count": 1000, "pulse": 2 }),
            serde_json::json!({ "kind": "particles", "count": 1000, "particleSize": 0.1, "pulse": 2 }),
        ] {
            let generator = generator(json.clone());
            let moment = Moment {
                size: (1920, 1080),
                ..at(&sound, 700)
            };
            let start = std::time::Instant::now();
            for _ in 0..50 {
                std::hint::black_box(drawn(&generator, moment));
            }
            println!("{:?} {json}", start.elapsed() / 50);
        }
    }
}
