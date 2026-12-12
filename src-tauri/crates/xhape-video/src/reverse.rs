//! A bounded window of decoded pictures, used only by the asynchronous player on reverse
//! interframe playback. Decode forward once and serve the previous pictures by exact index.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::decode::{Decoding, Frame, VideoError, VideoFile};

const PLAYER_BYTES: usize = 192 * 1024 * 1024;
const TOTAL_BYTES: usize = 512 * 1024 * 1024;
const MAX_FRAMES: usize = 48;
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Only independently owned CPU buffers can be cached: retaining decoder-owned GPU surfaces
/// could exhaust the hardware decoder's pool. Keep their packed YUV format, not expanded RGBA.
fn bytes(frame: &Frame) -> Option<usize> {
    if frame.shared.is_some() {
        return None;
    }
    let bytes = frame.rgba.len() + frame.texture.as_ref().map_or(0, |(_, data)| data.len());
    (bytes > 0).then_some(bytes)
}

#[derive(Default)]
pub(crate) struct ReverseBuffer {
    frames: Vec<Frame>,
    bytes: usize,
}

pub(crate) struct Read {
    pub frame: Result<Frame, VideoError>,
    pub transfer_nanos: u64,
    pub hit: bool,
    pub refill: bool,
}

impl Read {
    fn direct(file: &mut VideoFile, index: u64) -> Self {
        let frame = file.frame(index);
        Self {
            frame,
            transfer_nanos: file.transfer_nanos(),
            hit: false,
            refill: false,
        }
    }
}

impl ReverseBuffer {
    pub(crate) fn clear(&mut self) {
        if self.bytes != 0 {
            self.frames.clear();
            RESERVED.fetch_sub(std::mem::take(&mut self.bytes), Ordering::Relaxed);
        }
    }

    fn store(&mut self, frame: Frame) -> bool {
        let Some(bytes) = bytes(&frame) else {
            return false;
        };
        if bytes > PLAYER_BYTES.saturating_sub(self.bytes) || self.frames.len() >= MAX_FRAMES {
            return false;
        }
        if RESERVED
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes)
                    .filter(|total| *total <= TOTAL_BYTES)
            })
            .is_err()
        {
            return false;
        }
        self.bytes += bytes;
        self.frames.push(frame);
        true
    }

    pub(crate) fn read(
        &mut self,
        file: &mut VideoFile,
        index: u64,
        previous: Option<&Frame>,
    ) -> Read {
        let supported = matches!(file.info().codec.as_str(), "h264" | "hevc")
            && file.decoding() != Decoding::Hardware("d3d12va");
        let backwards = previous.is_some_and(|frame| index < frame.index);
        if !supported || !backwards || index >= file.info().frames {
            self.clear();
            return Read::direct(file, index);
        }
        if let Some(frame) = self.frames.iter().find(|frame| frame.index == index) {
            return Read {
                frame: Ok(frame.clone()),
                transfer_nanos: 0,
                hit: true,
                refill: false,
            };
        }

        self.clear();
        let Some(previous) = previous else {
            return Read::direct(file, index);
        };
        let Some(frame_bytes) = bytes(previous) else {
            return Read::direct(file, index);
        };
        let available = TOTAL_BYTES
            .saturating_sub(RESERVED.load(Ordering::Relaxed))
            .min(PLAYER_BYTES);
        let capacity = (available / frame_bytes).min(MAX_FRAMES) as u64;
        // A sparse scrub or a budget too small for the next step cannot benefit from a refill.
        if capacity < 2 || previous.index - index > capacity || index == 0 {
            return Read::direct(file, index);
        }

        let mut transfer_nanos = 0u64;
        // The last frame requested is returned separately; the budget is for earlier pictures.
        // On VFR streams VideoFile resolves timestamp gaps as usual, including in the cache.
        for at in index.saturating_sub(capacity)..index {
            let frame = file.frame(at);
            transfer_nanos = transfer_nanos.saturating_add(file.transfer_nanos());
            if !frame.is_ok_and(|frame| self.store(frame)) {
                // Memory contention, a hardware path change or an unreadable intermediate frame:
                // fall back to the exact requested picture, not an unrelated cached one.
                self.clear();
                break;
            }
        }
        let mut read = Read::direct(file, index);
        read.transfer_nanos = read.transfer_nanos.saturating_add(transfer_nanos);
        read.refill = true;
        if read.frame.is_err() {
            self.clear();
        }
        read
    }
}

impl Drop for ReverseBuffer {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reverse_buffer_preserves_exact_pictures_and_reduces_seeks() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gray25.mp4");
        for stride in [1, 2, 4] {
            let mut plain = VideoFile::open(&path).unwrap();
            let mut buffered = VideoFile::open(&path).unwrap();
            let mut cache = ReverseBuffer::default();
            let mut previous = None;
            let mut hits = 0;
            for index in (0..50u64).rev().step_by(stride) {
                let expected = plain.frame(index).unwrap();
                let read = cache.read(&mut buffered, index, previous.as_ref());
                hits += usize::from(read.hit);
                let actual = read.frame.unwrap();
                assert_eq!(actual.index, index);
                assert_eq!(actual.rgba(), expected.rgba());
                assert!(cache.bytes <= PLAYER_BYTES);
                assert!(cache.frames.len() <= MAX_FRAMES);
                previous = Some(actual);
            }
            let (plain_seeks, plain_pictures) = plain.take_decode_work();
            let (buffered_seeks, buffered_pictures) = buffered.take_decode_work();
            assert!(hits > 0, "stride {stride}");
            assert!(buffered_seeks * 2 < plain_seeks, "stride {stride}");
            assert!(buffered_pictures < plain_pictures, "stride {stride}");
            // Reverse loop wrap, forward direction change, random jump and end-of-file.
            for index in [49, 45, 41, 5, 6, 12, 49, 48, 0] {
                let expected = plain.frame(index).unwrap();
                let actual = cache
                    .read(&mut buffered, index, previous.as_ref())
                    .frame
                    .unwrap();
                assert_eq!(actual.index, index);
                assert_eq!(actual.rgba(), expected.rgba());
                previous = Some(actual);
            }
            assert!(matches!(
                cache.read(&mut buffered, 50, previous.as_ref()).frame,
                Err(VideoError::PastEnd { .. })
            ));
            cache.clear();
            assert_eq!(cache.bytes, 0);
            assert!(cache.frames.is_empty());
        }
    }

    #[test]
    fn reverse_buffer_caps_the_number_of_retained_frames() {
        let mut cache = ReverseBuffer::default();
        for index in 0..MAX_FRAMES as u64 {
            assert!(cache.store(Frame {
                index,
                width: 4,
                height: 4,
                rgba: vec![0; 64].into(),
                texture: None,
                shared: None,
                alpha: false,
            }));
        }
        assert!(!cache.store(cache.frames[0].clone()));
        assert_eq!(cache.bytes, MAX_FRAMES * 64);
        cache.clear();
        assert_eq!(cache.bytes, 0);
        assert!(cache.frames.is_empty());
    }

    #[test]
    fn reverse_buffer_does_not_store_empty_frames() {
        let mut cache = ReverseBuffer::default();
        assert!(!cache.store(Frame {
            index: 0,
            width: 4,
            height: 4,
            rgba: Default::default(),
            texture: None,
            shared: None,
            alpha: false,
        }));
        assert_eq!(cache.bytes, 0);
    }
}
