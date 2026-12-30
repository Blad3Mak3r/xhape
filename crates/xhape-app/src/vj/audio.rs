use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::SharedGrid;
use super::live_sound;
use super::stream::{self, Found};
use crate::progress::Stage;
use crate::transport::SharedOutput;
use crate::video::SharedProbes;
use crate::{App, Events, SharedSession};
use xhape_engine::grid_audio::{GridMix, GridVoice, Ramp, VoiceAudio};
use xhape_project::VideoAsset;
use xhape_project::generator::{Generator, LiveSource};
use xhape_project::playhead::{Playhead, Tick};
use xhape_project::vj::Vj;
use xhape_project::vj_modulation::Clock;

use crate::modulation::SharedModulation;

/// The videos whose sound is being prepared now.
static LOADING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Held while a video's sound is prepared, so only one is at a time.
static DECODING: Mutex<()> = Mutex::new(());

/// What building the grid's sound needs of the app, which a thread that prepares a video's sound
/// keeps to refresh it afterwards.
#[derive(Clone)]
pub(crate) struct Sound {
    events: Events,
    session: SharedSession,
    output: SharedOutput,
    grid: SharedGrid,
    modulation: SharedModulation,
    probes: SharedProbes,
}

impl App {
    pub(crate) fn vj_sound(&self) -> Sound {
        Sound {
            events: self.events().clone(),
            session: Arc::clone(self.session()),
            output: Arc::clone(self.output()),
            grid: Arc::clone(self.grid()),
            modulation: Arc::clone(self.modulation()),
            probes: Arc::clone(self.video_probes()),
        }
    }

    /// Rebuilds the grid's sound and gives it to the running output, if there is one (see
    /// [`Sound::refresh`]). Called when what plays, a level or a tempo changes.
    pub fn vj_refresh_sound(&self) {
        self.vj_sound().refresh();
    }

    /// Opens the sound of a video when it is added to the grid and reads its start and end, so its
    /// clips play with it the first time they launch. Never fails: a video that cannot be read is
    /// reported by its probe.
    pub fn vj_prepare_sound(&self, asset: &VideoAsset) {
        self.vj_sound().prepare_now(asset);
    }

    /// Whether a prepared video has a playable audio stream.
    pub fn vj_has_audio(&self, asset: &str) -> bool {
        matches!(stream::get(asset), Found::Sound(_))
    }
}

impl Sound {
    /// Rebuilds the grid's sound and gives it to the running output, if there is one. Never waits
    /// for a video: one not decoded yet is decoded on a thread of its own, which calls this again.
    pub(crate) fn refresh(&self) {
        if self
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            return;
        }
        let mix = self.build();
        if let Some(running) = self
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            running.set_grid_audio(mix);
        }
    }

    fn build(&self) -> GridMix {
        let session = &self.session;
        // A video that left the project takes its streamed sound with it.
        stream::retain(|id| {
            let asset = session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .video_copy(id)?;
            // A linked video may have been relinked; an embedded one stays where it was copied.
            Some(asset.link.map(|link| PathBuf::from(link.path)))
        });
        let vj = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .grid_shared();
        // The grid as it sounds now: a layer's volume or master may be modulated.
        let bpm = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tempo_bpm();
        let mut grid = self.grid.lock().unwrap_or_else(PoisonError::into_inner);
        let mut mix = GridMix {
            origin: grid.origin(),
            voices: Vec::new(),
        };
        let Some(vj) = vj else {
            return mix;
        };
        let tick = grid.tick(&vj, bpm, &|id| self.probes.probed(id));
        let now = tick.time;
        let clock = Clock {
            seconds: now.as_secs_f64(),
            beats: tick.beats,
        };
        let stored = vj;
        let vj = self.modulation.apply(&stored, clock, || {
            grid.play.launches(&stored, tick, &self.probes.lengths())
        });
        for (layer_id, launched) in grid.play.playing() {
            let Some(layer) = vj.layers.iter().find(|l| &l.id == layer_id) else {
                continue;
            };
            let gain = grid.play.sound_level(&vj, layer);
            let fade = launched.fading(now);
            let ramp = |rising, level| {
                fade.map(|fade| Ramp {
                    since: fade.since,
                    done: fade.done,
                    over: fade.over,
                    rising,
                    level,
                })
            };
            let leaving = fade.and_then(|fade| fade.from.as_ref());
            let entering = launched
                .clip
                .as_deref()
                .zip(launched.head.as_ref())
                .map(|(clip, head)| (clip, launched.at, head, true, 1.0));
            let leaving =
                leaving.map(|left| (left.clip.as_str(), left.at, &left.head, false, left.level));
            for (clip, at, head, rising, level) in entering.into_iter().chain(leaving) {
                let moving = Moving { head, tick, bpm };
                if let Some(voice) = self.voice(&vj, clip, moving, gain).map(|voice| GridVoice {
                    key: key(layer_id, clip, at),
                    ramp: ramp(rising, level),
                    ..voice
                }) {
                    mix.voices.push(voice);
                }
            }
        }
        let live = mix.voices.iter().filter_map(|voice| match &voice.audio {
            VoiceAudio::Live(sound) => Some(Arc::clone(sound)),
            _ => None,
        });
        live_sound::keep(&live.collect::<Vec<_>>());
        mix
    }
}

