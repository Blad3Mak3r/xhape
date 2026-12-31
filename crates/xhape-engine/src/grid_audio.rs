//! The sound of the VJ grid: the clips launched by hand play the sound of their video, each at
//! the level of its layer's fader. The grid has a clock of its own, so this is a pure function of
//! what is playing and where its playhead is, like the picture. The app builds a [`GridMix`] and
//! hands it to the output, whose audio callback mixes it in, whether the transport plays or not.
//!
//! A voice follows the clip's playhead as a [`Course`]: where the playhead was on the grid's clock
//! and how fast it moves, which the callback reads at a fractional frame with linear
//! interpolation. The sound is varispeed: its pitch follows the speed, it plays backwards in
//! reverse and is silent while paused. A clip can keep its pitch instead: [`Grains`] of its sound
//! at its natural pace, each taken from around the playhead.
//!
//! The callback cannot count beats, so a clip that lasts a number of beats is turned into its speed
//! when the mix is built, and the mix is built again when the tempo changes. When a new mix moves a voice to somewhere else (a scrub, a cue, a clip that
//! ends or starts moving), the old voice fades out and the new one fades in over one chunk, about
//! 5 ms, so the jump does not click. A loop wrapping around is not smoothed: it is as continuous
//! as the video's own loop is.
//!
//! The callback counts the grid's clock in the frames it renders, and the device's clock is never
//! quite the system's. The count is kept in step with the wall clock gradually: the smoothed drift
//! bends the pace of the clock by at most 0.2 % (inaudible), and every voice reads with that same
//! pace, so there is no jump. Only a big gap (a stalled callback) starts the count over.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use xhape_audio::stretch::{HOP, LEAD, best};
use xhape_audio::{Decoded, ENGINE_RATE};
use xhape_project::playhead::{Course, SLICES};
use xhape_project::vj::Direction;

use crate::live_sound::LiveSound;
use crate::mixer::MIX_CHUNK;
use crate::streamed::{Cursor, Heading, StreamedSound};

const SCALE: f32 = 1.0 / 32_768.0;

/// How far the callback's own count of the grid clock may be from the wall clock before it starts
/// over from it (a stalled callback, a new origin): a jump, so only for big gaps.
const RESET: Duration = Duration::from_millis(250);

/// The most the clock's pace is bent to follow the wall clock: 0.2 %, about 3.5 cents, inaudible.
const MAX_PACE: f64 = 0.002;

/// How much of each buffer's drift enters the smoothed drift, to filter callback timing jitter.
const SMOOTHING: f64 = 0.05;

/// Seconds over which a drift is meant to be absorbed by the pace.
const CATCH_UP: f64 = 4.0;

/// What the clock does about the gap between itself and the wall clock.
#[derive(Debug, PartialEq)]
enum Steer {
    /// Start over from the wall clock.
    Reset,
    /// Go on, at this pace (1.0 is real time) with this smoothed drift in seconds.
    Pace { pace: f64, drift: f64 },
}

/// Compares the clock with the wall clock, in seconds, `smoothed` being the drift filtered so far.
/// A small drift is corrected gradually by a tiny change of pace, so the sound stays continuous.
fn steer(clock: f64, wall: f64, smoothed: f64) -> Steer {
    let gap = wall - clock;
    if gap.abs() >= RESET.as_secs_f64() {
        return Steer::Reset;
    }
    let drift = smoothed + (gap - smoothed) * SMOOTHING;
    Steer::Pace {
        pace: 1.0 + (drift / CATCH_UP).clamp(-MAX_PACE, MAX_PACE),
        drift,
    }
}

/// A fade of a voice: it follows the transition of its layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    /// When the fade started or last changed speed, and how far it was then, 0 to 1.
    pub since: Duration,
    pub done: f32,
    /// How long the whole fade takes.
    pub over: Duration,
    /// Fading in (0 to 1) or out (1 to 0).
    pub rising: bool,
    /// The peak gain of this ramp, which may start partway down an interrupted fade.
    pub level: f32,
}

impl Ramp {
    /// The gain of the fade at `now` on the grid's clock.
    pub fn at(&self, now: Duration) -> f32 {
        let progress = if self.over.is_zero() {
            1.0
        } else {
            let moved = now.saturating_sub(self.since).as_secs_f32() / self.over.as_secs_f32();
            (self.done + moved).min(1.0)
        };
        self.level
            * if self.rising {
                progress
            } else {
                1.0 - progress
            }
    }
}

/// Where a voice's sound is: all in memory, or read from its file as it plays.
#[derive(Debug, Clone)]
pub enum VoiceAudio {
    Memory(Arc<Decoded>),
    Streamed(Arc<StreamedSound>),
    /// Arriving as it plays: it has no place to be at, only a next frame.
    Live(Arc<LiveSound>),
}

impl From<Arc<Decoded>> for VoiceAudio {
    fn from(audio: Arc<Decoded>) -> Self {
        Self::Memory(audio)
    }
}

impl From<Arc<StreamedSound>> for VoiceAudio {
    fn from(audio: Arc<StreamedSound>) -> Self {
        Self::Streamed(audio)
    }
}

impl VoiceAudio {
    pub fn frames(&self) -> usize {
        match self {
            Self::Memory(audio) => audio.frames(),
            Self::Streamed(audio) => audio.frames(),
            Self::Live(_) => 0,
        }
    }
}

/// Reads the samples of a [`VoiceAudio`]; a streamed one may lack a block, which is silence.
enum Samples<'a> {
    Memory(&'a [i16]),
    Streamed(Cursor<'a>),
}

impl Samples<'_> {
    fn get(&mut self, frame: usize, side: usize) -> f32 {
        match self {
            Self::Memory(samples) => f32::from(samples[frame * 2 + side]),
            Self::Streamed(cursor) => f32::from(cursor.sample(frame, side).unwrap_or(0)),
        }
    }
}

