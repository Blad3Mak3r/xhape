use xhape_project::Speed;

use super::decode::Decoded;

/// Frames each piece is played for before it gives way to the next (32 ms): long enough for a period of the lowest
/// notes, short enough that a beat is not heard twice.
pub const HOP: usize = 1536;
const REACH: isize = 768;
/// The farthest from its place the next piece is looked for.
pub const LEAD: usize = REACH as usize + COARSE;
/// The search compares and moves in steps of this many frames first, then frame by frame around the best.
const COARSE: usize = 8;
const FINE: usize = 4;

/// `decoded` played at `speed` with the pitch it had. It is cut in pieces that overlap, each taken where the wave goes on
/// best from the one before (WSOLA), so nothing beats or phases as when pieces are cut blindly.
pub fn stretched(decoded: &Decoded, speed: Speed) -> Decoded {
    let frames = decoded.frames();
    if speed == Speed::default() || frames == 0 {
        return decoded.clone();
    }
    let input = &decoded.samples;
    let mono: Vec<f32> = input
        .as_chunks::<2>()
        .0
        .iter()
        .map(|frame| f32::from(frame[0]) + f32::from(frame[1]))
        .collect();
    let length = speed.lasts(frames as u64) as usize;
    let mut samples = Vec::with_capacity(length * 2);
    let at = |frame: isize, side: usize| -> f32 {
        usize::try_from(frame)
            .ok()
            .and_then(|frame| input.get(frame * 2 + side))
            .map_or(0.0, |sample| f32::from(*sample))
    };
    // Where the piece that is ending would go on.
    let mut leaving = 0isize;
    let mut entering = 0isize;
    for piece in 0..length.div_ceil(HOP) {
        if piece > 0 {
            let place = ((piece * HOP) as f64 * speed.ratio()).round() as isize;
            entering = best(&mono, leaving, place);
        }
        for frame in 0..HOP.min(length - piece * HOP) {
            let x = frame as f32 / HOP as f32;
            let up = 0.5 - 0.5 * (x * std::f32::consts::PI).cos();
            for side in 0..2 {
                let (from, to) = (
                    at(leaving + frame as isize, side),
                    at(entering + frame as isize, side),
                );
                samples.push((from + (to - from) * up).round() as i16);
            }
        }
        leaving = entering + HOP as isize;
    }
    Decoded {
        samples,
        source_rate: decoded.source_rate,
    }
}

/// Where around `place` (at most [`LEAD`] frames from it) the wave looks most like what follows `leaving`.
pub fn best(mono: &[f32], leaving: isize, place: isize) -> isize {
    // How alike the two are, 1 when they are the same wave.
    let alike = |candidate: isize, step: usize| {
        let (mut both, mut power) = (0.0f32, 1.0f32);
        for frame in (0..HOP as isize).step_by(step) {
            let sample = |from: isize| {
                usize::try_from(from + frame)
                    .ok()
                    .and_then(|at| mono.get(at))
                    .copied()
                    .unwrap_or(0.0)
            };
            let there = sample(candidate);
            both += sample(leaving) * there;
            power += there * there;
        }
        both / power.sqrt()
    };
    let search = |around: isize, reach: isize, move_by: usize, step: usize| {
        // The place itself comes first, so that it stays when nothing is better (in silence).
        let far = (move_by as isize..=reach).step_by(move_by);
        far.flat_map(|by| [around - by, around + by]).fold(
            (around, alike(around, step)),
            |best, candidate| {
                let score = alike(candidate, step);
                if score > best.1 {
                    (candidate, score)
                } else {
                    best
                }
            },
        )
    };
    let (near, _) = search(place, REACH, COARSE, COARSE);
    search(near, COARSE as isize - 1, 1, FINE).0
}

#[cfg(test)]
mod tests {
    use super::super::decode::ENGINE_RATE;
    use super::*;

    fn tone(hertz: f64) -> Decoded {
        let samples = (0..ENGINE_RATE * 2)
            .flat_map(|frame| {
                let at = f64::from(frame) / f64::from(ENGINE_RATE);
                let value = (at * hertz * std::f64::consts::TAU).sin() * 8_000.0;
                [value as i16; 2]
            })
            .collect();
        Decoded {
            samples,
            source_rate: ENGINE_RATE,
        }
    }

    #[test]
    fn a_stretched_tone_should_last_longer_with_its_pitch_and_level() {
        for (hertz, ratio) in [(110.0, 0.8), (440.0, 1.25), (440.0, 0.5), (1000.0, 1.07)] {
            let speed = Speed::near(ratio);
            let out = stretched(&tone(hertz), speed);
            let frames = out.frames();
            assert_eq!(frames as u64, speed.lasts(u64::from(ENGINE_RATE) * 2));
            // Away from the ends, where a piece can reach past the file.
            let left: Vec<i16> = out
                .samples
                .as_chunks::<2>()
                .0
                .iter()
                .map(|frame| frame[0])
                .collect();
            let middle = &left[4_800..frames - 9_600];
            let rises = middle.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            let heard = rises as f64 * f64::from(ENGINE_RATE) / middle.len() as f64;
            assert!((heard / hertz - 1.0).abs() < 0.01, "{heard} for {hertz}");
            let power: f64 = middle.iter().map(|s| f64::from(*s).powi(2)).sum();
            let level = (power / middle.len() as f64).sqrt() / (8_000.0 / 2f64.sqrt());
            assert!((level - 1.0).abs() < 0.05, "{level} at {hertz} x{ratio}");
        }
    }

    #[test]
    fn silence_and_the_speed_it_had_should_change_nothing() {
        let quiet = Decoded {
            samples: vec![0; 20_000],
            source_rate: ENGINE_RATE,
        };
        assert!(
            stretched(&quiet, Speed::near(0.5))
                .samples
                .iter()
                .all(|s| *s == 0)
        );
        let same = tone(440.0);
        assert_eq!(stretched(&same, Speed::default()).samples, same.samples);
    }
}
