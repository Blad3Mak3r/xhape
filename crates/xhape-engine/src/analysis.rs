//! Listening to the sound for the VJ grid's modulation: how loud its low, mid and high bands are,
//! and how loud it is as a whole, 0 to 1, for an audio source to follow (see
//! `xhape_project::vj_modulation`).
//!
//! The sound comes from the grid's own mix, which the output callback copies into a lock-free
//! [`Ring`] ([`tap_grid`]), or from an audio input ([`InputTap`]). A thread of the app drains the
//! ring into an [`Analyzer`] and leaves the bands in [`SharedBands`], which the video frame step
//! reads without a lock. Nothing here allocates, locks or logs in an audio callback.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use xhape_core::patience::{CLOSING, PATIENCE, join_within};
use xhape_project::vj_modulation::{Band, Bands, NARROW_EDGES, SPECTRUM, Sound, WAVE};

use crate::recording::{self, Error as DeviceError};

/// The samples one analysis looks at, and how many arrive between two: a window of about 43 ms
/// at 48 kHz, read every 11 ms.
const FRAME: usize = 2048;
const HOP: usize = 512;
/// Where the low band ends and the high one begins, in Hz.
const LOW_EDGE: f32 = 250.0;
const HIGH_EDGE: f32 = 4000.0;
/// How many narrow bands there are.
const NARROW: usize = NARROW_EDGES.len() + 1;
/// How slowly the automatic gain forgets a peak, in seconds.
const AGC_SECONDS: f32 = 10.0;
/// The quietest peak the automatic gain scales up from; below it the sound is taken as silence.
const FLOOR: f32 = 0.01;
/// The lowest and highest pitch of the spectrum drawn, in Hz.
const PITCHES: (f32, f32) = (30.0, 16_000.0);
/// How far under its loudest point the spectrum drawn still shows something, in decibels.
const SPECTRUM_DB: f32 = 50.0;
/// How long a point of the spectrum and a band take to fall from full to nothing, in seconds.
const FALL_SECONDS: f32 = 0.4;
/// How many samples apart the points of the wave are.
const WAVE_STEP: usize = 2;

/// A queue of samples from one thread to another, without locks or allocation after it is made.
/// One thread may push and one may pop; a push that finds it full drops its samples.
#[derive(Debug)]
pub struct Ring {
    data: Box<[AtomicU32]>,
    /// Samples pushed and popped since the start; the difference is what is queued.
    head: AtomicUsize,
    tail: AtomicUsize,
    /// The sample rate of what is pushed, as the producer last said.
    rate: AtomicU32,
}

impl Ring {
    /// A ring holding `capacity` samples, rounded up to a power of two.
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(2).next_power_of_two();
        Self {
            data: (0..capacity).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            rate: AtomicU32::new(48_000),
        }
    }

    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    pub fn set_rate(&self, rate: u32) {
        self.rate.store(rate, Ordering::Relaxed);
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    /// Queues the samples `from` yields, all or none: `false` and nothing queued when they do not
    /// fit. Only the one producer may call it.
    pub fn push_with(&self, count: usize, mut from: impl FnMut(usize) -> f32) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if self.data.len() - head.wrapping_sub(tail) < count {
            return false;
        }
        let mask = self.data.len() - 1;
        for at in 0..count {
            self.data[head.wrapping_add(at) & mask].store(from(at).to_bits(), Ordering::Relaxed);
        }
        self.head.store(head.wrapping_add(count), Ordering::Release);
        true
    }

    /// Queues `samples`; see [`Self::push_with`].
    pub fn push(&self, samples: &[f32]) -> bool {
        self.push_with(samples.len(), |at| samples[at])
    }

    /// Moves what is queued, at most `out.len()` samples, into `out`; how many it moved. Only the
    /// one consumer may call it.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let count = head.wrapping_sub(tail).min(out.len());
        let mask = self.data.len() - 1;
        for (at, slot) in out.iter_mut().enumerate().take(count) {
            *slot = f32::from_bits(self.data[tail.wrapping_add(at) & mask].load(Ordering::Relaxed));
        }
        self.tail.store(tail.wrapping_add(count), Ordering::Release);
        count
    }

    /// Throws away what is queued. Only the consumer may call it.
    pub fn clear(&self) {
        self.tail
            .store(self.head.load(Ordering::Acquire), Ordering::Release);
    }
}