/// What tells a clip launched on a layer apart from another, whatever its level.
fn key(layer: &str, clip: &str, at: Duration) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (layer, clip, at.as_nanos()).hash(&mut hasher);
    hasher.finish()
}

/// Where a clip is on the grid's clock, and the tempo, which a voice follows.
#[derive(Clone, Copy)]
struct Moving<'a> {
    head: &'a Playhead,
    tick: Tick,
    bpm: f64,
}

impl Sound {
    /// The sound of `clip`; `None` for a clip without sound, or until its video is opened and the
    /// start and end of its sound are read.
    fn voice(&self, vj: &Vj, clip: &str, moving: Moving<'_>, gain: f32) -> Option<GridVoice> {
        let (_, clip) = vj.find_clip(clip)?;
        if let Some(generator) = &clip.generator {
            let Generator::LiveInput {
                device,
                sound: true,
                ..
            } = generator
            else {
                return None;
            };
            let LiveSource::Ndi(name) = LiveSource::of(device) else {
                return None;
            };
            return Some(GridVoice {
                key: 0,
                audio: VoiceAudio::Live(live_sound::listen(name)),
                course: moving.head.course(moving.tick, 0.0, moving.bpm),
                length: Duration::ZERO,
                gain,
                ramp: None,
                keep_pitch: false,
                watch: 0,
            });
        }
        if clip.audio_removed {
            return None;
        }
        let asset = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_copy(&clip.asset)?;
        let Some(probe) = self.probes.probed(&asset.id) else {
            self.prepare(&asset);
            return None;
        };
        if probe.still || probe.rate_num == 0 {
            return None;
        }
        let audio = match stream::get(&asset.id) {
            Found::Sound(sound) => sound,
            Found::Silent => return None,
            Found::Unknown => {
                self.prepare(&asset);
                return None;
            }
        };
        let length = probe.frames as f64 * f64::from(probe.rate_den) / f64::from(probe.rate_num);
        Some(GridVoice {
            key: 0,
            audio: audio.into(),
            course: moving.head.course(moving.tick, length, moving.bpm),
            length: Duration::from_secs_f64(length),
            gain,
            ramp: None,
            keep_pitch: clip.keep_pitch,
            watch: 0,
        })
    }

    /// Opens a video's sound on a thread of its own, once, and then refreshes.
    fn prepare(&self, asset: &VideoAsset) {
        let (sound, asset) = (self.clone(), asset.clone());
        std::thread::spawn(move || sound.prepare_now(&asset));
    }

