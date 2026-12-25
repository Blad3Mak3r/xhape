use super::decode::{Decoded, ENGINE_RATE};

/// Samples of a step of the measure (100 ms); a block is four of them, so blocks overlap by three quarters.
const STEP: usize = ENGINE_RATE as usize / 10;
const BLOCK_STEPS: usize = 4;

/// How loud a stretch of sound is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness, as ITU-R BS.1770 measures it.
    pub lufs: f64,
    /// The highest sample, in dB under full scale.
    pub peak_db: f64,
}

/// A second-order filter, direct form 1.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self {
            b,
            a,
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn next(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The K weighting of BS.1770 at 48 kHz, which is the engine's rate: the head, then the high pass.
fn weighting() -> [Biquad; 2] {
    [
        Biquad::new(
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        ),
        Biquad::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
    ]
}

fn to_lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

fn mean(powers: &[f64]) -> f64 {
    powers.iter().sum::<f64>() / powers.len() as f64
}

/// The loudness of the frames `from` to `to` of `decoded`; none when they are silent or too short to measure (under
/// 400 ms).
pub fn loudness(decoded: &Decoded, from: usize, to: usize) -> Option<Loudness> {
    let to = to.min(decoded.frames());
    let samples = decoded.samples.get(from * 2..to * 2)?;
    let peak = samples.iter().map(|s| s.unsigned_abs()).max()?;
    let mut filters = [weighting(), weighting()];
    let steps: Vec<f64> = samples
        .as_chunks::<{ STEP * 2 }>()
        .0
        .iter()
        .map(|step| {
            let mut sum = 0.0;
            for frame in step.as_chunks::<2>().0 {
                for (sample, [head, pass]) in frame.iter().zip(&mut filters) {
                    let y = pass.next(head.next(f64::from(*sample) / 32_768.0));
                    sum += y * y;
                }
            }
            sum / STEP as f64
        })
        .collect();
    let blocks: Vec<f64> = steps.windows(BLOCK_STEPS).map(mean).collect();
    // Silence does not count, nor what is 10 LU under the rest: a quiet intro does not make a song quiet.
    let heard = |floor: f64| -> Vec<f64> {
        let over = |power: &&f64| to_lufs(**power) > floor;
        blocks.iter().filter(over).copied().collect()
    };
    let gate = to_lufs(mean(&heard(-70.0))) - 10.0;
    let lufs = to_lufs(mean(&heard(gate.max(-70.0))));
    lufs.is_finite().then(|| Loudness {
        lufs,
        peak_db: 20.0 * (f64::from(peak) / 32_768.0).log10(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine of 997 Hz on both sides, `amplitude` of full scale, for each length in seconds.
    fn sine(parts: &[(f64, usize)]) -> Decoded {
        let mut samples = Vec::new();
        for &(amplitude, seconds) in parts {
            for frame in 0..seconds * ENGINE_RATE as usize {
                let at = frame as f64 / f64::from(ENGINE_RATE);
                let value = (at * 997.0 * std::f64::consts::TAU).sin() * amplitude;
                samples.extend([(value * 32_767.0) as i16; 2]);
            }
        }
        Decoded {
            samples,
            source_rate: ENGINE_RATE,
        }
    }

    fn lufs(decoded: &Decoded) -> f64 {
        loudness(decoded, 0, usize::MAX).unwrap().lufs
    }

    #[test]
    fn a_stereo_sine_should_measure_its_level() {
        // BS.1770: a 997 Hz sine at 0 dBFS on one channel is -3.01 LUFS, so on both it is 0.
        let tone = sine(&[(0.1, 3)]);
        assert!((lufs(&tone) + 20.0).abs() < 0.1, "{}", lufs(&tone));
        let peak = loudness(&tone, 0, usize::MAX).unwrap().peak_db;
        assert!((peak + 20.0).abs() < 0.1, "{peak}");
    }

    #[test]
    fn silence_and_quiet_parts_should_not_count() {
        let song = sine(&[(0.0, 4), (0.001, 4), (0.1, 4)]);
        assert!((lufs(&song) + 20.0).abs() < 0.3, "{}", lufs(&song));
        assert_eq!(loudness(&sine(&[(0.0, 2)]), 0, usize::MAX), None);
        assert_eq!(loudness(&song, 0, 100), None);
    }

    #[test]
    fn only_the_stretch_asked_for_should_be_measured() {
        let song = sine(&[(0.5, 2), (0.1, 2)]);
        let end = loudness(&song, 2 * ENGINE_RATE as usize, usize::MAX).unwrap();
        assert!((end.lufs + 20.0).abs() < 0.3 && end.peak_db < -19.0);
    }
}