/// The ring the output's callback copies the grid's mix into, made by the control side before the
/// callback can reach it.
static GRID_TAP: OnceLock<Arc<Ring>> = OnceLock::new();
static GRID_TAP_ON: AtomicBool = AtomicBool::new(false);

/// The grid's tap, made on first use. Not for the audio callback, which only reads it.
pub fn grid_tap() -> Arc<Ring> {
    Arc::clone(GRID_TAP.get_or_init(|| Arc::new(Ring::new(1 << 16))))
}

/// Whether the callback copies the grid's mix into the tap: only while it is analysed.
pub fn set_grid_tap(on: bool) {
    GRID_TAP_ON.store(on, Ordering::Relaxed);
}

/// Whether the output's callback is copying the grid's mix into the tap.
pub fn grid_tap_on() -> bool {
    GRID_TAP_ON.load(Ordering::Relaxed)
}

/// Called by the output's callback with the grid's own mix of a chunk: queues it as mono when the
/// tap is on. No allocation, no lock.
pub fn tap_grid(left: &[f32], right: &[f32], rate: u32) {
    if !grid_tap_on() {
        return;
    }
    if let Some(ring) = GRID_TAP.get() {
        let frames = left.len().min(right.len());
        ring.set_rate(rate);
        ring.push_with(frames, |at| (left[at] + right[at]) * 0.5);
    }
}

/// The ring the output's callback copies the grid's mix into while a recording is made: stereo,
/// the left sample then the right one, every frame the callback plays (silence included, so the
/// sound keeps the pace of the picture).
static RECORD_TAP: OnceLock<Arc<Ring>> = OnceLock::new();
static RECORD_TAP_ON: AtomicBool = AtomicBool::new(false);

/// The recording's tap, made on first use. Not for the audio callback, which only reads it.
pub fn record_tap() -> Arc<Ring> {
    Arc::clone(RECORD_TAP.get_or_init(|| Arc::new(Ring::new(1 << 18))))
}

/// Whether the callback copies the grid's mix into the recording's tap.
pub fn set_record_tap(on: bool) {
    RECORD_TAP_ON.store(on, Ordering::Relaxed);
}

pub fn record_tap_on() -> bool {
    RECORD_TAP_ON.load(Ordering::Relaxed)
}

/// Called by the output's callback with the grid's own mix of a chunk: queues it as stereo when
/// a recording is on. No allocation, no lock.
pub fn tap_record(left: &[f32], right: &[f32], rate: u32) {
    if !record_tap_on() {
        return;
    }
    if let Some(ring) = RECORD_TAP.get() {
        let frames = left.len().min(right.len());
        ring.set_rate(rate);
        ring.push_with(frames * 2, |at| {
            if at % 2 == 0 {
                left[at / 2]
            } else {
                right[at / 2]
            }
        });
    }
}

/// Called by the callback for `frames` frames in which the grid is silent.
pub fn tap_record_silence(frames: usize, rate: u32) {
    if !record_tap_on() {
        return;
    }
    if let Some(ring) = RECORD_TAP.get() {
        ring.set_rate(rate);
        ring.push_with(frames * 2, |_| 0.0);
    }
}

/// The ring the output's callback copies the programme into while it is sent over the network: what
/// plays on the main output's channels, of a cue show or the grid, stereo as [`record_tap`]'s.
static PROGRAMME_TAP: OnceLock<Arc<Ring>> = OnceLock::new();
static PROGRAMME_TAP_ON: AtomicBool = AtomicBool::new(false);

/// The programme's tap, made on first use. Not for the audio callback, which only reads it.
pub fn programme_tap() -> Arc<Ring> {
    Arc::clone(PROGRAMME_TAP.get_or_init(|| Arc::new(Ring::new(1 << 16))))
}

/// Whether the callback copies the programme into its tap.
pub fn set_programme_tap(on: bool) {
    PROGRAMME_TAP_ON.store(on, Ordering::Relaxed);
}

