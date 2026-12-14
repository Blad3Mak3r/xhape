//! Playing backwards (and fast backwards) through inter-frame codecs.
//!
//! Such a codec decodes forward only: a picture needs the ones before it, so each reverse frame
//! asked on its own costs a seek to the keyframe and a decode up to it. This keeps a small window
//! of pictures *below* the one being shown, filled forward in short chunks while the player has
//! nothing else to do, so the next frames of a reverse play are already there. Each chunk is one
//! seek and the pictures are decoded in order, which is how the codec is cheap. The window follows
//! the speed asked (a stride of 2 keeps every second picture), is cut as playback passes it, and
//! is bounded in bytes per player and for all players together.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::decode::{Frame, VideoError, VideoFile};

/// The widest step between two requests still read as a reverse play: faster than this is a jump.
const MAX_JUMP: u64 = 64;
/// The widest lattice: faster than this keeps every 8th picture.
const MAX_STRIDE: u64 = 8;
/// Shortest time the speed is measured over.
const SPEED_WINDOW: Duration = Duration::from_millis(150);
/// Pictures decoded synchronously on a miss, so playback resumes at once.
const FIRST_FILL: u64 = 12;
/// The most pictures one background chunk decodes. A chunk costs a seek and a decode from the
/// keyframe before it, so the bigger it is, the less of the file is decoded twice: it takes all the
/// room the budget leaves, once the window has run low.
const CHUNK: u64 = 48;
/// Bytes one player may hold, and all players together.
const PLAYER_BUDGET: usize = 192 << 20;
const TOTAL_BUDGET: usize = 384 << 20;

/// Bytes held by every window, to bound them together.
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Whether `codec` decodes forward only, so that going back costs a seek and a decode.
pub(crate) fn interframe(codec: &str) -> bool {
    matches!(
        codec,
        "h264" | "hevc" | "vp8" | "vp9" | "av1" | "mpeg4" | "mpeg2video"
    )
}

fn weight(frame: &Frame) -> usize {
    frame.rgba.len() + frame.texture.as_ref().map_or(0, |(_, planes)| planes.len())
}

/// The pictures ready below the one a player shows, and the chunk being decoded for more.
pub(crate) struct Reverse {
    window: BTreeMap<u64, Frame>,
    bytes: usize,
    budget: usize,
    last: Option<u64>,
    stride: u64,
    /// Where and when the speed measurement started, and the clip's pictures a second.
    anchor: Option<(Instant, u64)>,
    fps: f64,
    /// Bytes of one picture, to turn the budget into a count.
    unit: usize,
    /// A chunk under way: the positions still to decode (ascending) and what was decoded.
    fill: Option<(Vec<u64>, Vec<Frame>)>,
    /// Off for pictures that live in the GPU, and after a failure.
    enabled: bool,
}

impl Reverse {
    pub(crate) fn new(fps: f64) -> Self {
        Self::with_budget(PLAYER_BUDGET, fps)
    }

    pub(crate) fn with_budget(budget: usize, fps: f64) -> Self {
        Self {
            window: BTreeMap::new(),
            bytes: 0,
            budget,
            last: None,
            stride: 1,
            anchor: None,
            fps,
            unit: 0,
            fill: None,
            enabled: true,
        }
    }

