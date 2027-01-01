//! The pictures of the generators that follow the sound: the spectrum, the waveform and the
//! particles. Each is a pure function of the sound and the time, over a clear background.

use std::f32::consts::{PI, TAU};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use xhape_project::generator::{
    Generator, PARTICLE_PULSE, ParticleFlow, SpectrumStyle, WaveformStyle, rgb,
};
use xhape_project::vj_modulation::Sound;

use super::{Moment, picture_size};
use crate::decode::Frame;

/// The most pixels all the particles together may touch before their picture is made smaller, and
/// the narrowest it is made: big soft particles lose nothing when stretched.
const PARTICLE_PIXELS: f32 = 800_000.0;
const PARTICLE_WIDTH: f32 = 240.0;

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
    let size = picture_size(moment.size);
    let scale = size.0 as f32 / moment.size.0.max(1) as f32;
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (size, rgba) = match *generator {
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
            let between = Between(colour(from), colour(to));
            let mut mask = Mask::new(size);
            let rgba = match style {
                SpectrumStyle::Bars | SpectrumStyle::Line => {
                    // How far up a level of 1 goes, and where 0 is.
                    let (base, tall) = if mirror { (h / 2.0, h / 2.0) } else { (h, h) };
                    if style == SpectrumStyle::Bars {
                        let room = w / levels.len() as f32;
                        for (at, level) in levels.iter().enumerate() {
                            let x = at as f32 * room + room * gap / 2.0;
                            let up = level * tall;
                            let down = if mirror { up } else { 0.0 };
                            mask.block(x..x + room * (1.0 - gap), base - up..base + down);
                        }
                    } else {
                        let last = (levels.len() - 1) as f32;
                        let half = line_width * scale / 2.0;
                        let sides: &[f32] = if mirror { &[-1.0, 1.0] } else { &[-1.0] };
                        for side in sides {
                            // Kept whole at both ends of its reach.
                            let points: Vec<_> = levels
                                .iter()
                                .enumerate()
                                .map(|(at, level)| {
                                    let y = base + side * level * tall;
                                    (at as f32 / last * w, y.clamp(half, (h - half).max(half)))
                                })
                                .collect();
                            mask.path(&points, half);
                        }
                    }
                    mask.paint(&between, |_, y| (base - y).abs() / tall)
                }
                SpectrumStyle::Radial => {
                    let (inner, reach) = (0.2 * w.min(h), 0.28 * w.min(h));
                    let count = levels.len() * if mirror { 2 } else { 1 };
                    let half = (PI * inner / count as f32 * (1.0 - gap)).max(0.5);
                    for at in 0..count {
                        let level = levels[if mirror { at.min(count - 1 - at) } else { at }];
                        // Clockwise from the top.
                        let (sin, cos) = ((at as f32 + 0.5) / count as f32 * TAU).sin_cos();
                        let point = |r: f32| (w / 2.0 + sin * r, h / 2.0 - cos * r);
                        mask.stroke(point(inner), point(inner + level * reach), half);
                    }
                    mask.paint(&between, |x, y| {
                        (distance(x - w / 2.0, y - h / 2.0) - inner) / reach
                    })
                }
            };
            (size, rgba)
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
            let mut mask = Mask::new(size);
            mask.path(&points, half);
            let line = colour(c);
            (size, mask.paint(&Between(line, line), |_, _| 0.0))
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
            let smaller = (PARTICLE_PIXELS / (count * most * most)).sqrt();
            let width = (w * smaller.min(1.0)).max(PARTICLE_WIDTH.min(w));
            let size = (width as u32, ((h * width / w) as u32).max(1));
            let swarm = Swarm {
                count: count as u64,
                radius: particle_size / 2.0 * (1.0 + pulse * moment.sound.levels[band as usize]),
                softness,
                flow,
                travel: travel(speed, push, moment.sound.travel[band as usize], moment),
                colours: Between(colour(from), colour(to)),
            };
            (size, swarm.draw(size))
        }
        _ => unreachable!("only the generators that hear are drawn here"),
    };
    Frame {
        texture: None,
        shared: None,
        drawing: None,
        index,
        width: size.0,
        height: size.1,
        rgba,
        alpha: true,
    }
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