/// Called by the callback with the finished buffer, of `channels` interleaved, whose `programme`
/// channels carry the show's sound (one is mono, for both sides). No allocation, no lock.
pub(crate) fn tap_programme<T: Copy>(data: &[T], channels: usize, programme: &[usize])
where
    f32: FromSample<T>,
{
    if !PROGRAMME_TAP_ON.load(Ordering::Relaxed) {
        return;
    }
    let (left, right) = match *programme {
        [] => return,
        [only] => (only, only),
        [first, second, ..] => (first, second),
    };
    if channels == 0 || left.max(right) >= channels {
        return;
    }
    if let Some(ring) = PROGRAMME_TAP.get() {
        ring.set_rate(xhape_audio::ENGINE_RATE);
        ring.push_with(data.len() / channels * 2, |at| {
            let channel = if at % 2 == 0 { left } else { right };
            f32::from_sample_(data[at / 2 * channels + channel])
        });
    }
}

/// The bands the analysis last read, left for any thread to read without a lock.
#[derive(Debug, Default)]
pub struct SharedBands {
    low: AtomicU32,
    mid: AtomicU32,
    high: AtomicU32,
    level: AtomicU32,
    narrow: [AtomicU32; NARROW],
}

impl SharedBands {
    pub fn store(&self, bands: Bands) {
        let put = |slot: &AtomicU32, value: f32| slot.store(value.to_bits(), Ordering::Relaxed);
        put(&self.low, bands.low);
        put(&self.mid, bands.mid);
        put(&self.high, bands.high);
        put(&self.level, bands.level);
        for (slot, value) in self.narrow.iter().zip(bands.narrow) {
            put(slot, value);
        }
    }

    pub fn load(&self) -> Bands {
        let get = |slot: &AtomicU32| f32::from_bits(slot.load(Ordering::Relaxed));
        Bands {
            low: get(&self.low),
            mid: get(&self.mid),
            high: get(&self.high),
            level: get(&self.level),
            narrow: std::array::from_fn(|at| get(&self.narrow[at])),
        }
    }
}

/// Reads the bands of a stream of mono samples. Each band is scaled by a slow peak follower of its
/// own, so typical music sits near 0 to 1 whatever its loudness, and silence reads 0.
pub struct Analyzer {
    rate: f32,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// The last [`FRAME`] samples, the oldest at `write`.
    samples: Vec<f32>,
    write: usize,
    since: usize,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// The bins the bands start at: low from 1, mid from `edges.0`, high from `edges.1`.
    edges: (usize, usize),
    /// The bins each narrow band starts at, and the one past the last.
    narrow: [usize; NARROW + 1],
    peaks: [f32; 4 + NARROW],
    decay: f32,
    bands: Bands,
    /// Where each point of the spectrum starts, in bins, and the end of the last.
    pitches: [f32; SPECTRUM + 1],
    /// The peaks the spectrum and the wave are scaled by, as `peaks`.
    spectrum_peak: f32,
    wave_peak: f32,
    sound: Sound,
}

impl Analyzer {
    pub fn new(rate: u32) -> Self {
        let rate = rate.max(8_000) as f32;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
        let bin = |hz: f32| ((hz * FRAME as f32 / rate).round() as usize).clamp(1, FRAME / 2);
        Self {
            rate,
            window: (0..FRAME)
                .map(|n| 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / FRAME as f32).cos())
                .collect(),
            samples: vec![0.0; FRAME],
            write: 0,
            since: 0,
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            edges: (bin(LOW_EDGE), bin(HIGH_EDGE)),
            narrow: std::array::from_fn(|at| match at {
                0 => 1,
                NARROW => FRAME / 2 + 1,
                _ => bin(NARROW_EDGES[at - 1]),
            }),
            peaks: [FLOOR; 4 + NARROW],
            decay: (-(HOP as f32) / rate / AGC_SECONDS).exp(),
            bands: Bands::default(),
            pitches: std::array::from_fn(|at| {
                let along = at as f32 / SPECTRUM as f32;
                let hz = PITCHES.0 * (PITCHES.1 / PITCHES.0).powf(along);
                (hz * FRAME as f32 / rate).min((FRAME / 2) as f32)
            }),
            spectrum_peak: FLOOR,
            wave_peak: FLOOR,
            sound: Sound::default(),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate as u32
    }

    /// The bands as of the last hop.
    pub fn bands(&self) -> Bands {
        self.bands
    }

    /// The sound to draw as of the last hop.
    pub fn sound(&self) -> &Sound {
        &self.sound
    }