    /// Frames held, for tests and the log.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.window.len()
    }

    /// Lets go of every picture.
    pub(crate) fn clear(&mut self) {
        self.release();
        self.last = None;
    }

    fn release(&mut self) {
        RESERVED.fetch_sub(self.bytes, Ordering::Relaxed);
        self.bytes = 0;
        self.window.clear();
        self.fill = None;
    }

    /// Keeps `frame` when the budgets allow it.
    fn keep(&mut self, frame: Frame) -> bool {
        if frame.shared.is_some() {
            self.enabled = false;
            return false;
        }
        let size = weight(&frame);
        if self.bytes + size > self.budget {
            return false;
        }
        let reserved = RESERVED.try_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
            (held + size <= TOTAL_BUDGET).then_some(held + size)
        });
        if reserved.is_err() {
            return false;
        }
        self.bytes += size;
        self.unit = size;
        if let Some(old) = self.window.insert(frame.index, frame) {
            let old = weight(&old);
            self.bytes -= old;
            RESERVED.fetch_sub(old, Ordering::Relaxed);
        }
        true
    }

    /// Serves `index` from the window, or fills it. `None` when this is not a reverse play and
    /// the file should decode the frame itself.
    pub(crate) fn read(
        &mut self,
        file: &mut VideoFile,
        index: u64,
    ) -> Option<Result<Frame, VideoError>> {
        let previous = self.last.replace(index);
        let backwards = previous.is_some_and(|before| index < before && before - index <= MAX_JUMP);
        if !backwards || !self.enabled {
            if !self.window.is_empty() {
                self.release();
            }
            self.anchor = None;
            self.stride = 1;
            return None;
        }
        // The speed asked is how far the clock moves in a second, whatever the decoder keeps up
        // with: the lattice of pictures kept follows it (1 at normal speed, 2 at double...).
        match self.anchor {
            None => self.anchor = Some((Instant::now(), index)),
            Some((since, from)) if since.elapsed() >= SPEED_WINDOW => {
                let pictures = from.saturating_sub(index) as f64 / since.elapsed().as_secs_f64();
                let speed = (pictures / self.fps.max(1.0)).round();
                self.stride = (speed as u64).clamp(1, MAX_STRIDE);
                self.anchor = Some((Instant::now(), index));
            }
            Some(_) => {}
        }
        let stride = self.stride;
        let near = self
            .window
            .range(..=index)
            .next_back()
            .map(|(&at, _)| at)
            .filter(|&at| index - at < stride);
        if let Some(at) = near
            && let Some(frame) = self.window.remove(&at)
        {
            self.bytes -= weight(&frame);
            RESERVED.fetch_sub(weight(&frame), Ordering::Relaxed);
            // Everything above is behind the playback now.
            let above = self.window.split_off(&at);
            let freed: usize = above.values().map(weight).sum();
            self.bytes -= freed;
            RESERVED.fetch_sub(freed, Ordering::Relaxed);
            return Some(Ok(frame));
        }
        // A miss: what is kept is not below this picture. Decode a few forward and show the last.
        self.release();
        let positions = (0..FIRST_FILL)
            .rev()
            .map(|k| k * stride)
            .filter(|&back| back <= index)
            .map(|back| index - back);
        let mut shown = None;
        for position in positions {
            match file.frame(position) {
                Ok(frame) if position == index => shown = Some(frame),
                Ok(frame) => {
                    self.keep(frame);
                }
                Err(err) => return Some(Err(err)),
            }
        }
        shown.map(Ok)
    }

    /// One picture of look-ahead work. `false` when there is none to do (or no room), so the
    /// caller can wait for a request.
    pub(crate) fn prefetch(&mut self, file: &mut VideoFile) -> bool {
        if !self.enabled || self.last.is_none() {
            return false;
        }
        let Some(&lowest) = self.window.keys().next() else {
            return false;
        };
        if self.fill.is_none() {
            let room = (self.budget - self.bytes.min(self.budget)) / self.unit.max(1);
            let most = self.budget / self.unit.max(1);
            // Wait until the window has run low: a small chunk decodes the same stretch again.
            if lowest == 0 || room == 0 || self.window.len() * 2 > most.max(2) {
                return false;
            }
            let chunk = u64::try_from(room).unwrap_or(CHUNK).min(CHUNK);
            let mut positions: Vec<u64> = (1..=chunk)
                .map(|k| k * self.stride)
                .take_while(|&back| back <= lowest)
                .map(|back| lowest - back)
                .collect();
            positions.reverse();
            if positions.is_empty() {
                return false;
            }
            self.fill = Some((positions, Vec::new()));
        }
        let Some((positions, done)) = self.fill.as_mut() else {
            return false;
        };
        let position = positions[done.len()];
        match file.frame(position) {
            Ok(frame) => done.push(frame),
            Err(_) => {
                self.fill = None;
                self.enabled = false;
                return false;
            }
        }
        if done.len() == positions.len() {
            let frames = self
                .fill
                .take()
                .map(|(_, frames)| frames)
                .unwrap_or_default();
            for frame in frames {
                if !self.keep(frame) {
                    break;
                }
            }
        }
        true
    }
}

impl Drop for Reverse {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn clip() -> VideoFile {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gray25.mp4");
        VideoFile::open(&path).expect("the fixture opens")
    }

    /// Plays 49 down to 0 at `stride`, serving each frame as the player does.
    fn play(stride: u64, reverse: &mut Reverse, file: &mut VideoFile) -> Vec<(u64, Frame)> {
        let mut shown = Vec::new();
        let mut index = 49;
        loop {
            let frame = match reverse.read(file, index) {
                Some(frame) => frame.expect("a frame"),
                None => file.frame(index).expect("a frame"),
            };
            shown.push((index, frame));
            // The player has time between two requests to look ahead.
            for _ in 0..3 {
                reverse.prefetch(file);
            }
            match index.checked_sub(stride) {
                Some(next) => index = next,
                None => return shown,
            }
        }
    }

    #[test]
    fn reverse_play_is_frame_exact_at_every_stride() {
        for stride in [1, 2, 4] {
            let mut plain = clip();
            let (mut file, mut reverse) = (clip(), Reverse::new(25.0));
            for (index, frame) in play(stride, &mut reverse, &mut file) {
                assert_eq!(frame.index, index, "stride {stride}");
                assert_eq!(frame, plain.frame(index).unwrap(), "stride {stride}");
            }
        }
    }

    #[test]
    fn looking_ahead_needs_fewer_seeks_than_asking_one_by_one() {
        let mut one_by_one = clip();
        for index in (0..50).rev() {
            one_by_one.frame(index).unwrap();
        }
        let (plain, _) = one_by_one.take_decode_work();
        let (mut file, mut reverse) = (clip(), Reverse::new(25.0));
        play(1, &mut reverse, &mut file);
        let (ahead, _) = file.take_decode_work();
        assert!(ahead < plain, "{ahead} seeks against {plain}");
    }

    #[test]
    fn the_window_stays_within_its_budget_and_is_released() {
        let mut file = clip();
        let one = weight(&file.frame(0).unwrap());
        let mut reverse = Reverse::with_budget(one * 3, 25.0);
        let mut index = 49;
        while index > 10 {
            reverse.read(&mut file, index);
            for _ in 0..20 {
                reverse.prefetch(&mut file);
            }
            assert!(reverse.bytes <= one * 3);
            index -= 1;
        }
        reverse.clear();
        assert_eq!(reverse.len(), 0);
        assert_eq!(reverse.bytes, 0);
    }

    #[test]
    fn going_forward_is_left_to_the_file() {
        let (mut file, mut reverse) = (clip(), Reverse::new(25.0));
        assert!(reverse.read(&mut file, 10).is_none());
        assert!(reverse.read(&mut file, 11).is_none());
        assert!(reverse.read(&mut file, 30).is_none());
    }
}