    /// Opens a video's sound for streaming (see [`stream`]) and reads the parts of it that are always
    /// kept, waiting for its turn, unless that is being done already, and then refreshes. A still image
    /// has no sound, and a video without sound is remembered as such.
    fn prepare_now(&self, asset: &VideoAsset) {
        let session = &self.session;
        let first = LOADING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(asset.id.clone());
        if !first {
            return;
        }
        let ready = {
            // One at a time, so a project full of clips does not start dozens at once.
            let _turn = DECODING.lock().unwrap_or_else(PoisonError::into_inner);
            match self.probes.read(session, asset) {
                None => {
                    log::warn!("could not read video {} for its sound", asset.name);
                    false
                }
                Some(probe) if probe.still => false,
                Some(_) if !matches!(stream::get(&asset.id), Found::Unknown) => false,
                Some(_) => {
                    let _stage = Stage::on(&self.events, &asset.id, "sound");
                    let opened = self
                        .probes
                        .file(session, asset)
                        .map_err(|err| err.to_string())
                        .and_then(|path| {
                            stream::prepare(&asset.id, &path).map_err(|err| err.to_string())
                        });
                    match opened {
                        Ok(()) => true,
                        Err(err) => {
                            log::warn!("could not read the sound of video {}: {err}", asset.name);
                            false
                        }
                    }
                }
            }
        };
        // A failure is tried again the next time a clip of the video plays.
        if let Some(set) = LOADING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            set.remove(&asset.id);
        }
        if ready {
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{drop_video, edit, project, vj_app};
    use std::time::Instant;
    use xhape_project::VjOp;

    /// The clip of a video with sound, playing on the first layer.
    fn playing(app: &App) -> String {
        let clip = drop_video(app, "tone.mp4");
        app.vj_launch(&clip).unwrap();
        clip
    }

    /// The voices of what plays, which has sound. The streamed sounds are the whole process's, by asset ids that repeat
    /// from one new show to the next: a test beside this one can drop them, and a video that something else is reading
    /// (launching it does) is not read twice, so this waits for its turn.
    fn heard(app: &App) -> Vec<GridVoice> {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(30) {
            app.vj_prepare_sound(&project(app).videos[0]);
            let voices = app.vj_sound().build().voices;
            if !voices.is_empty() {
                return voices;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("nothing is heard");
    }

    fn gains(app: &App) -> Vec<f32> {
        heard(app).iter().map(|voice| voice.gain).collect()
    }

    #[test]
    fn a_launched_video_should_sound_at_the_volume_of_its_layer() {
        let (_dir, app) = vj_app();
        playing(&app);
        assert_eq!(gains(&app), [1.0]);
        let layer = project(&app).vj.layers[0].id.clone();
        edit(&app, VjOp::LayerVolume { layer, value: 0.5 });
        assert_eq!(gains(&app), [0.5]);
    }

    #[test]
    fn a_clip_whose_sound_was_removed_should_be_silent_and_sound_again_when_it_is_restored() {
        let (_dir, app) = vj_app();
        let clip = playing(&app);
        let removed = |removed| VjOp::ClipAudioRemoved {
            clip: clip.clone(),
            removed,
        };
        assert_eq!(heard(&app).len(), 1);
        edit(&app, removed(true));
        assert!(app.vj_sound().build().voices.is_empty());
        edit(&app, removed(false));
        assert_eq!(heard(&app).len(), 1);
    }

    #[test]
    fn a_clip_should_keep_its_pitch_only_when_it_is_asked_to() {
        let (_dir, app) = vj_app();
        let clip = playing(&app);
        assert!(!heard(&app)[0].keep_pitch);
        edit(&app, VjOp::ClipKeepPitch { clip, on: true });
        assert!(heard(&app)[0].keep_pitch);
    }

    #[test]
    fn a_bypassed_layer_should_not_be_heard() {
        let (_dir, app) = vj_app();
        playing(&app);
        let layer = project(&app).vj.layers[0].id.clone();
        edit(&app, VjOp::LayerBypass { layer, on: true });
        assert_eq!(gains(&app), [0.0]);
    }

    #[test]
    fn a_song_with_a_cover_should_be_heard_with_no_picture_and_show_its_waveform() {
        let (_dir, app) = vj_app();
        let clip = drop_video(&app, "song.mp3");
        app.vj_launch(&clip).unwrap();
        assert_eq!(gains(&app), [1.0]);
        let song = project(&app).videos[0].clone();
        let probe = app.video_probe(&song).unwrap();
        assert!(probe.sound && !probe.still && probe.width == 0);
        assert!((0.95..1.1).contains(&probe.seconds()));
        let (picture, _) = app.video_thumbnails_jpeg(&song).unwrap();
        assert_eq!((picture.width, picture.count), (320, 1));
        // The size of the composition is the first video's, whatever sounds come before it.
        let (probes, session) = (app.video_probes(), app.session());
        assert_eq!(probes.picture_size(session), None);
        drop_video(&app, "tone.mp4");
        let video = app.video_probe(&project(&app).videos[1]).unwrap();
        let size = (video.width, video.height);
        assert_eq!(probes.picture_size(session), Some(size));
    }

    #[test]
    fn a_silent_video_should_have_no_voice() {
        let (_dir, app) = vj_app();
        let clip = drop_video(&app, "gray25.mp4");
        app.vj_prepare_sound(&project(&app).videos[0]);
        app.vj_launch(&clip).unwrap();
        assert!(app.vj_sound().build().voices.is_empty());
    }

    #[test]
    fn an_ndi_source_should_be_heard_while_its_clip_plays_with_its_sound_on() {
        let (_dir, app) = vj_app();
        let live = |device: &str, sound: bool| {
            serde_json::from_value(serde_json::json!({
                "kind": "liveInput", "device": device, "sound": sound,
            }))
            .unwrap()
        };
        let vj = project(&app).vj;
        let place = VjOp::PlaceGenerator {
            generator: live("ndi:NOWHERE (nothing)", true),
            layer: vj.layers[0].id.clone(),
            column: vj.decks[0].columns[0].id.clone(),
        };
        edit(&app, place);
        let clip = project(&app).vj.layers[0].clips[0].id.clone();
        let source = |device: &str, sound: bool| VjOp::ClipGenerator {
            clip: clip.clone(),
            generator: live(device, sound),
        };
        let voices = |app: &App| app.vj_sound().build().voices;
        app.vj_launch(&clip).unwrap();
        let heard = voices(&app);
        assert!(matches!(
            &heard[..],
            [GridVoice {
                audio: VoiceAudio::Live(_),
                gain: 1.0,
                ..
            }]
        ));
        edit(&app, source("ndi:NOWHERE (nothing)", false));
        assert!(voices(&app).is_empty(), "its sound is off");
        edit(&app, source("video0", true));
        assert!(voices(&app).is_empty(), "a camera has no sound");
    }

    #[test]
    fn a_relaunched_clip_should_be_another_voice() {
        let (_dir, app) = vj_app();
        let clip = playing(&app);
        let key = |app: &App| heard(app)[0].key;
        let first = key(&app);
        assert_eq!(key(&app), first, "the same launch keeps its voice");
        app.vj_launch(&clip).unwrap();
        assert_ne!(key(&app), first);
    }
}