/// The sound of one clip playing on the grid.
#[derive(Debug, Clone)]
pub struct GridVoice {
    /// Tells the voice apart across mixes (its layer, clip and launch), so a change of level can be
    /// smoothed from where it was.
    pub key: u64,
    pub audio: VoiceAudio,
    /// Where the clip is in its video, and how it moves, on the grid's clock.
    pub course: Course,
    /// How long the clip's video lasts: sound and picture fold together.
    pub length: Duration,
    /// Linear gain: the layer's volume, master and crossfader side.
    pub gain: f32,
    pub ramp: Option<Ramp>,
    /// The sound keeps its pitch whatever its pace, instead of following it.
    pub keep_pitch: bool,
    /// Which of its streamed sound's reading slots this voice writes; assigned by
    /// [`GridAudio::set`].
    pub watch: usize,
}

/// How long the sound fades at each edge of a slice, in seconds.
const SLICE_FADE: f64 = 0.004;

/// How far apart two courses are, in frames, when the voice is taken to have jumped.
const JUMP: f64 = ENGINE_RATE as f64 * 0.01;

/// The two pieces of sound a voice that keeps its pitch is made of now, one giving way to the other
/// over [`HOP`] frames. Where they start is counted as [`Course::u`], so they loop, bounce and end
/// as the clip does.
#[derive(Debug, Clone, Copy)]
struct Grains {
    leaving: f64,
    entering: f64,
    /// How many frames of them have been played.
    played: usize,
}

/// What the callback remembers of a voice from one chunk to the next.
#[derive(Debug, Clone, Copy, Default)]
struct Trace {
    key: u64,
    /// The gain it ended the last chunk on.
    gain: f32,
    /// `None` until a voice that keeps its pitch is heard.
    grains: Option<Grains>,
}

impl GridVoice {
    /// Which frame of the sound plays `seconds` after the course's anchor, fractional; `None` when
    /// it is silent: the clip is paused or played once and has ended, or the sound is shorter than
    /// the video.
    pub fn frame_at(&self, seconds: f64) -> Option<f64> {
        if self.course.rate == 0.0 {
            return None;
        }
        self.frame(self.course.u + seconds * self.course.rate)
    }

    /// Which frame of the sound is at `u`, counted as the course's.
    fn frame(&self, u: f64) -> Option<f64> {
        let place = self.course.motion.place(u)?;
        let frame = place * self.length.as_secs_f64() * f64::from(ENGINE_RATE);
        (frame >= 0.0 && frame < self.audio.frames() as f64).then_some(frame)
    }

    /// How far through its slice a clip played at random is at `u`, 0 to 1, and how many seconds a
    /// slice lasts at `rate`; `None` for the other directions.
    fn slice_at(&self, u: f64, rate: f64) -> Option<(f64, f64)> {
        if self.course.motion.direction != Direction::Random {
            return None;
        }
        let at = u * SLICES as f64;
        Some((at - at.floor(), 1.0 / (rate * SLICES as f64)))
    }

    /// The gain that takes the click out of the jumps between slices.
    fn slice_gain(&self, u: f64, rate: f64) -> f32 {
        self.slice_at(u, rate).map_or(1.0, |(inside, lasts)| {
            (inside.min(1.0 - inside) * lasts / SLICE_FADE).min(1.0) as f32
        })
    }

    /// Whether `other` is not where this voice would be at `now`, nor moving the same.
    fn jumps_to(&self, other: &Self, now: Duration) -> bool {
        if matches!(self.audio, VoiceAudio::Live(_)) {
            return false;
        }
        if self.keep_pitch != other.keep_pitch {
            return true;
        }
        // Grains are counted in the region, and go its way: in another one they are somewhere else.
        let (a, b) = (&self.course.motion, &other.course.motion);
        if self.keep_pitch
            && (a.region, a.direction, a.playback) != (b.region, b.direction, b.playback)
        {
            return true;
        }
        let at = |voice: &Self| voice.frame_at(now.as_secs_f64() - voice.course.time.as_secs_f64());
        match (at(self), at(other)) {
            (Some(a), Some(b)) => (a - b).abs() > JUMP,
            (None, None) => false,
            _ => true,
        }
    }

    /// The sound at `u` at its natural pace, which moves `step` a frame: its nearest frame.
    fn natural(&self, samples: &mut Samples<'_>, u: f64, step: f64) -> [f32; 2] {
        let frame = self.frame(u).map(|frame| frame.round() as usize);
        let Some(frame) = frame.filter(|frame| *frame < self.audio.frames()) else {
            return [0.0; 2];
        };
        let gain = self.slice_gain(u, step.abs() * f64::from(ENGINE_RATE));
        [0, 1].map(|side| samples.get(frame, side) * gain)
    }

