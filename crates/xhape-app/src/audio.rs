//! Reading imported audio: how long it is and what it looks like.

use std::path::Path;
use std::sync::{Arc, PoisonError};

use crate::cues::samples_of_seconds;
use crate::progress::Stage;
use crate::{App, SharedSession};
use xhape_audio::{
    AudioError, Decoded, ENGINE_RATE, Loudness, PEAKS_PER_SECOND, SharedAudio, decode_with,
    detect_bpm, loudness, peaks,
};
use xhape_core::Clock;
use xhape_project::{
    AudioAsset, AudioReader, AudioStamp, CLIP_MAX_DB, ItemOp, Preview, Project, ProjectError,
    ProjectState, Speed, TrackKind, VideoAsset,
};

/// The decoded audio of `asset`, decoding it the first time and remembering it afterwards.
pub fn load(
    session: &SharedSession,
    cache: &SharedAudio,
    asset: &AudioAsset,
) -> Result<Arc<Decoded>, AudioError> {
    if let Some(decoded) = cache.get(&asset.id) {
        return Ok(decoded);
    }
    let (_, decoded) = decode_asset(session, asset, &mut |_| ())?;
    let decoded = Arc::new(decoded);
    cache.insert(&asset.id, Arc::clone(&decoded));
    Ok(decoded)
}

/// What reads `asset` with the session released.
pub(crate) fn reader(session: &SharedSession, asset: &AudioAsset) -> AudioReader {
    session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .audio_reader(asset)
}

/// Decodes `asset`, returning the stamp of the bytes it was decoded from.
fn decode_asset(
    session: &SharedSession,
    asset: &AudioAsset,
    progress: &mut dyn FnMut(f32),
) -> Result<(AudioStamp, Decoded), AudioError> {
    let reader = reader(session, asset);
    let bytes = reader.bytes()?;
    let stamp = reader
        .stamp(Some(&bytes))
        .unwrap_or_else(|| AudioStamp::of(&bytes));
    let extension = Path::new(&asset.file)
        .extension()
        .and_then(|extension| extension.to_str());
    Ok((stamp, decode_with(bytes, extension, progress)?))
}

/// The length and waveform of `asset`: the stored preview if there is a valid one, otherwise decoded
/// (and kept for the next save).
fn analyze(
    session: &SharedSession,
    cache: &SharedAudio,
    asset: &AudioAsset,
    progress: &mut dyn FnMut(f32),
) -> Result<Preview, AudioError> {
    if let Some(preview) = reader(session, asset).preview()? {
        cache.remember_frames(&asset.id, samples_of_seconds(preview.duration_seconds));
        return Ok(preview);
    }
    let (stamp, decoded) = decode_asset(session, asset, progress)?;
    let preview = Preview {
        duration_seconds: decoded.duration_seconds(),
        source_rate: decoded.source_rate,
        peaks_per_second: PEAKS_PER_SECOND,
        peaks: peaks(&decoded),
    };
    // Playback will want the samples soon, so keep them rather than decode twice.
    cache.insert(&asset.id, Arc::new(decoded));
    session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remember_preview(asset, stamp, preview.clone());
    Ok(preview)
}

/// How loud normalised clips are: as streaming services and phones expect, with room for what plays over them.
const NORMAL_LUFS: f64 = -16.0;
/// The lowest level that a clip with high peaks can pull the others down to (what broadcast uses).
const LOWEST_LUFS: f64 = -23.0;
/// What the highest sample of a normalised clip may reach.
const PEAK_CEILING_DB: f64 = -1.0;

/// The gain in dB, to a tenth, that takes each sound to one level (see [`App::normalise`]).
fn level(sounds: &[Loudness]) -> Vec<f32> {
    let most = |sound: &Loudness| (PEAK_CEILING_DB - sound.peak_db).min(f64::from(CLIP_MAX_DB));
    let level = sounds
        .iter()
        .map(|sound| sound.lufs + most(sound))
        .fold(NORMAL_LUFS, f64::min)
        .max(LOWEST_LUFS);
    sounds
        .iter()
        .map(|sound| ((level - sound.lufs).min(most(sound)) * 10.0).floor() as f32 / 10.0)
        .collect()
}

impl App {
    /// Returns the real length and waveform of an asset. Run when audio is imported or a project is
    /// opened; it decodes only an asset that has no stored preview yet.
    pub fn audio_analyze(&self, asset: &AudioAsset) -> Result<Preview, AudioError> {
        let mut stage = Stage::start(self, &asset.id, "decode");
        analyze(&self.session, &self.audio, asset, &mut |f| stage.report(f))
    }

