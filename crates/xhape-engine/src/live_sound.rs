//! Sound that arrives while it plays, for the VJ grid: a thread of the app writes what an NDI source
//! sends into a [`LiveSound`], a short queue, and the audio callback reads it at the pace of its own
//! device. The writer keeps the queue as full as [`LiveSound::wanted`] asks, so the device is the clock.
//!
//! Several voices may play one sound in the same chunk, as a clip on two layers does: they all read
//! the same place, and the callback moves it on once, with [`LiveSound::advance`].

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Frames the queue holds: a third of a second at the engine's rate.
const CAPACITY: usize = 1 << 14;
/// Frames kept waiting at first: 40 ms, more than the buffer of a common device and a late writer take.
const START: usize = 1_920;
/// How much more is kept each time the callback found too little, and the most.
const STEP: usize = 480;
const MOST: usize = 9_600;

/// A queue of stereo sound with one writer and the audio callback as its only reader.
#[derive(Debug)]
pub struct LiveSound {
    frames: Box<[[AtomicU32; 2]]>,
    /// Frames written and read since the start; the difference is what waits.
    written: AtomicU64,
    read: AtomicU64,
    /// The chunk of the callback that read last.
    chunk: AtomicU64,
    /// Frames to keep waiting.
    target: AtomicUsize,
}

impl Default for LiveSound {
    fn default() -> Self {
        Self {
            frames: (0..CAPACITY).map(|_| Default::default()).collect(),
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            chunk: AtomicU64::new(0),
            target: AtomicUsize::new(START),
        }
    }
}

impl LiveSound {
    fn waiting(&self) -> usize {
        let read = self.read.load(Ordering::Acquire);
        self.written.load(Ordering::Acquire).saturating_sub(read) as usize
    }

    /// How many frames the writer should add now.
    pub fn wanted(&self) -> usize {
        self.target
            .load(Ordering::Relaxed)
            .saturating_sub(self.waiting())
    }

    /// Adds `planar`, every left sample and then every right one; what does not fit is dropped. Only for
    /// the one writer.
    pub fn write(&self, planar: &[f32]) {
        let (left, right) = planar.split_at(planar.len() / 2);
        let written = self.written.load(Ordering::Relaxed);
        let count = left.len().min(CAPACITY - self.waiting().min(CAPACITY));
        for (at, (l, r)) in left.iter().zip(right).take(count).enumerate() {
            let slot = &self.frames[(written as usize + at) % CAPACITY];
            slot[0].store(l.to_bits(), Ordering::Relaxed);
            slot[1].store(r.to_bits(), Ordering::Relaxed);
        }
        self.written
            .store(written + count as u64, Ordering::Release);
    }

    /// Adds the next frames to `left` and `right`, the gain moving linearly from `from` to `to`; silent
    /// where they have not arrived. For the callback.
    pub(crate) fn add(&self, (from, to): (f32, f32), left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        let read = self.read.load(Ordering::Relaxed) as usize;
        for at in 0..frames.min(self.waiting()) {
            let gain = from + (to - from) * (at as f32 / frames as f32);
            let slot = &self.frames[(read + at) % CAPACITY];
            left[at] += f32::from_bits(slot[0].load(Ordering::Relaxed)) * gain;
            right[at] += f32::from_bits(slot[1].load(Ordering::Relaxed)) * gain;
        }
    }

    /// Moves past the `frames` that the voices of chunk `chunk` read; once for each chunk, however many
    /// voices say it. For the callback.
    pub(crate) fn advance(&self, chunk: u64, frames: usize) {
        if self.chunk.swap(chunk, Ordering::Relaxed) == chunk {
            return;
        }
        let waiting = self.waiting();
        // Before anything arrives there is nothing to be late.
        if waiting < frames && self.written.load(Ordering::Relaxed) > 0 {
            let target = self.target.load(Ordering::Relaxed);
            self.target
                .store((target + STEP).min(MOST), Ordering::Relaxed);
        }
        self.read
            .fetch_add(frames.min(waiting) as u64, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_voices_should_hear_the_same_frames_and_move_on_once() {
        let sound = LiveSound::default();
        assert_eq!(sound.wanted(), START);
        sound.write(&[0.1, 0.2, 0.3, 0.4, -0.1, -0.2, -0.3, -0.4]);
        assert_eq!(sound.wanted(), START - 4);
        for _ in 0..2 {
            let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
            sound.add((1.0, 1.0), &mut left, &mut right);
            sound.advance(1, 2);
            // The second voice of a chunk is mixed before any moves on; here it is the next chunk's.
            assert!(left[0] > 0.0 && right[0] == -left[0]);
        }
        assert_eq!(sound.wanted(), START - 2, "moved once");
    }

    #[test]
    fn a_late_writer_should_be_silence_and_have_more_kept_next_time() {
        let sound = LiveSound::default();
        sound.advance(1, 64);
        assert_eq!(sound.wanted(), START, "nothing had arrived yet");
        sound.write(&[0.5; 4]);
        let (mut left, mut right) = ([0.0; 4], [0.0; 4]);
        sound.add((1.0, 1.0), &mut left, &mut right);
        assert_eq!(left, [0.5, 0.5, 0.0, 0.0]);
        sound.advance(2, 4);
        assert_eq!(sound.wanted(), START + STEP);
    }
}