    /// The next frame of the sound with its pitch kept, the playhead being at `u`. Pieces are joined
    /// where the wave goes on best, as [`xhape_audio::stretch`] does for a whole file.
    fn stretched(
        &self,
        grains: &mut Option<Grains>,
        samples: &mut [Samples<'_>; 2],
        u: f64,
    ) -> [f32; 2] {
        let frames = f64::from(self.course.motion.region.span())
            * self.length.as_secs_f64()
            * f64::from(ENGINE_RATE);
        let step = self.course.rate.signum() / frames;
        let now = grains.get_or_insert_with(|| {
            // Both are the same at first, so it can start anywhere in them: apart from the other
            // voices, so that clips launched together do not all look for a piece at once.
            let played = self.key as usize % HOP;
            let start = u - played as f64 * step;
            Grains {
                leaving: start,
                entering: start,
                played,
            }
        });
        if now.played == HOP {
            let leaving = now.entering + HOP as f64 * step;
            // What follows the piece that ends, and then the sound around the playhead.
            let mut mono = [0.0f32; 2 * (HOP + LEAD)];
            let (goes_on, around) = mono.split_at_mut(HOP);
            let from = u - LEAD as f64 * step;
            for (part, start) in [(goes_on, leaving), (around, from)] {
                for (at, value) in part.iter_mut().enumerate() {
                    let [l, r] = self.natural(&mut samples[0], start + at as f64 * step, step);
                    *value = l + r;
                }
            }
            let found = best(&mono, 0, (HOP + LEAD) as isize) - HOP as isize;
            *now = Grains {
                leaving,
                entering: from + found as f64 * step,
                played: 0,
            };
        }
        let along = now.played as f64 * step;
        let up = 0.5 - 0.5 * (now.played as f32 / HOP as f32 * std::f32::consts::PI).cos();
        now.played += 1;
        let from = self.natural(&mut samples[0], now.leaving + along, step);
        let to = self.natural(&mut samples[1], now.entering + along, step);
        [0, 1].map(|side| from[side] + (to[side] - from[side]) * up)
    }

    /// Adds the sound for the frames from the grid time `now` on to `left` and `right`, with the
    /// voice's gain moving linearly from `previous` to `target` across them. The clock runs at
    /// `pace` times real time. `grains` is where the last chunk left a voice that keeps its pitch.
    fn add(
        &self,
        now: Duration,
        pace: f64,
        (previous, target): (f32, f32),
        grains: &mut Option<Grains>,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let frames = left.len().min(right.len());
        let end = now + Duration::from_secs_f64(frames as f64 * pace / f64::from(ENGINE_RATE));
        let fade = |at| self.ramp.map_or(1.0, |ramp| ramp.at(at));
        let (from, to) = (previous * fade(now), target * fade(end));
        if from <= 0.0 && to <= 0.0 {
            *grains = None;
            return;
        }
        if let VoiceAudio::Live(audio) = &self.audio {
            audio.add((from, to), left, right);
            return;
        }
        if self.course.rate == 0.0 {
            return;
        }
        let base = now.as_secs_f64() - self.course.time.as_secs_f64();
        let reader = || match &self.audio {
            VoiceAudio::Streamed(audio) => Samples::Streamed(audio.cursor()),
            VoiceAudio::Memory(audio) => Samples::Memory(&audio.samples),
            VoiceAudio::Live(_) => Samples::Memory(&[]),
        };
        let mut samples = [reader(), reader()];
        let mut reached = (None, 0.0);
        for out in 0..frames {
            let seconds = base + out as f64 * pace / f64::from(ENGINE_RATE);
            let u = self.course.u + seconds * self.course.rate;
            let gain = SCALE * (from + (to - from) * (out as f32 / frames as f32));
            if self.keep_pitch {
                let [l, r] = self.stretched(grains, &mut samples, u);
                left[out] += l * gain;
                right[out] += r * gain;
            }
            let Some(frame) = self.frame(u) else {
                continue;
            };
            reached = (reached.0.or(Some(frame)), frame);
            if self.keep_pitch {
                continue;
            }
            // Linear interpolation between this frame and the next, which the last one lacks.
            let (first, mix) = (frame as usize, (frame - frame.floor()) as f32);
            let next = (first + 1).min(self.audio.frames() - 1);
            let gain = gain * self.slice_gain(u, self.course.rate);
            let samples = &mut samples[0];
            for (side, buffer) in [(0, &mut left[out]), (1, &mut right[out])] {
                let a = samples.get(first, side);
                *buffer += (a + (samples.get(next, side) - a) * mix) * gain;
            }
        }
        if let (VoiceAudio::Streamed(audio), (Some(first), last)) = (&self.audio, reached) {
            // A slice starts anywhere in the sound: every other tenth of a second the voice asks for
            // the next one, so it is read before the jump.
            if let Some((inside, lasts)) =
                self.slice_at(self.course.u + base * self.course.rate, self.course.rate)
                && now.as_millis() / 100 % 2 == 1
                && let Some(next) = self.frame_at(base + (1.0 - inside) * lasts + SLICE_FADE)
            {
                audio.want(self.watch, next as usize, Heading::Forward);
                return;
            }
            audio.want(
                self.watch,
                first as usize,
                self.heading(first, last, frames),
            );
        }
    }

    /// Which way the voice went across a chunk of `frames` that took it from frame `first` to
    /// `last`: unknown when that is not how far it should have gone (a wrap, a bounce, a pause).
    fn heading(&self, first: f64, last: f64, frames: usize) -> Heading {
        let expected = self.course.rate.abs() * self.length.as_secs_f64() * frames as f64;
        let travelled = last - first;
        if (travelled.abs() - expected).abs() > expected * 0.5 + 2.0 {
            Heading::Unknown
        } else if travelled > 0.0 {
            Heading::Forward
        } else if travelled < 0.0 {
            Heading::Backward
        } else {
            Heading::Unknown
        }
    }
}

/// Everything the grid sounds, and the instant its clock started.
#[derive(Debug, Clone)]
pub struct GridMix {
    pub origin: Instant,
    pub voices: Vec<GridVoice>,
}

impl GridMix {
    pub fn silent() -> Self {
        Self {
            origin: Instant::now(),
            voices: Vec::new(),
        }
    }

    /// Gives each voice of a streamed sound the reading slot of its own: the number of voices of
    /// that sound before it.
    fn assign_watches(&mut self) {
        for at in 0..self.voices.len() {
            let watch = match &self.voices[at].audio {
                VoiceAudio::Streamed(sound) => self.voices[..at]
                    .iter()
                    .filter(|earlier| {
                        matches!(&earlier.audio, VoiceAudio::Streamed(other) if Arc::ptr_eq(sound, other))
                    })
                    .count(),
                VoiceAudio::Memory(_) | VoiceAudio::Live(_) => 0,
            };
            self.voices[at].watch = watch;
        }
    }

    /// Adds the voices' sound for the frames from the grid time `now` on to `left` and `right`,
    /// which have the same length of at most `MIX_CHUNK`, with the clock at `pace` times real time.
    /// `applied` holds what each voice left from the last chunk, by index; it is updated.
    fn mix(
        &self,
        now: Duration,
        pace: f64,
        applied: &mut [Trace],
        left: &mut [f32],
        right: &mut [f32],
    ) {
        for (index, voice) in self.voices.iter().enumerate() {
            let mut unseen = Trace {
                gain: voice.gain,
                ..Trace::default()
            };
            let trace = applied.get_mut(index).unwrap_or(&mut unseen);
            let from = std::mem::replace(&mut trace.gain, voice.gain);
            let gains = (from, voice.gain);
            voice.add(now, pace, gains, &mut trace.grains, left, right);
        }
    }
}

/// Where the control side leaves the grid's sound for the audio callback.
#[derive(Debug)]
pub struct GridAudio {
    generation: AtomicU64,
    slot: Mutex<Arc<GridMix>>,
    /// The mixes the callback may still hold: it must never be the one to free one.
    retired: Mutex<Vec<Arc<GridMix>>>,
}

impl Default for GridAudio {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(0),
            slot: Mutex::new(Arc::new(GridMix::silent())),
            retired: Mutex::default(),
        }
    }
}