    /// The tempo of an asset in BPM, or `None` when it shows no steady pulse. It uses the decoded
    /// audio when playback or the analysis already has it, and otherwise decodes the file just for
    /// this, without keeping it: asking for the tempo of every song of a big show must not fill the
    /// memory the way playing them does. A project stores the answer with the asset.
    pub fn audio_detect_bpm(&self, asset: &AudioAsset) -> Result<Option<f64>, AudioError> {
        let mut stage = Stage::start(self, &asset.id, "decode");
        let decoded = match self.audio.get(&asset.id) {
            Some(decoded) => decoded,
            None => Arc::new(decode_asset(&self.session, asset, &mut |f| stage.report(f))?.1),
        };
        drop(stage);
        let _tempo = Stage::start(self, &asset.id, "tempo");
        Ok(detect_bpm(&decoded))
    }

    /// Sets the gain of the clips `ids` of the active timeline, or of all when there are none, so that they sound equally
    /// loud: each is measured over the stretch of its file that it plays. The level is [`NORMAL_LUFS`], or a lower one
    /// when a clip would go over [`PEAK_CEILING_DB`] at it, down to [`LOWEST_LUFS`]. Clips that cannot be read or are
    /// silent stay as they are. It decodes them, so call it off the UI thread.
    pub(crate) fn normalise(
        &self,
        project: Project,
        ids: &[String],
    ) -> xhape_project::Result<ProjectState> {
        let timeline = self.active_timeline(&project)?;
        let clock = Clock::new(ENGINE_RATE, timeline.timecode.frame_rate);
        let stretch = |offset: u64, length: Option<u64>, speed: Speed| {
            let in_file = |frame| (clock.frames_to_samples(frame) as f64 * speed.ratio()) as usize;
            let from = in_file(offset);
            let to = length.map_or(usize::MAX, |length| in_file(offset + length));
            (from, to)
        };
        let mut measured: Vec<(String, Loudness)> = Vec::new();
        let mut add = |id: &String, sound: Option<Arc<Decoded>>, (from, to): (usize, usize)| {
            if let Some(loud) = sound.and_then(|sound| loudness(&sound, from, to)) {
                measured.push((id.clone(), loud));
            }
        };
        let asked = |id: &String| ids.is_empty() || ids.contains(id);
        for track in timeline
            .tracks
            .iter()
            .filter(|track| !track.locked || !ids.is_empty())
        {
            match &track.kind {
                TrackKind::Audio { clips } => {
                    for clip in clips.iter().filter(|clip| asked(&clip.id)) {
                        let asset = project.assets.iter().find(|asset| asset.id == clip.asset);
                        let sound =
                            asset.and_then(|asset| load(&self.session, &self.audio, asset).ok());
                        add(
                            &clip.id,
                            sound,
                            stretch(clip.offset, clip.length, clip.speed),
                        );
                    }
                }
                TrackKind::Video { clips } => {
                    for clip in clips.iter().filter(|clip| asked(&clip.id)) {
                        let asset = project.videos.iter().find(|asset| asset.id == clip.asset);
                        let sound = asset.and_then(|asset| {
                            let files = self.video_probes();
                            files.load_audio(&self.session, &self.audio, asset).ok()?
                        });
                        add(
                            &clip.id,
                            sound,
                            stretch(clip.offset, clip.length, clip.speed),
                        );
                    }
                }
                _ => {}
            }
        }
        if measured.is_empty() {
            return Err(ProjectError::Invalid(
                "show.error.nothingToNormalise".into(),
            ));
        }
        let gains = level(&measured.iter().map(|(_, loud)| *loud).collect::<Vec<_>>());
        let gains = measured.into_iter().map(|(id, _)| id).zip(gains).collect();
        self.item_edit(project, ItemOp::SetClipGains { gains })
            .map(|edited| edited.state)
    }