/// A colour between two.
struct Between([u8; 3], [u8; 3]);

impl Between {
    fn at(&self, along: f32) -> [u8; 3] {
        let along = along.clamp(0.0, 1.0);
        std::array::from_fn(|i| {
            let (a, b) = (f32::from(self.0[i]), f32::from(self.1[i]));
            (a + (b - a) * along).round() as u8
        })
    }
}

/// The pixels, of `max`, that `from..to` touches.
fn pixels(from: f32, to: f32, max: u32) -> Range<u32> {
    let clamp = |v: f32| v.clamp(0.0, max as f32) as u32;
    clamp(from.floor())..clamp(to.ceil())
}

/// The share `cover` of a pixel as its alpha.
fn solid(cover: f32) -> u8 {
    // Not `round`, a call for every pixel on processors without its instruction.
    (cover.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// How far `(x, y)` is from the origin; `hypot` guards against numbers no picture has, slowly.
fn distance(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// How solid each pixel of a picture is. Where shapes overlap, the more solid shows.
struct Mask {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

impl Mask {
    fn new((width, height): (u32, u32)) -> Self {
        Self {
            width,
            height,
            alpha: vec![0; width as usize * height as usize],
        }
    }

    fn put(&mut self, x: u32, y: u32, cover: f32) {
        let at = &mut self.alpha[y as usize * self.width as usize + x as usize];
        *at = (*at).max(solid(cover));
    }

    /// An upright rectangle, its edges smooth, over what is there.
    fn block(&mut self, across: Range<f32>, down: Range<f32>) {
        // How much of the pixel from `at` lies inside.
        let cover = |at: u32, r: &Range<f32>| {
            ((at as f32 + 1.0).min(r.end) - (at as f32).max(r.start)).clamp(0.0, 1.0)
        };
        let columns = pixels(across.start, across.end, self.width);
        for y in pixels(down.start, down.end, self.height) {
            let row = cover(y, &down);
            let start = y as usize * self.width as usize;
            let line = &mut self.alpha[start..start + self.width as usize];
            // Only the first and last columns are cut by an edge.
            line[columns.start as usize..columns.end as usize].fill(solid(row));
            for x in [columns.start, columns.end.saturating_sub(1)] {
                if columns.contains(&x) {
                    line[x as usize] = solid(row * cover(x, &across));
                }
            }
        }
    }

    /// The line through `points`, `half` to each side.
    fn path(&mut self, points: &[(f32, f32)], half: f32) {
        for pair in points.windows(2) {
            self.stroke(pair[0], pair[1], half);
        }
    }

    /// The straight line from `a` to `b`, `half` to each side, with round ends.
    fn stroke(&mut self, a: (f32, f32), b: (f32, f32), half: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let square = dx * dx + dy * dy;
        let out = half + 1.0;
        for y in pixels(a.1.min(b.1) - out, a.1.max(b.1) + out, self.height) {
            let py = y as f32 + 0.5;
            let (mut from, mut to) = (a.0.min(b.0) - out, a.0.max(b.0) + out);
            if dy.abs() > 0.01 {
                // Only the part of the row near the line, which a long slanted one crosses quickly.
                let middle = a.0 + (py - a.1) * dx / dy;
                let reach = out * square.sqrt() / dy.abs();
                from = from.max(middle - reach);
                to = to.min(middle + reach);
            }
            for x in pixels(from, to, self.width) {
                let px = x as f32 + 0.5;
                let along = if square > 0.0 {
                    (((px - a.0) * dx + (py - a.1) * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let away = distance(px - a.0 - along * dx, py - a.1 - along * dy);
                self.put(x, y, half + 0.5 - away);
            }
        }
    }

    /// The picture, each pixel as far `along` from one colour to the other as its place says.
    fn paint(self, colours: &Between, along: impl Fn(f32, f32) -> f32) -> Arc<[u8]> {
        let table: [[u8; 3]; 256] = std::array::from_fn(|at| colours.at(at as f32 / 255.0));
        let width = self.width as usize;
        let mut rgba = clear(self.alpha.len());
        if let Some(rgba) = Arc::get_mut(&mut rgba) {
            let rows = rgba.as_chunks_mut::<4>().0.chunks_exact_mut(width);
            for (y, (row, alphas)) in rows.zip(self.alpha.chunks_exact(width)).enumerate() {
                for (x, (pixel, &alpha)) in row.iter_mut().zip(alphas).enumerate() {
                    if alpha > 0 {
                        let along = along(x as f32 + 0.5, y as f32 + 0.5);
                        let [r, g, b] = table[usize::from(solid(along))];
                        *pixel = [r, g, b, alpha];
                    }
                }
            }
        }
        rgba
    }
}

/// `pixels` clear pixels.
fn clear(pixels: usize) -> Arc<[u8]> {
    std::iter::repeat_n(0, pixels * 4).collect()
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
    colours: Between,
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

    fn draw(&self, (width, height): (u32, u32)) -> Arc<[u8]> {
        let tall = height as f32;
        let mut rgba = clear(width as usize * height as usize);
        let Some(all) = Arc::get_mut(&mut rgba) else {
            return rgba;
        };
        let all = all.as_chunks_mut::<4>().0;
        for id in 0..self.count {
            let (x, y, radius, strong) = self.particle(id, width as f32 / tall);
            let (x, y, radius) = (x * tall, y * tall, (radius * tall).max(0.5));
            let [tone, ..] = random(id, u64::MAX - 1);
            let colour = self.colours.at(tone).map(u32::from);
            // Over how many pixels its edge fades.
            let edge = radius * self.softness + 1.0;
            for py in pixels(y - radius - 1.0, y + radius + 1.0, height) {
                let row = py as usize * width as usize;
                for px in pixels(x - radius - 1.0, x + radius + 1.0, width) {
                    let away = distance(px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                    let cover = ((radius + 0.5 - away) / edge).clamp(0.0, 1.0) * strong;
                    let alpha = u32::from(solid(cover));
                    if alpha == 0 {
                        continue;
                    }
                    // Particles that overlap add up, as lights do, their colours by their weight.
                    let pixel = &mut all[row + px as usize];
                    if pixel[3] == 0 {
                        let [r, g, b] = colour.map(|c| c as u8);
                        *pixel = [r, g, b, alpha as u8];
                        continue;
                    }
                    let under = u32::from(pixel[3]);
                    let sum = under + alpha;
                    for (c, new) in pixel.iter_mut().zip(colour) {
                        *c = ((u32::from(*c) * under + new * alpha) / sum) as u8;
                    }
                    pixel[3] = sum.min(255) as u8;
                }
            }
        }
        rgba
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
        frame.rgba.as_chunks::<4>().0[(y * frame.width + x) as usize]
    }

    fn lit(frame: &Frame) -> usize {
        let pixels = frame.rgba.as_chunks::<4>().0;
        pixels.iter().filter(|p| p[3] > 0).count()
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
        assert_eq!(still.rgba, drawn(&particles, at(&quiet, 0)).rgba);
        assert_ne!(still.rgba, drawn(&particles, at(&quiet, 500)).rgba);
        let mut heard = Sound::default();
        heard.travel[0] = 0.5;
        assert_ne!(still.rgba, drawn(&particles, at(&heard, 0)).rgba);
        let mut loud = Sound::default();
        loud.levels[0] = 1.0;
        assert!(lit(&drawn(&particles, at(&loud, 0))) > 2 * lit(&still));
        let mut other = Sound::default();
        other.levels[1] = 1.0;
        assert_eq!(still.rgba, drawn(&particles, at(&other, 0)).rgba);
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
        assert_eq!(gone(2.0).rgba, drawn(&particles, at(&quiet, 2_000)).rgba);
        assert_ne!(gone(-2.0).rgba, gone(0.0).rgba);
        assert!(lit(&gone(-1000.0)) > 100);
        // Across the launch they move as little as at any other time.
        let swarm = |travel| Swarm {
            count: 1,
            radius: 0.01,
            softness: 0.0,
            flow: ParticleFlow::Up,
            travel,
            colours: Between([0; 3], [0; 3]),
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
            colours: Between([0; 3], [0; 3]),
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
        assert_eq!(drawn(&most, moment).width, 240);
        let few = generator(serde_json::json!({ "kind": "particles" }));
        assert_eq!(drawn(&few, moment).width, 1920);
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