impl GridAudio {
    pub fn set(&self, mut mix: GridMix) {
        mix.assign_watches();
        let old = std::mem::replace(
            &mut *self.slot.lock().unwrap_or_else(PoisonError::into_inner),
            Arc::new(mix),
        );
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        retired.retain(|kept| Arc::strong_count(kept) > 1);
        retired.push(old);
        self.generation.fetch_add(1, Ordering::Release);
    }
}

/// The callback's side: the mix it plays and its count of the grid's clock.
#[derive(Debug)]
pub struct GridPlayer {
    seen: u64,
    mix: Arc<GridMix>,
    clock: Option<Duration>,
    /// The drift of the clock from the wall clock, in seconds, smoothed over buffers.
    drift: f64,
    /// How fast the clock runs against real time, to bring it back to the wall clock.
    pace: f64,
    /// What each voice of `mix` left from the last chunk, by index; voices past the end are not smoothed.
    applied: [Trace; MAX_SMOOTHED],
    /// Voices that were taken somewhere else by the last mix, fading out where they were.
    tails: [Option<Tail>; MAX_TAILS],
    /// Counts the chunks played, which tells the live sounds to move on.
    chunks: u64,
}

/// A voice of an earlier mix, fading out over the next chunk.
#[derive(Debug)]
struct Tail {
    mix: Arc<GridMix>,
    index: usize,
    /// Its gain and its grains when it was left.
    trace: Trace,
}

/// How many voices can fade out at once after a jump.
const MAX_TAILS: usize = 16;

/// How many voices have their level smoothed.
const MAX_SMOOTHED: usize = 64;

impl Default for GridPlayer {
    fn default() -> Self {
        Self {
            seen: 0,
            mix: Arc::new(GridMix::silent()),
            clock: None,
            drift: 0.0,
            pace: 1.0,
            applied: [Trace::default(); MAX_SMOOTHED],
            tails: std::array::from_fn(|_| None),
            chunks: 0,
        }
    }
}

impl GridPlayer {
    /// Takes the newest mix, if the control side left one and is not writing it right now, and
    /// keeps the clock in step with the wall's. Call once per buffer.
    pub fn begin(&mut self, shared: &GridAudio) {
        let generation = shared.generation.load(Ordering::Acquire);
        if generation != self.seen
            && let Ok(slot) = shared.slot.try_lock()
        {
            let mut applied = [Trace::default(); MAX_SMOOTHED];
            let before = &self.applied[..self.mix.voices.len().min(MAX_SMOOTHED)];
            for (index, voice) in slot.voices.iter().enumerate().take(MAX_SMOOTHED) {
                let carried = before.iter().position(|trace| trace.key == voice.key);
                let mut trace = Trace {
                    key: voice.key,
                    gain: voice.gain,
                    grains: None,
                };
                if let Some(old) = carried {
                    let left = before[old];
                    trace = left;
                    let jumped = self
                        .clock
                        .is_some_and(|now| self.mix.voices[old].jumps_to(voice, now));
                    if jumped {
                        trace.grains = None;
                    }
                    // It fades out where it was and in where it is, instead of cutting.
                    if jumped && let Some(free) = self.tails.iter_mut().find(|tail| tail.is_none())
                    {
                        *free = Some(Tail {
                            mix: Arc::clone(&self.mix),
                            index: old,
                            trace: left,
                        });
                        trace.gain = 0.0;
                    }
                }
                applied[index] = trace;
            }
            self.applied = applied;
            self.mix = Arc::clone(&slot);
            self.seen = generation;
        }
        if self.mix.voices.is_empty() {
            self.clock = None;
            return;
        }
        let wall = self.mix.origin.elapsed();
        let steered = self
            .clock
            .map(|clock| steer(clock.as_secs_f64(), wall.as_secs_f64(), self.drift));
        match steered {
            Some(Steer::Pace { pace, drift }) => (self.pace, self.drift) = (pace, drift),
            _ => (self.clock, self.pace, self.drift) = (Some(wall), 1.0, 0.0),
        }
    }