    /// The tempo of the sound of a video in BPM, or `None` when it has no sound or the sound
    /// shows no steady pulse. Like [`audio_detect_bpm`](Self::audio_detect_bpm) it decodes the
    /// file just for this and keeps nothing; it reads the whole sound, so call it off the UI thread.
    pub fn video_detect_bpm(&self, asset: &VideoAsset) -> Result<Option<f64>, AudioError> {
        let path = self
            .video_probes()
            .file(&self.session, asset)
            .map_err(|err| AudioError::Decode(err.to_string()))?;
        let Some(wav) =
            xhape_video::audio_wav(&path).map_err(|err| AudioError::Decode(err.to_string()))?
        else {
            return Ok(None);
        };
        let _tempo = Stage::start(self, &asset.id, "tempo");
        Ok(detect_bpm(&xhape_audio::decode(wav, Some("wav"))?))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalised_sounds_should_be_equally_loud_and_never_clip() {
        let sound = |lufs, peak_db| Loudness { lufs, peak_db };
        // Room for both: the usual level.
        assert_eq!(level(&[sound(-9.0, 0.0), sound(-20.0, -6.0)]), [-7.0, 4.0]);
        // The second would clip at it, so both go lower, together.
        assert_eq!(level(&[sound(-9.0, 0.0), sound(-20.0, -2.0)]), [-10.0, 1.0]);
        // One that cannot reach the lowest level goes as far as it can and the rest do not follow it.
        assert_eq!(level(&[sound(-9.0, 0.0), sound(-40.0, 0.0)]), [-14.0, -1.0]);
        // Nor does one so quiet that it would need more than a clip can be given.
        assert_eq!(
            level(&[sound(-9.0, 0.0), sound(-60.0, -50.0)]),
            [-14.0, 24.0]
        );
    }

    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use tempfile::TempDir;

    use super::*;
    use xhape_project::{FrameRate, Session};

    /// One second of a 48 kHz mono 16-bit WAV with a ramp, so its peaks are not silence.
    fn wav(seconds: u32) -> Vec<u8> {
        let samples: Vec<i16> = (0..48_000 * seconds)
            .map(|n| (n % 2_000) as i16 * 10)
            .collect();
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes()); // PCM
        bytes.extend(1u16.to_le_bytes()); // mono
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        bytes
    }

    /// Saves a project holding one imported WAV, analysed first only if `analysed`.
    fn saved(dir: &TempDir, analysed: bool) -> (AudioAsset, PathBuf) {
        let file = dir.path().join("click.wav");
        fs::write(&file, wav(2)).unwrap();
        let mut session = Session::default();
        let mut project = session.new_project("Show", FrameRate::Fps25);
        let asset = session.import_audio(&file).unwrap();
        project.assets.push(asset.clone());
        let path = dir.path().join("show.xhape");
        let session = Arc::new(Mutex::new(session));
        if analysed {
            analyze(&session, &SharedAudio::default(), &asset, &mut |_| ()).unwrap();
        }
        session.lock().unwrap().save(&project, &path).unwrap();
        (asset, path)
    }

    fn reopened(path: &Path) -> SharedSession {
        let mut session = Session::default();
        session.open(path).unwrap();
        Arc::new(Mutex::new(session))
    }

    #[test]
    fn analyze_should_not_decode_a_project_saved_with_its_preview() {
        let dir = TempDir::new().unwrap();
        let (asset, path) = saved(&dir, true);
        let expected = analyze(
            &reopened(&path),
            &SharedAudio::default(),
            &asset,
            &mut |_| (),
        )
        .unwrap();

        let cache = SharedAudio::default();
        let preview = analyze(&reopened(&path), &cache, &asset, &mut |_| ()).unwrap();

        assert_eq!(preview, expected);
        assert_eq!(preview.peaks.len(), 2 * 100 * 2);
        assert!((preview.duration_seconds - 2.0).abs() < 1e-9);
        assert!(cache.get(&asset.id).is_none(), "the audio was decoded");
    }

    #[test]
    fn analyze_should_decode_when_the_archive_has_no_preview_and_save_it_for_next_time() {
        let dir = TempDir::new().unwrap();
        let (asset, path) = saved(&dir, false);
        let session = reopened(&path);
        let cache = SharedAudio::default();

        let preview = analyze(&session, &cache, &asset, &mut |_| ()).unwrap();
        assert!(cache.get(&asset.id).is_some(), "the audio was not decoded");

        let project = Session::default().open(&path).unwrap();
        session.lock().unwrap().save(&project, &path).unwrap();
        let cache = SharedAudio::default();
        let again = analyze(&reopened(&path), &cache, &asset, &mut |_| ()).unwrap();
        assert_eq!(again, preview);
        assert!(cache.get(&asset.id).is_none(), "the audio was decoded");
    }
}