    /// Takes the next samples; whether the bands were read again.
    pub fn push(&mut self, block: &[f32]) -> bool {
        let mut read = false;
        for &sample in block {
            self.samples[self.write] = if sample.is_finite() { sample } else { 0.0 };
            self.write = (self.write + 1) % FRAME;
            self.since += 1;
            if self.since >= HOP {
                self.since = 0;
                self.read();
                read = true;
            }
        }
        read
    }

    fn read(&mut self) {
        let mut square = 0.0;
        for (at, slot) in self.input.iter_mut().enumerate() {
            let sample = self.samples[(self.write + at) % FRAME];
            square += sample * sample;
            *slot = sample * self.window[at];
        }
        let rms = (square / FRAME as f32).sqrt();
        let spectrum_ok = self
            .fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .is_ok();
        let amplitude = |from: usize, to: usize, spectrum: &[Complex<f32>]| {
            let power: f32 = spectrum[from..to].iter().map(|c| c.norm_sqr()).sum();
            // A sine of amplitude A reads about A (the Hann window's gain is one half, and the
            // transform's N / 2).
            power.sqrt() / (FRAME as f32 / 4.0)
        };
        let (mid, high) = self.edges;
        let mut measured = [0.0; 4 + NARROW];
        if spectrum_ok {
            measured[..4].copy_from_slice(&[
                amplitude(1, mid, &self.spectrum),
                amplitude(mid, high, &self.spectrum),
                amplitude(high, FRAME / 2 + 1, &self.spectrum),
                rms,
            ]);
            for (value, edges) in measured[4..].iter_mut().zip(self.narrow.windows(2)) {
                *value = amplitude(edges[0], edges[1], &self.spectrum);
            }
        }
        let mut out = [0.0; 4 + NARROW];
        for (at, value) in measured.into_iter().enumerate() {
            self.peaks[at] = value.max(self.peaks[at] * self.decay).max(FLOOR);
            out[at] = (value / self.peaks[at]).clamp(0.0, 1.0);
        }
        self.bands = Bands {
            low: out[0],
            mid: out[1],
            high: out[2],
            level: out[3],
            narrow: std::array::from_fn(|at| out[4 + at]),
        };
        self.draw(spectrum_ok);
    }

    /// Reads the sound to draw, after the bands and the transform of the same samples.
    fn draw(&mut self, spectrum_ok: bool) {
        let hop = HOP as f32 / self.rate;
        let fall = hop / FALL_SECONDS;
        for band in Band::ALL {
            let level = &mut self.sound.levels[band as usize];
            *level = self.bands.get(band).max(*level - fall);
            self.sound.travel[band as usize] += f64::from(*level * hop);
        }

        let mut heard = [0.0f32; SPECTRUM];
        if spectrum_ok {
            let bin = |at: usize| self.spectrum[at.min(FRAME / 2)].norm();
            for (value, edges) in heard.iter_mut().zip(self.pitches.windows(2)) {
                let (from, to) = (edges[0], edges[1]);
                let loudest = if to - from < 1.0 {
                    // Low pitches share a bin: between two of them, what lies between.
                    let middle = (from + to) / 2.0;
                    let at = middle.floor();
                    let (a, b) = (bin(at as usize), bin(at as usize + 1));
                    a + (b - a) * (middle - at)
                } else {
                    (from.round() as usize..=to.round() as usize)
                        .map(bin)
                        .fold(0.0, f32::max)
                };
                // Music loses about 3 dB an octave going up; without giving it back the right half
                // of the spectrum would hardly move.
                let hz = (from + to) / 2.0 * self.rate / FRAME as f32;
                *value = loudest / (FRAME as f32 / 4.0) * (hz / 1000.0).sqrt();
            }
        }
        let peak = heard.iter().copied().fold(0.0, f32::max);
        self.spectrum_peak = peak.max(self.spectrum_peak * self.decay).max(FLOOR);
        for (shown, value) in self.sound.spectrum.iter_mut().zip(heard) {
            let db = 20.0 * (value / self.spectrum_peak).log10();
            let level = (1.0 + db / SPECTRUM_DB).clamp(0.0, 1.0);
            *shown = level.max(*shown - fall);
        }

        // From where the wave rises through zero, so a steady note stands still.
        let sample = |at: usize| self.samples[(self.write + at) % FRAME];
        let room = FRAME - WAVE * WAVE_STEP;
        let start = (1..=room)
            .find(|&at| sample(at - 1) < 0.0 && sample(at) >= 0.0)
            .unwrap_or(room);
        let wave: [f32; WAVE] = std::array::from_fn(|at| sample(start + at * WAVE_STEP));
        let peak = wave.iter().fold(0.0f32, |peak, v| peak.max(v.abs()));
        self.wave_peak = peak.max(self.wave_peak * self.decay).max(FLOOR);
        self.sound.wave = wave.map(|v| v / self.wave_peak);
    }
}

