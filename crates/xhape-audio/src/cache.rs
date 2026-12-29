use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::decode::Decoded;
use super::stretch::stretched;
use xhape_project::Speed;

/// Decoded audio retained up to 256 MiB. Playback keeps independent Arc owners.
#[derive(Debug)]
pub struct AudioCache {
    items: Mutex<Entries>,
    budget: usize,
}
#[derive(Debug, Default)]
struct Entries {
    items: HashMap<String, (Arc<Decoded>, u64)>,
    /// How many samples each asset lasts, kept when its audio is let go.
    frames: HashMap<String, u64>,
    tick: u64,
    bytes: usize,
}

impl Default for AudioCache {
    fn default() -> Self {
        Self::with_budget(256 * 1024 * 1024)
    }
}
pub type SharedAudio = Arc<AudioCache>;
impl AudioCache {
    pub fn with_budget(budget: usize) -> Self {
        Self {
            items: Mutex::new(Entries::default()),
            budget,
        }
    }
    pub fn get(&self, asset_id: &str) -> Option<Arc<Decoded>> {
        let mut entries = self.lock();
        entries.tick = entries.tick.wrapping_add(1);
        let tick = entries.tick;
        entries.items.get_mut(asset_id).map(|(audio, seen)| {
            *seen = tick;
            Arc::clone(audio)
        })
    }
    /// The audio of the asset at `speed` (see [`stretched`]), working it out from `decoded` the first time.
    pub fn at_speed(&self, asset_id: &str, decoded: Arc<Decoded>, speed: Speed) -> Arc<Decoded> {
        if speed == Speed::default() {
            return decoded;
        }
        let key = format!("{asset_id}@{}", speed.ratio());
        if let Some(audio) = self.get(&key) {
            return audio;
        }
        let audio = Arc::new(stretched(&decoded, speed));
        self.insert(&key, Arc::clone(&audio));
        audio
    }
    /// How many samples the asset lasts at the engine rate, once it was decoded or its waveform read.
    pub fn frames(&self, asset_id: &str) -> Option<u64> {
        self.lock().frames.get(asset_id).copied()
    }
    pub fn remember_frames(&self, asset_id: &str, frames: u64) {
        self.lock().frames.insert(asset_id.to_owned(), frames);
    }
    pub fn insert(&self, asset_id: &str, decoded: Arc<Decoded>) {
        let mut entries = self.lock();
        entries
            .frames
            .insert(asset_id.to_owned(), decoded.frames() as u64);
        if let Some((old, _)) = entries.items.remove(asset_id) {
            entries.bytes -= old.samples.len() * size_of::<i16>();
        }
        let bytes = decoded.samples.len() * size_of::<i16>();
        if bytes > self.budget {
            return;
        }
        while entries.bytes + bytes > self.budget {
            let Some(oldest) = entries
                .items
                .iter()
                .min_by_key(|(_, (_, tick))| tick)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            if let Some((old, _)) = entries.items.remove(&oldest) {
                entries.bytes -= old.samples.len() * size_of::<i16>();
            }
        }
        entries.tick = entries.tick.wrapping_add(1);
        let tick = entries.tick;
        entries.items.insert(asset_id.to_owned(), (decoded, tick));
        entries.bytes += bytes;
    }
    pub fn retained_bytes(&self) -> usize {
        self.lock().bytes
    }
    pub fn clear(&self) {
        *self.lock() = Entries::default();
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Entries> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded() -> Arc<Decoded> {
        Arc::new(Decoded {
            samples: vec![0; 4],
            source_rate: 48_000,
        })
    }

    #[test]
    fn get_should_return_what_was_inserted() {
        let cache = AudioCache::default();
        let audio = decoded();
        cache.insert("a1", Arc::clone(&audio));
        assert!(Arc::ptr_eq(&cache.get("a1").unwrap(), &audio));
        assert!(cache.get("a2").is_none());
    }

    #[test]
    fn audio_at_another_speed_should_be_worked_out_once() {
        let cache = AudioCache::default();
        let audio = decoded();
        let half = Speed::near(0.5);
        let slow = cache.at_speed("a1", Arc::clone(&audio), half);
        assert_eq!(slow.frames(), 4);
        assert!(Arc::ptr_eq(
            &slow,
            &cache.at_speed("a1", Arc::clone(&audio), half)
        ));
        let same = cache.at_speed("a1", Arc::clone(&audio), Speed::default());
        assert!(Arc::ptr_eq(&same, &audio));
    }

    #[test]
    fn clear_should_forget_every_asset() {
        let cache = AudioCache::default();
        cache.insert("a1", decoded());
        cache.clear();
        assert!(cache.get("a1").is_none());
    }

    #[test]
    fn cache_evicts_least_recently_used_without_invalidating_playback() {
        let cache = AudioCache::with_budget(16);
        let playing = decoded();
        cache.insert("playing", Arc::clone(&playing));
        cache.insert("second", decoded());
        cache.get("second").unwrap();
        cache.insert("third", decoded());
        assert!(cache.get("playing").is_none());
        assert!(cache.get("second").is_some());
        assert_eq!(playing.samples, vec![0; 4]);
        assert_eq!(cache.retained_bytes(), 16);
        assert_eq!(cache.frames("playing"), Some(2), "its length is kept");
        cache.clear();
        assert_eq!(cache.frames("playing"), None);
        assert_eq!(cache.retained_bytes(), 0);
        assert_eq!(playing.frames(), 2);
    }

    #[test]
    fn oversized_replacement_does_not_exceed_retained_budget() {
        let cache = AudioCache::with_budget(8);
        cache.insert("same", decoded());
        cache.insert(
            "same",
            Arc::new(Decoded {
                samples: vec![0; 100],
                source_rate: 48_000,
            }),
        );
        assert!(cache.get("same").is_none());
        assert_eq!(cache.retained_bytes(), 0);
    }
}