    /// Adds one chunk of the grid's sound to `left` and `right` and moves the clock on.
    pub fn chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        let Some(now) = self.clock else {
            crate::analysis::tap_record_silence(left.len(), ENGINE_RATE);
            return;
        };
        let frames = left.len();
        let tapped = crate::analysis::grid_tap_on() || crate::analysis::record_tap_on();
        if tapped && frames <= MIX_CHUNK && right.len() == frames {
            // The grid's own sound, apart from what it is added to, is what the analysis hears:
            // the voices and the tails fading out, the same mix that is played.
            let mut own_left = [0.0f32; MIX_CHUNK];
            let mut own_right = [0.0f32; MIX_CHUNK];
            self.add_tails(
                now,
                self.pace,
                &mut own_left[..frames],
                &mut own_right[..frames],
            );
            self.mix.mix(
                now,
                self.pace,
                &mut self.applied,
                &mut own_left[..frames],
                &mut own_right[..frames],
            );
            crate::analysis::tap_grid(&own_left[..frames], &own_right[..frames], ENGINE_RATE);
            crate::analysis::tap_record(&own_left[..frames], &own_right[..frames], ENGINE_RATE);
            for at in 0..frames {
                left[at] += own_left[at];
                right[at] += own_right[at];
            }
        } else {
            self.add_tails(now, self.pace, left, right);
            self.mix.mix(now, self.pace, &mut self.applied, left, right);
        }
        self.chunks += 1;
        for voice in &self.mix.voices {
            if let VoiceAudio::Live(audio) = &voice.audio {
                audio.advance(self.chunks, frames);
            }
        }
        self.clock = Some(
            now + Duration::from_secs_f64(left.len() as f64 * self.pace / f64::from(ENGINE_RATE)),
        );
    }

    /// Adds the fading voices for this chunk, once: a tail is spent by it.
    fn add_tails(&mut self, now: Duration, pace: f64, left: &mut [f32], right: &mut [f32]) {
        for slot in &mut self.tails {
            if let Some(mut tail) = slot.take()
                && let Some(voice) = tail.mix.voices.get(tail.index)
            {
                let gains = (tail.trace.gain, 0.0);
                voice.add(now, pace, gains, &mut tail.trace.grains, left, right);
            }
        }
    }

    pub fn is_silent(&self) -> bool {
        self.clock.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::playhead::{Motion, Playhead, Tick};
    use xhape_project::vj::{Direction, Playback, Region, Tempo};

    fn motion(playback: Playback) -> Motion {
        Motion {
            speed: 1.0,
            direction: Direction::Forward,
            tempo: Tempo::Free,
            region: Region::default(),
            playback,
        }
    }

    fn seconds(frames: u64) -> f64 {
        frames as f64 / f64::from(ENGINE_RATE)
    }

    /// A voice of a video of `length_frames` frames of sound, launched at the origin; the sound is
    /// a ramp: frame i is i * 100.
    fn voice_of(frames: usize, motion: Motion, length_frames: u64) -> GridVoice {
        let samples = (0..frames)
            .flat_map(|i| [((i % 300) as i16) * 100; 2])
            .collect();
        let length = seconds(length_frames);
        let head = Playhead::launch(motion, Tick::default());
        GridVoice {
            key: 0,
            audio: Arc::new(Decoded {
                samples,
                source_rate: ENGINE_RATE,
            })
            .into(),
            course: head.course(Tick::default(), length, 120.0),
            length: Duration::from_secs_f64(length),
            gain: 1.0,
            ramp: None,
            keep_pitch: false,
            watch: 0,
        }
    }

    fn voice(frames: usize, playback: Playback, length_frames: u64) -> GridVoice {
        voice_of(frames, motion(playback), length_frames)
    }

    /// The frame the voice plays `elapsed` frames after the launch, rounded.
    fn frame(voice: &GridVoice, elapsed: u64) -> Option<u64> {
        voice.frame_at(seconds(elapsed)).map(|f| f.round() as u64)
    }

    #[test]
    fn loop_wraps_at_the_video_length() {
        let v = voice(10, Playback::Loop, 4);
        assert_eq!(frame(&v, 3), Some(3));
        assert_eq!(frame(&v, 4), Some(0));
        assert_eq!(frame(&v, 9), Some(1));
    }

    #[test]
    fn once_ends() {
        let v = voice(10, Playback::Once, 4);
        assert_eq!(frame(&v, 3), Some(3));
        assert_eq!(frame(&v, 4), None);
    }

    #[test]
    fn ping_pong_plays_back() {
        let v = voice(10, Playback::PingPong, 4);
        let got: Vec<_> = (0..9).map(|e| frame(&v, e)).collect();
        assert_eq!(got, [0, 1, 2, 3, 4, 3, 2, 1, 0].map(Some).to_vec());
    }

    #[test]
    fn sound_shorter_than_the_video_is_silent_after_it() {
        let v = voice(3, Playback::Loop, 6);
        assert_eq!(frame(&v, 2), Some(2));
        assert_eq!(frame(&v, 3), None);
    }

    #[test]
    fn speed_should_move_the_sound_at_that_rate_and_reverse_play_it_backwards() {
        let fast = voice_of(
            100,
            Motion {
                speed: 2.0,
                ..motion(Playback::Loop)
            },
            40,
        );
        assert_eq!(frame(&fast, 5), Some(10));
        let slow = voice_of(
            100,
            Motion {
                speed: 0.5,
                ..motion(Playback::Loop)
            },
            40,
        );
        assert_eq!(frame(&slow, 10), Some(5));
        let reverse = voice_of(
            100,
            Motion {
                direction: Direction::Reverse,
                ..motion(Playback::Loop)
            },
            40,
        );
        assert_eq!(frame(&reverse, 0), Some(40));
        assert_eq!(frame(&reverse, 10), Some(30));
        let got = reverse.frame_at(seconds(10)).unwrap();
        assert!((got - 30.0).abs() < 1e-3);
    }

    #[test]
    fn the_sound_should_be_interpolated_between_frames_and_silent_while_paused() {
        let slow = voice_of(
            100,
            Motion {
                speed: 0.5,
                ..motion(Playback::Loop)
            },
            100,
        );
        let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
        // From 10 frames in, at half speed: 5, 5.5, 6, 6.5 of the sound.
        slow.add(
            Duration::from_secs_f64(seconds(10)),
            1.0,
            (1.0, 1.0),
            &mut None,
            &mut l,
            &mut r,
        );
        for (i, l) in l.iter().enumerate() {
            let expected = (5.0 + i as f32 * 0.5) * 100.0 * SCALE;
            assert!((l - expected).abs() < 1e-6, "{l} is not {expected}");
        }
        let paused = voice_of(
            100,
            Motion {
                direction: Direction::Pause,
                ..motion(Playback::Loop)
            },
            100,
        );
        let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
        paused.add(Duration::ZERO, 1.0, (1.0, 1.0), &mut None, &mut l, &mut r);
        assert_eq!(l, [0.0; 4]);
        assert_eq!(paused.frame_at(1.0), None);
    }

    #[test]
    fn a_region_should_fold_the_sound_as_it_folds_the_picture() {
        for playback in [Playback::Loop, Playback::Once, Playback::PingPong] {
            for direction in [Direction::Forward, Direction::Reverse] {
                let m = Motion {
                    region: Region {
                        start: 0.25,
                        end: 0.75,
                    },
                    speed: 1.5,
                    direction,
                    ..motion(playback)
                };
                let (frames, length) = (4_800u64, 4_800u64);
                let v = voice_of(frames as usize, m, length);
                let head = Playhead::launch(m, Tick::default());
                for step in 0..400 {
                    let elapsed = step * 40 + 7;
                    let tick: Tick = Duration::from_secs_f64(seconds(elapsed)).into();
                    let picture = head.at(tick, seconds(length));
                    let sound = v.frame_at(seconds(elapsed));
                    match (picture, sound) {
                        (Some(x), Some(frame)) => {
                            assert!(
                                (x * frames as f64 - frame).abs() < 1e-3,
                                "{playback:?} {direction:?} at {elapsed}: {} {frame}",
                                x * frames as f64
                            );
                        }
                        (None, None) => {}
                        both => panic!("{playback:?} {direction:?} at {elapsed}: {both:?}"),
                    }
                }
            }
        }
    }

    #[test]
    fn a_pass_of_beats_should_play_at_the_speed_the_tempo_makes_and_go_on_when_it_changes() {
        let m = Motion {
            tempo: Tempo::Beats { beats: 2 },
            ..motion(Playback::Loop)
        };
        let length = seconds(48_000);
        let head = Playhead::launch(m, Tick::default());
        // 2 beats at 120 bpm last 1 s: half the video in half a second.
        let course = head.course(Tick::default(), length, 120.0);
        assert!((course.rate - 1.0).abs() < 1e-9);
        // The tempo halves after 0.5 s (1 beat counted): the course is built again there.
        let tick = Tick {
            time: Duration::from_millis(500),
            beats: 1.0,
        };
        let slower = head.course(tick, length, 60.0);
        assert!((slower.rate - 0.5).abs() < 1e-9);
        assert_eq!(slower.at(tick.time), course.at(tick.time));
    }

    #[test]
    fn ramp_follows_the_fade() {
        let up = Ramp {
            since: Duration::from_secs(1),
            done: 0.0,
            over: Duration::from_secs(2),
            rising: true,
            level: 1.0,
        };
        assert_eq!(up.at(Duration::ZERO), 0.0);
        assert_eq!(up.at(Duration::from_secs(2)), 0.5);
        assert_eq!(up.at(Duration::from_secs(9)), 1.0);
        let down = Ramp {
            rising: false,
            level: 0.5,
            ..up
        };
        assert_eq!(down.at(Duration::from_secs(1)), 0.5);
        assert_eq!(down.at(Duration::from_secs(2)), 0.25);
        assert_eq!(down.at(Duration::from_secs(9)), 0.0);
    }

    #[test]
    fn mixes_at_the_gain_of_the_voice() {
        let mut v = voice(10, Playback::Loop, 10);
        v.gain = 0.5;
        let (mut l, mut r) = ([1.0f32; 4], [0.0f32; 4]);
        let now = Duration::from_secs_f64(seconds(2));
        v.add(now, 1.0, (v.gain, v.gain), &mut None, &mut l, &mut r);
        // Frames 2..6 of the sound, at half.
        for (i, (l, r)) in l.iter().zip(&r).enumerate() {
            let sound = (2 + i) as f32 * 100.0 * SCALE * 0.5;
            assert!((l - (1.0 + sound)).abs() < 1e-6);
            assert!((r - sound).abs() < 1e-6);
        }
    }

    #[test]
    fn a_fading_voice_gets_quieter_and_a_silent_one_adds_nothing() {
        let mut v = voice(10, Playback::Loop, 10);
        v.ramp = Some(Ramp {
            since: Duration::ZERO,
            done: 0.0,
            over: Duration::from_secs(1),
            rising: false,
            level: 1.0,
        });
        let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
        v.add(
            Duration::from_secs(2),
            1.0,
            (v.gain, v.gain),
            &mut None,
            &mut l,
            &mut r,
        );
        assert_eq!(l, [0.0; 4]);
        v.add(
            Duration::ZERO,
            1.0,
            (v.gain, v.gain),
            &mut None,
            &mut l,
            &mut r,
        );
        assert_eq!(l[0], 0.0, "frame 0 is silent anyway");
        assert!(l[3] > 0.0);
    }

    #[test]
    fn the_player_takes_what_is_set_and_moves_its_clock() {
        let shared = GridAudio::default();
        let mut player = GridPlayer::default();
        player.begin(&shared);
        assert!(player.is_silent());
        shared.set(GridMix {
            origin: Instant::now(),
            voices: vec![voice(1000, Playback::Loop, 1000)],
        });
        player.begin(&shared);
        assert!(!player.is_silent());
        let before = player.clock.unwrap();
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        player.chunk(&mut l, &mut r);
        assert!(player.clock.unwrap() > before);
    }

    #[test]
    fn a_change_of_level_ramps_from_where_the_voice_was() {
        let shared = GridAudio::default();
        let mut player = GridPlayer::default();
        let mut quiet = voice(1000, Playback::Loop, 1000);
        quiet.key = 7;
        quiet.gain = 0.0;
        let mix = |voice: GridVoice| GridMix {
            origin: Instant::now(),
            voices: vec![voice],
        };
        shared.set(mix(quiet.clone()));
        player.begin(&shared);
        assert_eq!((player.applied[0].key, player.applied[0].gain), (7, 0.0));
        let mut loud = quiet;
        loud.gain = 1.0;
        shared.set(mix(loud));
        player.begin(&shared);
        assert_eq!(player.applied[0].gain, 0.0, "carried over, not stepped");
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        player.chunk(&mut l, &mut r);
        assert_eq!(l[0], 0.0);
        assert!(l[63] > l[10] && l[10] > 0.0, "rises across the buffer");
        assert_eq!(player.applied[0].gain, 1.0);
    }

    #[test]
    fn a_jump_should_fade_the_old_place_out_and_the_new_one_in_but_a_steady_voice_should_not() {
        let shared = GridAudio::default();
        let mut player = GridPlayer::default();
        let mix = |voice: GridVoice| GridMix {
            origin: Instant::now(),
            voices: vec![voice],
        };
        let mut steady = voice(48_000, Playback::Loop, 48_000);
        steady.key = 3;
        shared.set(mix(steady.clone()));
        player.begin(&shared);
        // The same course pushed again is no jump.
        shared.set(mix(steady.clone()));
        player.begin(&shared);
        assert!(player.tails.iter().all(Option::is_none));
        assert_eq!(player.applied[0].gain, 1.0);
        // A cue: the course is anchored somewhere else.
        let mut jumped = steady;
        let mut head = Playhead::launch(motion(Playback::Loop), Tick::default());
        head.jump(Tick::default(), 0.5);
        jumped.course = head.course(Tick::default(), 1.0, 120.0);
        shared.set(mix(jumped));
        player.begin(&shared);
        assert!(
            player.tails.iter().any(Option::is_some),
            "old place fades out"
        );
        assert_eq!(player.applied[0].gain, 0.0, "new place fades in");
        let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
        player.chunk(&mut l, &mut r);
        assert!(player.tails.iter().all(Option::is_none), "one chunk");
        assert_eq!(player.applied[0].gain, 1.0);
    }

    #[test]
    fn a_small_drift_bends_the_pace_and_never_past_the_limit() {
        let Steer::Pace { pace, drift } = steer(1.0, 1.02, 0.0) else {
            panic!("a small gap is not a reset");
        };
        assert!(pace > 1.0 && drift > 0.0, "behind the wall: faster");
        let Steer::Pace { pace, .. } = steer(1.0, 0.98, 0.0) else {
            panic!("a small gap is not a reset");
        };
        assert!(pace < 1.0, "ahead of the wall: slower");
        let Steer::Pace { pace, .. } = steer(1.0, 1.2, 0.2) else {
            panic!("under the reset");
        };
        assert!((pace - (1.0 + MAX_PACE)).abs() < 1e-12);
        let Steer::Pace { pace, .. } = steer(1.0, 1.0, 0.0) else {
            panic!("no gap");
        };
        assert_eq!(pace, 1.0);
    }

    #[test]
    fn a_big_gap_starts_the_clock_over() {
        assert_eq!(steer(1.0, 1.3, 0.0), Steer::Reset);
        assert_eq!(steer(1.3, 1.0, 0.0), Steer::Reset);
    }

    #[test]
    fn voices_of_one_streamed_sound_should_each_have_a_reading_slot() {
        let memory = voice(1000, Playback::Loop, 1000);
        let sound = Arc::new(StreamedSound::new(1000));
        let streamed = |key: u64, sound: &Arc<StreamedSound>| GridVoice {
            key,
            audio: Arc::clone(sound).into(),
            ..memory.clone()
        };
        let other = Arc::new(StreamedSound::new(1000));
        // Keys equal modulo 8 and 32.
        let mut mix = GridMix {
            origin: Instant::now(),
            voices: vec![
                streamed(1, &sound),
                memory.clone(),
                streamed(33, &sound),
                streamed(1 + 32 * 8, &other),
                streamed(65, &sound),
            ],
        };
        mix.assign_watches();
        let watches: Vec<_> = mix.voices.iter().map(|v| v.watch).collect();
        assert_eq!(watches, [0, 0, 1, 0, 2]);
        let shared = GridAudio::default();
        let mut player = GridPlayer::default();
        mix.voices.truncate(3);
        shared.set(mix);
        player.begin(&shared);
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        player.chunk(&mut l, &mut r);
        assert_eq!(sound.take_wanted().len(), 2);
    }

    #[test]
    fn a_pace_keeps_the_sound_continuous_across_chunks() {
        let v = voice(48_000, Playback::Loop, 48_000);
        let pace = 1.0 + MAX_PACE;
        let (mut whole, mut r) = ([0.0f32; 128], [0.0f32; 128]);
        v.add(
            Duration::ZERO,
            pace,
            (1.0, 1.0),
            &mut None,
            &mut whole,
            &mut r,
        );
        let (mut first, mut second) = ([0.0f32; 64], [0.0f32; 64]);
        v.add(
            Duration::ZERO,
            pace,
            (1.0, 1.0),
            &mut None,
            &mut first,
            &mut r[..64].to_vec(),
        );
        let next = Duration::from_secs_f64(64.0 * pace / f64::from(ENGINE_RATE));
        v.add(
            next,
            pace,
            (1.0, 1.0),
            &mut None,
            &mut second,
            &mut r[..64].to_vec(),
        );
        for (a, b) in whole.iter().zip(first.iter().chain(&second)) {
            assert!((a - b).abs() < 1e-5, "{a} {b}");
        }
    }

    /// The ramp voice of `frames` frames as a streamed sound whose blocks `loaded` are in place.
    fn streamed_like(memory: &GridVoice, loaded: &[usize]) -> GridVoice {
        let VoiceAudio::Memory(audio) = &memory.audio else {
            unreachable!()
        };
        let sound = Arc::new(StreamedSound::new(audio.frames()));
        for &index in loaded {
            let from = index * crate::streamed::BLOCK_FRAMES * 2;
            let to = (from + crate::streamed::BLOCK_FRAMES * 2).min(audio.samples.len());
            sound.insert(index, audio.samples[from..to].to_vec());
        }
        GridVoice {
            audio: sound.into(),
            ..memory.clone()
        }
    }

    fn rendered(voice: &GridVoice, from: Duration) -> Vec<f32> {
        let (mut left, mut right) = ([0.0f32; 256], [0.0f32; 256]);
        voice.add(from, 1.0, (1.0, 1.0), &mut None, &mut left, &mut right);
        left.to_vec()
    }

    #[test]
    fn a_streamed_voice_should_sound_as_the_one_in_memory_when_its_blocks_are_in_place() {
        use crate::streamed::BLOCK_FRAMES;
        let frames = BLOCK_FRAMES * 2 + 1_000;
        let memory = voice(frames, Playback::Loop, frames as u64);
        let streamed = streamed_like(&memory, &[0, 1, 2]);
        // Across the join of two blocks too.
        for at in [0.0, 0.5, 0.99999, 1.5] {
            let from = Duration::from_secs_f64(at);
            assert_eq!(rendered(&memory, from), rendered(&streamed, from), "{at}");
        }
        let VoiceAudio::Streamed(sound) = &streamed.audio else {
            unreachable!()
        };
        assert_eq!(sound.misses(), 0);
        let reading = sound.take_wanted();
        assert_eq!(reading.len(), 1);
        assert_eq!(reading[0].heading, Heading::Forward);
    }

    #[test]
    fn a_streamed_voice_should_be_silent_where_a_block_is_missing_and_count_it() {
        use crate::streamed::BLOCK_FRAMES;
        let frames = BLOCK_FRAMES * 2;
        let memory = voice(frames, Playback::Loop, frames as u64);
        let streamed = streamed_like(&memory, &[0]);
        let loud = rendered(&streamed, Duration::from_millis(100));
        assert!(loud.iter().any(|x| *x != 0.0));
        let VoiceAudio::Streamed(sound) = &streamed.audio else {
            unreachable!()
        };
        assert_eq!(sound.misses(), 0);
        let silent = rendered(&streamed, Duration::from_millis(1_100));
        assert!(silent.iter().all(|x| *x == 0.0));
        assert_eq!(sound.misses(), 1);
        assert_eq!(sound.take_wanted()[0].block, 1);
    }

    /// Two seconds of a tone of 440 Hz that keeps its pitch, moving as `motion` says.
    fn tone(motion: Motion) -> GridVoice {
        let frames = ENGINE_RATE * 2;
        let samples = (0..frames)
            .flat_map(|frame| {
                let at = f64::from(frame) / f64::from(ENGINE_RATE);
                [((at * 440.0 * std::f64::consts::TAU).sin() * 8_000.0) as i16; 2]
            })
            .collect();
        GridVoice {
            key: 1_234,
            audio: Arc::new(Decoded {
                samples,
                source_rate: ENGINE_RATE,
            })
            .into(),
            keep_pitch: true,
            ..voice_of(1, motion, u64::from(frames))
        }
    }

    /// The left side of `seconds` of `voice`, in chunks of `size` frames.
    fn heard(voice: &GridVoice, seconds: f64, size: usize) -> Vec<f32> {
        let mut grains = None;
        let mut left = vec![0.0; (seconds * f64::from(ENGINE_RATE)) as usize];
        for (at, chunk) in left.chunks_mut(size).enumerate() {
            let now = Duration::from_secs_f64((at * size) as f64 / f64::from(ENGINE_RATE));
            let mut right = vec![0.0; chunk.len()];
            voice.add(now, 1.0, (1.0, 1.0), &mut grains, chunk, &mut right);
        }
        left
    }

    #[test]
    fn a_voice_that_keeps_its_pitch_should_have_it_with_its_level_at_any_speed_and_direction() {
        for (speed, direction) in [
            (0.5, Direction::Forward),
            (0.8, Direction::Forward),
            (1.25, Direction::Forward),
            (2.0, Direction::Forward),
            (1.5, Direction::Reverse),
        ] {
            let motion = Motion {
                speed,
                direction,
                ..motion(Playback::Loop)
            };
            // Longer than the clip lasts at most of the speeds: the loop is in it.
            let sound = heard(&tone(motion), 3.0, MIX_CHUNK);
            let rises = sound.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0);
            let hertz = rises.count() as f64 / 3.0;
            assert!((hertz - 440.0).abs() < 5.0, "{hertz} at {speed}");
            let steepest = 440.0 * std::f32::consts::TAU / ENGINE_RATE as f32 * 8_000.0 * SCALE;
            let step = sound.windows(2).map(|w| (w[1] - w[0]).abs());
            let step = step.fold(0.0, f32::max);
            assert!(step < steepest * 1.1, "a click at {speed}");
            for part in sound.as_chunks::<4_800>().0 {
                let power = part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
                let level = power.sqrt() / (8_000.0 * SCALE / 2f32.sqrt());
                assert!((level - 1.0).abs() < 0.1, "{level} at {speed}");
            }
        }
    }

    #[test]
    fn a_voice_that_keeps_its_pitch_should_sound_as_recorded_at_its_own_speed() {
        let kept = tone(motion(Playback::Once));
        let plain = GridVoice {
            keep_pitch: false,
            ..kept.clone()
        };
        let (kept, plain) = (heard(&kept, 1.0, MIX_CHUNK), heard(&plain, 1.0, MIX_CHUNK));
        for (at, (a, b)) in kept.iter().zip(&plain).enumerate() {
            assert!((a - b).abs() < 2.0 * SCALE, "{a} {b} at {at}");
        }
    }

    #[test]
    fn grains_should_not_depend_on_the_size_of_the_chunks() {
        let fast = tone(Motion {
            speed: 1.3,
            ..motion(Playback::Loop)
        });
        let (long, short) = (heard(&fast, 0.5, 256), heard(&fast, 0.5, 60));
        for (a, b) in long.iter().zip(&short) {
            assert!((a - b).abs() < 0.01, "{a} {b}");
        }
    }

    #[test]
    fn keeping_the_pitch_or_not_should_fade_from_one_sound_to_the_other() {
        let shared = GridAudio::default();
        let mut player = GridPlayer::default();
        let kept = tone(motion(Playback::Loop));
        let mix = |keep_pitch| GridMix {
            origin: Instant::now(),
            voices: vec![GridVoice {
                keep_pitch,
                ..kept.clone()
            }],
        };
        let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
        shared.set(mix(true));
        player.begin(&shared);
        player.chunk(&mut l, &mut r);
        assert!(player.applied[0].grains.is_some());
        // The same voice again goes on with its grains.
        shared.set(mix(true));
        player.begin(&shared);
        assert!(player.applied[0].grains.is_some());
        shared.set(mix(false));
        player.begin(&shared);
        assert!(player.applied[0].grains.is_none());
        assert!(player.tails.iter().any(Option::is_some));
    }

    /// `cargo test --release -p xhape-engine grains_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "a measure, not a check"]
    fn grains_cost() {
        for direction in [Direction::Forward, Direction::Random] {
            let voice = tone(Motion {
                speed: 1.3,
                direction,
                ..motion(Playback::Loop)
            });
            let mut grains = None;
            let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
            let (mut total, mut worst) = (Duration::ZERO, Duration::ZERO);
            for chunk in 0..5_000u64 {
                let now = Duration::from_secs_f64(seconds(chunk * 256));
                let begun = Instant::now();
                voice.add(now, 1.0, (1.0, 1.0), &mut grains, &mut l, &mut r);
                let took = begun.elapsed();
                total += took;
                worst = worst.max(took);
            }
            println!(
                "{direction:?}: {:?} a chunk, {worst:?} the worst",
                total / 5_000
            );
        }
    }
}