/// An audio input that is open for analysis: a thread holds the stream (it cannot move between
/// threads on every system) and its callback pushes one channel into a ring. Dropping it closes
/// the device.
pub struct InputTap {
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputTap {
    /// Opens channel `channel` (from 1) of the input `device` of the driver `driver` (the system's
    /// when `None`) and queues what it hears in `ring`.
    pub fn open(
        driver: Option<String>,
        device: String,
        channel: u16,
        ring: Arc<Ring>,
    ) -> Result<Self, DeviceError> {
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("xhape-analysis-in".into())
            .spawn({
                let stop = Arc::clone(&stop);
                let failed = Arc::clone(&failed);
                move || {
                    let stream = match listen(driver.as_deref(), &device, channel, ring, &failed) {
                        Ok(stream) => stream,
                        Err(error) => {
                            let _ = ready.send(Err(error));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(()));
                    while !stop.load(Ordering::Acquire) {
                        thread::park_timeout(Duration::from_millis(100));
                    }
                    drop(stream);
                }
            })
            .map_err(|_| DeviceError::Device)?;
        let tap = Self {
            stop,
            failed,
            thread: Some(thread),
        };
        started
            .recv_timeout(PATIENCE)
            .unwrap_or(Err(DeviceError::Device))?;
        Ok(tap)
    }

    /// Whether the device stopped delivering audio, as when it is unplugged.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

impl Drop for InputTap {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            join_within(thread, CLOSING);
        }
    }
}

fn listen(
    driver: Option<&str>,
    name: &str,
    channel: u16,
    ring: Arc<Ring>,
    failed: &Arc<AtomicBool>,
) -> Result<cpal::Stream, DeviceError> {
    let device = recording::host(driver)?
        .input_devices()
        .map_err(|_| DeviceError::Device)?
        .find(|d| d.description().is_ok_and(|d| d.name() == name))
        .ok_or(DeviceError::Device)?;
    let supported = device
        .default_input_config()
        .map_err(|_| DeviceError::Device)?;
    if channel == 0 || channel > supported.channels() {
        return Err(DeviceError::Device);
    }
    let config = supported.config();
    ring.set_rate(config.sample_rate);
    let failed = Arc::clone(failed);
    let stream = match supported.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, config, channel, ring, failed),
        SampleFormat::F64 => stream::<f64>(&device, config, channel, ring, failed),
        SampleFormat::I16 => stream::<i16>(&device, config, channel, ring, failed),
        SampleFormat::I32 => stream::<i32>(&device, config, channel, ring, failed),
        SampleFormat::U16 => stream::<u16>(&device, config, channel, ring, failed),
        _ => Err(DeviceError::Device),
    }?;
    stream.play().map_err(|_| DeviceError::Device)?;
    Ok(stream)
}

fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channel: u16,
    ring: Arc<Ring>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, DeviceError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let pick = usize::from(channel - 1);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let frames = data.len() / channels;
                ring.push_with(frames, |at| f32::from_sample(data[at * channels + pick]));
            },
            move |_| failed.store(true, Ordering::Release),
            None,
        )
        .map_err(|_| DeviceError::Device)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(hz: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
        (0..(RATE as f32 * seconds) as usize)
            .map(|n| amplitude * (std::f32::consts::TAU * hz * n as f32 / RATE as f32).sin())
            .collect()
    }

    fn analyse(samples: &[f32]) -> Bands {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.push(samples);
        analyzer.bands()
    }

    #[test]
    fn a_low_sine_should_read_mostly_in_the_low_band() {
        let bands = analyse(&sine(100.0, 0.5, 1.0));
        assert!(bands.low > 0.9, "{bands:?}");
        assert!(bands.mid < 0.2 && bands.high < 0.2, "{bands:?}");
        assert!(bands.level > 0.9, "{bands:?}");
    }

    #[test]
    fn a_mid_sine_should_read_mostly_in_the_mid_band() {
        let bands = analyse(&sine(1000.0, 0.5, 1.0));
        assert!(bands.mid > 0.9, "{bands:?}");
        assert!(bands.low < 0.2 && bands.high < 0.2, "{bands:?}");
    }

    #[test]
    fn a_high_sine_should_read_mostly_in_the_high_band() {
        let bands = analyse(&sine(8000.0, 0.5, 1.0));
        assert!(bands.high > 0.9, "{bands:?}");
        assert!(bands.low < 0.2 && bands.mid < 0.2, "{bands:?}");
    }

    #[test]
    fn a_sine_should_read_mostly_in_its_narrow_band() {
        for (at, hz) in [30.0, 120.0, 500.0, 2000.0, 6000.0, 12_000.0]
            .into_iter()
            .enumerate()
        {
            let narrow = analyse(&sine(hz, 0.5, 1.0)).narrow;
            for (band, value) in narrow.into_iter().enumerate() {
                assert_eq!(value > 0.6, band == at, "{hz} Hz: {narrow:?}");
            }
        }
    }

    #[test]
    fn the_spectrum_should_peak_where_the_sine_is() {
        for (hz, at) in [(60.0f32, 14), (1000.0, 71), (8000.0, 113)] {
            let mut analyzer = Analyzer::new(RATE);
            analyzer.push(&sine(hz, 0.5, 1.0));
            let spectrum = analyzer.sound().spectrum;
            let loudest = (0..SPECTRUM)
                .max_by(|a, b| spectrum[*a].total_cmp(&spectrum[*b]))
                .unwrap();
            assert!(loudest.abs_diff(at) <= 3, "{hz} Hz peaks at {loudest}");
            assert!(spectrum[loudest] > 0.95 && spectrum[127 - at] < 0.5);
        }
    }

    #[test]
    fn the_wave_should_start_where_it_rises_and_stand_still() {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.push(&sine(200.0, 0.3, 1.0));
        let first = analyzer.sound().wave;
        analyzer.push(&sine(200.0, 0.3, 0.13));
        let second = analyzer.sound().wave;
        assert!(
            first[0].abs() < 0.05 && first[20] > 0.5,
            "{:?}",
            &first[..4]
        );
        let apart = first
            .iter()
            .zip(second)
            .fold(0.0f32, |most, (a, b)| most.max((a - b).abs()));
        assert!(apart < 0.1, "{apart}");
    }

    #[test]
    fn the_sound_drawn_should_fall_to_nothing_and_its_travel_only_grow() {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.push(&sine(100.0, 0.5, 1.0));
        let low = Band::Low as usize;
        let travel = analyzer.sound().travel[low];
        assert!((0.8..=1.0).contains(&travel), "{travel}");
        analyzer.push(&vec![0.0; RATE as usize]);
        let quiet = analyzer.sound().clone();
        assert!(quiet.travel[low] > travel);
        assert_eq!(quiet.spectrum, [0.0; SPECTRUM]);
        assert_eq!(quiet.wave, [0.0; WAVE]);
        assert_eq!(quiet.levels, [0.0; Band::ALL.len()]);
        analyzer.push(&vec![0.0; RATE as usize]);
        assert_eq!(*analyzer.sound(), quiet, "nothing moves in silence");
    }

    #[test]
    fn silence_should_read_nothing_and_a_sound_that_stops_should_fall_away() {
        assert_eq!(analyse(&vec![0.0; 24_000]), Bands::default());
        let mut analyzer = Analyzer::new(RATE);
        analyzer.push(&sine(100.0, 0.5, 0.5));
        assert!(analyzer.bands().low > 0.9);
        analyzer.push(&vec![0.0; RATE as usize / 4]);
        assert_eq!(analyzer.bands().low, 0.0);
    }

    #[test]
    fn the_automatic_gain_should_bring_a_quiet_sound_up_to_the_same_reading() {
        let quiet = analyse(&sine(100.0, 0.05, 1.0));
        let loud = analyse(&sine(100.0, 0.8, 1.0));
        assert!(quiet.low > 0.9 && loud.low > 0.9, "{quiet:?} {loud:?}");
        // A sound below the floor is silence, not boosted noise.
        assert!(analyse(&sine(100.0, 0.001, 1.0)).low < 0.2);
    }

    #[test]
    fn a_bad_sample_should_not_poison_the_bands() {
        let mut samples = sine(1000.0, 0.5, 0.5);
        samples[100] = f32::NAN;
        samples[200] = f32::INFINITY;
        let bands = analyse(&samples);
        assert!(bands.mid.is_finite() && bands.mid > 0.5, "{bands:?}");
    }

    #[test]
    fn a_ring_should_hand_samples_over_in_order_and_never_grow() {
        let ring = Ring::new(8);
        assert_eq!(ring.capacity(), 8);
        let mut out = [0.0; 8];
        assert_eq!(ring.pop(&mut out), 0);
        assert!(ring.push(&[1.0, 2.0, 3.0]));
        assert_eq!(ring.pop(&mut out[..2]), 2);
        assert_eq!(out[..2], [1.0, 2.0]);
        // It wraps round the end, and holds exactly its capacity.
        assert!(ring.push(&[4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]));
        assert!(!ring.push(&[0.0]), "full: the push is dropped, whole");
        assert_eq!(ring.pop(&mut out), 8);
        assert_eq!(out, [3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]);
        assert_eq!(ring.capacity(), 8);
        // A push that does not fit leaves nothing of itself behind.
        assert!(ring.push(&[1.0; 6]));
        assert!(!ring.push(&[2.0; 3]));
        assert_eq!(ring.pop(&mut out), 6);
        assert!(out[..6].iter().all(|v| *v == 1.0));
    }

    #[test]
    fn a_ring_should_carry_samples_between_threads() {
        let ring = Arc::new(Ring::new(1 << 10));
        let producer = Arc::clone(&ring);
        let thread = std::thread::spawn(move || {
            let mut next = 0u32;
            while next < 20_000 {
                if producer.push(&[next as f32]) {
                    next += 1;
                }
            }
        });
        let (mut expected, mut out) = (0u32, [0.0f32; 64]);
        while expected < 20_000 {
            let count = ring.pop(&mut out);
            for sample in &out[..count] {
                assert_eq!(*sample, expected as f32);
                expected += 1;
            }
        }
        thread.join().unwrap();
    }

    #[test]
    fn the_programme_tap_should_queue_the_main_channels_in_stereo_only_while_on() {
        let ring = programme_tap();
        // Three channels a frame, the last of them timecode.
        let data = [0.1f32, 0.2, 0.9, 0.3, 0.4, 0.9];
        let mut out = [0.0; 8];

        tap_programme(&data, 3, &[0, 1]);
        assert_eq!(ring.pop(&mut out), 0, "off");

        set_programme_tap(true);
        tap_programme(&data, 3, &[0, 1]);
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out[..4], [0.1, 0.2, 0.3, 0.4]);
        tap_programme(&data, 3, &[1]);
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out[..4], [0.2, 0.2, 0.4, 0.4], "mono goes to both sides");
        tap_programme(&data, 3, &[0, 5]);
        tap_programme(&data, 3, &[]);
        assert_eq!(ring.pop(&mut out), 0, "no such channel");
        set_programme_tap(false);
    }

    #[test]
    fn the_grid_tap_should_queue_the_mono_mix_only_while_on() {
        let ring = grid_tap();
        ring.clear();
        set_grid_tap(false);
        tap_grid(&[1.0; 4], &[1.0; 4], RATE);
        let mut out = [0.0; 8];
        assert_eq!(ring.pop(&mut out), 0);
        set_grid_tap(true);
        tap_grid(&[1.0, 0.0], &[0.0, 1.0], RATE);
        set_grid_tap(false);
        assert_eq!(ring.pop(&mut out), 2);
        assert_eq!(out[..2], [0.5, 0.5]);
        assert_eq!(ring.rate(), RATE);
    }

    #[test]
    fn shared_bands_should_carry_the_reading() {
        let shared = SharedBands::default();
        let bands = Bands {
            low: 0.1,
            mid: 0.2,
            high: 0.3,
            level: 0.4,
            narrow: [0.5, 0.6, 0.7, 0.8, 0.9, 1.0],
        };
        shared.store(bands);
        assert_eq!(shared.load(), bands);
    }
}
