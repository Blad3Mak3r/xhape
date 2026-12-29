//! The videos of the project: what FFmpeg reads from them, their thumbnails and sound, the
//! mapping and screens of the video output, and the conversion to HAP.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};

use crate::progress::Stage;
use crate::{App, Event, SharedSession};
use xhape_audio::{AudioError, Decoded, SharedAudio};
use xhape_project::mapping::FixtureLibrary;
use xhape_project::{
    Project, ProjectError, ProjectState, Result, VideoAsset, VideoClipOp, VideoLookup, media_kind,
};

/// What the timeline needs of a video: its length and rate, and what to say about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoProbe {
    pub frames: u64,
    /// Frames per second as `num / den`, e.g. 30000/1001.
    pub rate_num: u32,
    pub rate_den: u32,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    /// A still image (PNG, JPEG...): one frame, shown until it is stopped.
    pub still: bool,
    /// A still that is an SVG: an image drawn as vectors.
    pub vector: bool,
    /// Only sound: it has no size, and its frames are the engine's samples.
    pub sound: bool,
}

impl VideoProbe {
    /// The codec decodes forward only, so playing the video backwards or fast is heavy.
    pub fn forward_only(&self) -> bool {
        !self.still && xhape_video::interframe(&self.codec)
    }

    /// How many frames of a timeline at `rate` it lasts.
    pub fn timeline_frames(&self, rate: xhape_project::FrameRate) -> u64 {
        let own = xhape_video::Rate::new(self.rate_num, self.rate_den);
        xhape_video::timeline_frames(self.frames, own, rate)
    }

    /// How long the video lasts, in seconds.
    pub fn seconds(&self) -> f64 {
        xhape_video::video_seconds(
            xhape_video::Rate::new(self.rate_num, self.rate_den),
            self.frames,
        )
    }
}

/// What FFmpeg read from each video, by asset id: a video's bytes never change under its id. It
/// also knows the video cache folder, where videos kept inside a project archive are copied for
/// FFmpeg to read.
pub struct VideoProbes {
    cache: PathBuf,
    known: Mutex<HashMap<String, VideoProbe>>,
    /// The videos [`Self::known`] has started reading, so each is read once however often it is
    /// asked for, and one FFmpeg cannot read is not tried again on every call.
    asked: Mutex<HashSet<String>>,
}

pub type SharedProbes = Arc<VideoProbes>;

impl VideoProbes {
    pub(crate) fn new(cache: PathBuf) -> Self {
        Self {
            cache,
            known: Mutex::default(),
            asked: Mutex::default(),
        }
    }

    /// The video cache folder.
    pub fn cache(&self) -> &Path {
        &self.cache
    }

    /// How many frames of a timeline at `rate` a video of the session lasts; `None` when it cannot
    /// be read.
    pub fn timeline_frames(
        &self,
        session: &SharedSession,
        asset: &VideoAsset,
        rate: xhape_project::FrameRate,
    ) -> Option<u64> {
        let info = self.probe(session, asset, false).ok()?;
        Some(info.timeline_frames(rate))
    }

    /// The size of the composition the clips are sized into and the mapping measures its picture
    /// in: the one set in the project, else the size of its first video; `None` when neither is
    /// known.
    pub fn picture_size(&self, session: &SharedSession) -> Option<(u32, u32)> {
        let (composition, first) = {
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            (session.composition(), session.first_video())
        };
        if let Some(composition) = composition {
            return Some((composition.width, composition.height));
        }
        let info = self.probe(session, &first?, false).ok()?;
        Some((info.width, info.height))
    }

    /// The file of `asset`, ready to open. An embedded video not copied out of its archive yet is
    /// copied here when `wait` allows it (never under the session lock), otherwise it is an error
    /// the caller shows as offline and asks again later.
    fn resolve(&self, session: &SharedSession, asset: &VideoAsset, wait: bool) -> Result<PathBuf> {
        let lookup = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_lookup(asset, &self.cache)?;
        match lookup {
            // Offline media is an error for this one video, which its caller shows as offline.
            VideoLookup::Ready(path) if !xhape_project::media::is_file(&path) => Err(
                ProjectError::MissingAsset(path.to_string_lossy().into_owned()),
            ),
            VideoLookup::Ready(path) => Ok(path),
            VideoLookup::Extract(job) if wait => job.run(),
            VideoLookup::Extract(job) => Err(ProjectError::Extracting(job.entry().to_owned())),
        }
    }

    /// Reads a video of the session with FFmpeg, or answers from what was read before. With
    /// `wait`, an embedded video still in its archive is copied out first.
    pub fn probe(
        &self,
        session: &SharedSession,
        asset: &VideoAsset,
        wait: bool,
    ) -> Result<VideoProbe> {
        if let Some(known) = self.probed(&asset.id) {
            return Ok(known);
        }
        let path = self.resolve(session, asset, wait)?;
        let info = if asset.is_sound() {
            xhape_video::sound_info(&path)
        } else {
            xhape_video::info(&path)
        }
        .map_err(|err| ProjectError::Invalid(format!("{}: {err}", asset.name)))?;
        let probe = VideoProbe {
            frames: info.frames,
            rate_num: info.rate.num,
            rate_den: info.rate.den,
            width: info.width,
            height: info.height,
            codec: info.codec.clone(),
            still: info.frames == 1,
            vector: info.codec == "svg",
            sound: asset.is_sound(),
        };
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(asset.id.clone(), probe.clone());
        Ok(probe)
    }

    /// What FFmpeg read of `asset` if it was read already; otherwise `None`, and it is read once,
    /// on a thread of its own, so a later call has it. Never blocks on FFmpeg.
    pub fn known(
        self: &Arc<Self>,
        session: &SharedSession,
        asset: &VideoAsset,
    ) -> Option<VideoProbe> {
        if let Some(known) = self.probed(&asset.id) {
            return Some(known);
        }
        let first = self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(asset.id.clone());
        if !first {
            return None;
        }
        let (probes, session, asset) = (Arc::clone(self), Arc::clone(session), asset.clone());
        std::thread::spawn(move || {
            if let Err(err) = probes.probe(&session, &asset, true) {
                log::warn!("could not read video {}: {err}", asset.name);
            }
        });
        None
    }

    /// What FFmpeg reads of `asset`, reading it now if it was not read yet: only for a thread that
    /// may wait. `None` when it cannot be read.
    pub fn read(&self, session: &SharedSession, asset: &VideoAsset) -> Option<VideoProbe> {
        self.probe(session, asset, true).ok()
    }

    /// What FFmpeg read of the video `id`, if it did; never reads.
    pub fn probed(&self, id: &str) -> Option<VideoProbe> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    /// How many seconds the video of an asset lasts and whether it is a still image, for what follows the grid.
    pub fn lengths(&self) -> impl Fn(&str) -> Option<(f64, bool)> + '_ {
        |id| {
            let probe = self.probed(id)?;
            Some((probe.seconds(), probe.still))
        }
    }

    /// Forgets what was learned of the videos while they were offline or elsewhere: what FFmpeg
    /// read, and which it gave up on, so each is read again.
    pub fn media_changed(&self) {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Where the file of `asset` is on disk: in place when it is linked, otherwise copied once into
    /// the video cache. Only for a thread that may wait.
    pub fn file(&self, session: &SharedSession, asset: &VideoAsset) -> Result<PathBuf> {
        self.resolve(session, asset, true)
    }

    /// The sound of a video for the mixer, decoding it the first time; `None` for a video without
    /// sound. Kept in the audio cache beside the project's audio, under a key no audio asset has.
    pub fn load_audio(
        &self,
        session: &SharedSession,
        cache: &SharedAudio,
        asset: &VideoAsset,
    ) -> std::result::Result<Option<Arc<Decoded>>, AudioError> {
        let key = audio_key(&asset.id);
        let decoded = match cache.get(&key) {
            Some(decoded) => decoded,
            None => {
                let path = self.resolve(session, asset, true)?;
                let decoded = Arc::new(
                    match xhape_video::audio_wav(&path)
                        .map_err(|err| AudioError::Decode(err.to_string()))?
                    {
                        Some(wav) => xhape_audio::decode(wav, Some("wav"))?,
                        // Kept empty, so a silent video is read once.
                        None => Decoded {
                            samples: Vec::new(),
                            source_rate: xhape_audio::ENGINE_RATE,
                        },
                    },
                );
                cache.insert(&key, Arc::clone(&decoded));
                decoded
            }
        };
        Ok((decoded.frames() > 0).then_some(decoded))
    }
}

/// The key under which the sound of the video `id` is kept in the audio cache.
pub fn audio_key(id: &str) -> String {
    format!("video:{id}")
}

impl App {
    /// The store of what FFmpeg read of the videos.
    pub fn video_probes(&self) -> &SharedProbes {
        &self.video_probes
    }

    /// Copies the videos embedded in the open project (formats before 16) out of its archive into
    /// the video cache on one background thread, so no player or render thread has to wait for a
    /// copy. Until a video is copied it reads as offline, and asks again.
    pub fn video_extract_embedded(&self) {
        let jobs = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_video_extracts(self.video_probes.cache());
        if jobs.is_empty() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("xhape-media-extract".into())
            .spawn(move || {
                log::info!("unpacking {} embedded videos", jobs.len());
                for job in jobs {
                    if let Err(err) = job.run() {
                        log::warn!("could not unpack {}: {err}", job.entry());
                    }
                }
                log::info!("embedded videos unpacked");
            });
        if let Err(err) = spawned {
            log::warn!("could not start the media extraction: {err}");
        }
    }

    /// Drops the cached thumbnails of the videos whose link differs between two states of the
    /// project, so a different file under the same id does not show the old pictures.
    pub fn video_forget_thumbnails(&self, before: &Project, after: &Project) {
        let dir = self.video_probes.cache().join("thumbs");
        for video in &after.videos {
            if before
                .videos
                .iter()
                .any(|old| old.id == video.id && old.link == video.link)
            {
                continue;
            }
            for name in ["jpg", "json", "first.jpg", "first.json"] {
                let _ = std::fs::remove_file(dir.join(format!("{}.{name}", video.id)));
            }
            let chosen = format!("{}.at-", video.id);
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with(&chosen) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    /// What was learned of media while it was offline is wrong now: decode, read and draw it again.
    pub fn video_media_changed(&self) {
        self.audio.clear();
        self.video_probes.media_changed();
        self.video_output.retry_media();
    }

    /// Opens a video of the project with FFmpeg and answers with its length, rate and size.
    pub fn video_probe(&self, asset: &VideoAsset) -> Result<VideoProbe> {
        let _stage = Stage::start(self, &asset.id, "probe");
        self.video_probes.probe(&self.session, asset, true)
    }

    /// Moves, trims, splits or removes a video clip of the active timeline at `frame` of it (see
    /// [`VideoClipOp`]); the answer is the project with the edit made. The length of the video
    /// comes from FFmpeg; a text has none.
    pub fn video_clip_edit(
        &self,
        project: Project,
        id: &str,
        op: VideoClipOp,
        frame: u64,
    ) -> Result<ProjectState> {
        let (asset, rate) = {
            let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
            s.update(project)?;
            if s.is_text_clip(id) {
                return s.edit_video_clip(id, op, frame, 0);
            }
            s.video_clip_asset(id)?
        };
        let info = self.video_probes.probe(&self.session, &asset, true)?;
        let frames = info.timeline_frames(rate);
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .edit_video_clip(id, op, frame, frames)
    }

    /// The thumbnails of a video of the project (see [`VideoThumbs`]).
    pub fn video_thumbnails(&self, asset: &VideoAsset) -> Result<VideoThumbs> {
        let mut stage = Stage::start(self, &asset.id, "thumbs");
        thumbs(&self.session, &self.video_probes, asset, &mut |f| {
            stage.report(f);
        })
    }

    /// The picture of a clip of a video as a JPEG: at `position`, 0 to 1 of its length, when one was chosen for it, else
    /// the automatic one (see [`Self::video_thumbnails_jpeg`]). No window is told of the work.
    pub fn video_poster_jpeg(
        &self,
        asset: &VideoAsset,
        position: Option<f32>,
    ) -> Result<(VideoThumbs, Vec<u8>)> {
        thumbs_jpeg(
            &self.session,
            &self.video_probes,
            asset,
            position,
            &mut |_| (),
        )
    }

    /// The thumbnails of a video as the JPEG strip (see [`VideoThumbs`], whose `data` is empty), for a UI
    /// that decodes the picture itself.
    pub fn video_thumbnails_jpeg(&self, asset: &VideoAsset) -> Result<(VideoThumbs, Vec<u8>)> {
        let mut stage = Stage::start(self, &asset.id, "thumbs");
        thumbs_jpeg(&self.session, &self.video_probes, asset, None, &mut |f| {
            stage.report(f);
        })
    }

    /// Finds imported media by display name, with the same order as in the project.
    pub fn vj_find_media(
        &self,
        videos: Vec<VideoAsset>,
        query: &str,
        kind: MediaKind,
        favorites: bool,
    ) -> Vec<String> {
        let query = query.trim().to_lowercase();
        videos
            .into_iter()
            .filter(|video| {
                (!favorites || (video.link.is_none() && video.favorite))
                    && (query.is_empty() || video.name.to_lowercase().contains(&query))
                    && match kind {
                        MediaKind::All => true,
                        MediaKind::Video | MediaKind::Image => self
                            .video_probes
                            .probed(&video.id)
                            .is_some_and(|probe| probe.still == matches!(kind, MediaKind::Image)),
                    }
            })
            .map(|video| video.id)
            .collect()
    }

    /// A separate lightweight preview from the start of the source; does not touch the grid.
    pub fn vj_media_hover(&self, asset: &str) -> Result<(VideoThumbs, Vec<u8>)> {
        let lookup = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_lookup_id(asset, self.video_probes.cache())?;
        let path = match lookup {
            VideoLookup::Ready(path) => {
                xhape_project::media::reach(&path)?;
                path
            }
            VideoLookup::Extract(job) => job.run()?,
        };
        hover_jpeg(&path)
    }

    /// Decodes the sound of a video (or takes it from the audio cache, where playback finds it
    /// too) and answers with its waveform and tempo; `None` for a video without sound.
    pub fn video_sound(
        &self,
        asset: &VideoAsset,
    ) -> std::result::Result<Option<VideoSound>, AudioError> {
        let sound = Stage::start(self, &asset.id, "sound");
        let Some(decoded) = self
            .video_probes
            .load_audio(&self.session, &self.audio, asset)?
        else {
            return Ok(None);
        };
        drop(sound);
        let _tempo = Stage::start(self, &asset.id, "tempo");
        Ok(Some(VideoSound {
            duration_seconds: decoded.duration_seconds(),
            peaks_per_second: xhape_audio::PEAKS_PER_SECOND,
            peaks: xhape_audio::peaks(&decoded),
            bpm: xhape_audio::detect_bpm(&decoded),
        }))
    }

    /// A compact VJ waveform, read in bounded blocks instead of decoding and caching the entire
    /// soundtrack or running tempo analysis. Each pair spans 1/512 of the video's length.
    pub fn vj_transport_peaks(
        &self,
        asset: &VideoAsset,
    ) -> std::result::Result<Option<Vec<i8>>, String> {
        const BINS: u64 = 512;
        let info = self.video_probe(asset).map_err(|err| err.to_string())?;
        if info.still || info.seconds() <= 0.0 {
            return Ok(None);
        }
        let path = self
            .video_probes
            .file(&self.session, asset)
            .map_err(|err| err.to_string())?;
        let Some(mut reader) =
            xhape_video::AudioReader::open(&path).map_err(|err| err.to_string())?
        else {
            return Ok(None);
        };
        let total = (info.seconds() * 48_000.0).ceil() as u64;
        let audio_end = if reader.frames() == 0 {
            total
        } else {
            total.min(reader.frames())
        };
        read_peaks(&mut reader, BINS, total, audio_end, u64::MAX)
            .map(Some)
            .map_err(|err| err.to_string())
    }

    /// Adds, moves or removes a slice of the video output (see [`xhape_project::mapping`]); the
    /// answer is the project with the edit made.
    pub fn video_mapping_edit(
        &self,
        project: Project,
        screen: &str,
        op: xhape_project::mapping::MappingOp,
    ) -> Result<ProjectState> {
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        s.sync(project)?;
        s.edit_mapping(screen, op)
    }

    /// Adds, moves or removes a mask of a screen of the video output.
    pub fn video_mask_edit(
        &self,
        project: Project,
        screen: &str,
        op: xhape_project::mapping::MaskOp,
    ) -> Result<ProjectState> {
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        s.sync(project)?;
        s.edit_masks(screen, op)
    }

    /// Commits the mapping gesture as one project edit.
    pub fn video_mapping_transform(
        &self,
        project: Project,
        screen: &str,
        transform: &xhape_project::mapping::MappingTransform,
    ) -> Result<ProjectState> {
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        s.sync(project)?;
        s.transform_mapping(screen, transform)
    }

    /// Sets the size of the composition the clips are sized into; both sides empty go back to the
    /// first video's size.
    pub fn video_composition_text(&self, project: Project, text: &str) -> Result<ProjectState> {
        let (width, height) = if text.trim().is_empty() {
            ("", "")
        } else {
            text.split_once(['x', 'X', '×']).unwrap_or((text, ""))
        };
        self.video_composition_set(project, width.trim(), height.trim())
    }

    pub fn video_composition_set(
        &self,
        project: Project,
        width: &str,
        height: &str,
    ) -> Result<ProjectState> {
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        s.sync(project)?;
        s.set_composition(width, height)
    }

    /// Edits a screen of the video output; its window follows the project.
    pub fn video_screen_edit(
        &self,
        project: Project,
        op: xhape_project::mapping::ScreenOp,
    ) -> Result<ProjectState> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project)?;
        session.edit_screens(op)
    }

    /// Edits the LED fixtures of the video output, and the slices that use them.
    pub fn video_fixture_edit(
        &self,
        project: Project,
        op: xhape_project::mapping::FixtureOp,
    ) -> Result<ProjectState> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project)?;
        session.edit_fixtures(op)
    }

    /// The LED fixtures kept on this computer.
    pub fn video_fixture_library(&self) -> Result<FixtureLibrary> {
        FixtureLibrary::load(&self.paths().data.join("led-fixtures.json"))
    }

    /// Reads the library of LED fixtures, lets `edit` change it and writes it back.
    pub fn video_fixture_library_edit(
        &self,
        edit: impl FnOnce(&mut FixtureLibrary),
    ) -> Result<FixtureLibrary> {
        let mut library = self.video_fixture_library()?;
        edit(&mut library);
        library.save(&self.paths().data.join("led-fixtures.json"))?;
        Ok(library)
    }

    /// Replaces the open project's video output with the preset as one project edit.
    pub fn video_output_preset_import(
        &self,
        project: Project,
        path: &Path,
    ) -> Result<ProjectState> {
        let preset = xhape_project::mapping::OutputPreset::read(path)?;
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project)?;
        session.change(|project, _| preset.apply(project))
    }

    /// Writes a HAP copy of a video of the project and answers with where it is: beside the linked
    /// file (`<name> (HAP).mov`; an error when that folder cannot be written), or in the video
    /// cache for a video kept inside the project. The project does not change:
    /// [`Self::project_replace_video`] puts the copy in, against the project as it is when the
    /// conversion ends. The progress goes out as [`Event::VideoConvertProgress`].
    pub fn video_convert_hap(
        &self,
        asset: &VideoAsset,
        max_height: Option<u32>,
    ) -> Result<PathBuf> {
        if CONVERTING.swap(true, Ordering::SeqCst) {
            return Err(ProjectError::Invalid("a video is being converted".into()));
        }
        CANCEL.store(false, Ordering::SeqCst);
        let name = asset.name.clone();
        log::info!("converting video {name} to HAP");
        let result = self.convert_hap(asset, max_height);
        CONVERTING.store(false, Ordering::SeqCst);
        match &result {
            Ok(path) => log::info!("converted video {name} to {}", path.display()),
            Err(err) => log::warn!("video {name} was not converted: {err}"),
        }
        result
    }

    /// Writes a HAP copy of any video file beside it, outside of any project (the converter window
    /// of the welcome screen). The progress goes out as [`Event::VideoConvertProgress`] with the
    /// path as `asset`.
    pub fn video_convert_file(&self, src: &Path, max_height: Option<u32>) -> Result<PathBuf> {
        let name = src.file_stem().map_or_else(
            || "video".into(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        self.convert_beside(src, &name, |dst, progress| {
            xhape_video::convert_to_hap_scaled(src, dst, max_height, progress, &CANCEL)
        })
    }

    /// Writes the image sequence `picture` is one of as a HAP video beside its pictures, one a frame at `rate`, and
    /// answers with where it is. The progress goes out as [`Event::VideoConvertProgress`] with the path of
    /// `picture` as `asset`.
    pub fn video_convert_sequence(
        &self,
        picture: &Path,
        rate: xhape_project::FrameRate,
    ) -> Result<PathBuf> {
        let (Some(pictures), Some(name)) = (
            xhape_video::image_sequence(picture),
            xhape_video::sequence_name(picture),
        ) else {
            return Err(ProjectError::Invalid("media.error.sequence".into()));
        };
        let (num, den) = rate.fraction();
        let rate = xhape_video::Rate::new(num as u32, den as u32);
        self.convert_beside(picture, &name, |dst, progress| {
            xhape_video::convert_sequence_to_hap(&pictures, rate, dst, progress, &CANCEL)
        })
    }

    /// Runs one conversion of `src` to a free name beside it, telling how far it is.
    fn convert_beside(
        &self,
        src: &Path,
        name: &str,
        convert: impl FnOnce(
            &Path,
            &mut dyn FnMut(u64, u64),
        ) -> std::result::Result<(), xhape_video::VideoError>,
    ) -> Result<PathBuf> {
        if CONVERTING.swap(true, Ordering::SeqCst) {
            return Err(ProjectError::Invalid("a video is being converted".into()));
        }
        CANCEL.store(false, Ordering::SeqCst);
        log::info!("converting file {} to HAP", src.display());
        let result = (|| {
            let dst = src
                .parent()
                .map(|dir| free_name(dir, name))
                .filter(|dst| writable(dst))
                .ok_or_else(|| ProjectError::Invalid("media.error.hapFolder".into()))?;
            let asset = src.to_string_lossy().into_owned();
            let mut last = u64::MAX;
            let mut progress = |done: u64, total: u64| {
                let percent = done * 100 / total.max(1);
                if percent != last {
                    last = percent;
                    self.events
                        .emit(Event::VideoConvertProgress(ConvertProgress {
                            asset: asset.clone(),
                            done,
                            total,
                        }));
                }
            };
            convert(&dst, &mut progress)
                .map_err(|err| ProjectError::Invalid(format!("{name}: {err}")))?;
            Ok(dst)
        })();
        CONVERTING.store(false, Ordering::SeqCst);
        match &result {
            Ok(path) => log::info!("converted {} to {}", src.display(), path.display()),
            Err(err) => log::warn!("{} was not converted: {err}", src.display()),
        }
        result
    }

    fn convert_hap(&self, asset: &VideoAsset, max_height: Option<u32>) -> Result<PathBuf> {
        let cache = self.video_probes.cache();
        let src = self.video_probes.file(&self.session, asset)?;
        let mut last = u64::MAX;
        let mut progress = |done: u64, total: u64| {
            let percent = done * 100 / total.max(1);
            if percent != last {
                last = percent;
                self.events
                    .emit(Event::VideoConvertProgress(ConvertProgress {
                        asset: asset.id.clone(),
                        done,
                        total,
                    }));
            }
        };
        // A video that is linked gets its copy beside it, which is where it stays linked; one kept
        // inside the project (from an older version) has none, so its copy goes to the cache.
        let dst = if src.starts_with(cache) {
            let dir = cache.join("converted");
            std::fs::create_dir_all(&dir)?;
            free_name(&dir, &asset.name)
        } else {
            src.parent()
                .map(|dir| free_name(dir, &asset.name))
                .filter(|dst| writable(dst))
                .ok_or_else(|| ProjectError::Invalid("media.error.hapFolder".into()))?
        };
        xhape_video::convert_to_hap_scaled(&src, &dst, max_height, &mut progress, &CANCEL)
            .map_err(|err| ProjectError::Invalid(format!("{}: {err}", asset.name)))?;
        Ok(dst)
    }

    /// Puts the video file at `path` (the HAP copy [`Self::video_convert_hap`] wrote) in place of
    /// the video `asset` in every clip that shows it. FFmpeg reads it first.
    pub fn project_replace_video(
        &self,
        project: Project,
        asset: &str,
        path: &Path,
    ) -> Result<ProjectState> {
        let document = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recovery_revision()
            .0
            .to_owned();
        xhape_video::VideoFile::open(path)
            .map_err(|err| ProjectError::Invalid(format!("{}: {err}", path.display())))?;
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if s.recovery_revision().0 != document {
            return Err(ProjectError::Invalid(
                "the document is no longer open".into(),
            ));
        }
        s.sync(project)?;
        // A copy in the video cache is kept in the project; any other is linked.
        let link = !path.starts_with(self.video_probes.cache());
        s.replace_video(asset, path, link)
    }
}

/// The thumbnails of a video for its clips on the timeline: `count` pictures of `width` x `height`
/// side by side in one JPEG, the `i`th of them showing the video at `i * seconds` seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoThumbs {
    pub width: u32,
    pub height: u32,
    pub count: u32,
    pub seconds: f64,
    /// The strip as a `data:` URL, for an `<img>` or a CSS background.
    #[serde(skip_deserializing)]
    pub data: String,
}

/// Decodes the thumbnails of a video once and keeps them in the cache by the asset's id, which
/// never names other bytes; later calls read them back.
fn thumbs(
    session: &SharedSession,
    probes: &VideoProbes,
    asset: &VideoAsset,
    progress: &mut dyn FnMut(f32),
) -> Result<VideoThumbs> {
    let (mut meta, jpeg) = thumbs_jpeg(session, probes, asset, None, progress)?;
    meta.data = format!("data:image/jpeg;base64,{}", BASE64.encode(jpeg));
    Ok(meta)
}

/// The thumbnails as the JPEG strip itself, with `data` left empty; `chosen` asks for only the picture there, 0 to 1
/// of the video.
fn thumbs_jpeg(
    session: &SharedSession,
    probes: &VideoProbes,
    asset: &VideoAsset,
    chosen: Option<f32>,
    progress: &mut dyn FnMut(f32),
) -> Result<(VideoThumbs, Vec<u8>)> {
    // A VJ clip shows only the first frame, which is much quicker to decode than a strip.
    let vj = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_vj();
    let name = match chosen {
        Some(at) => format!("{}.at-{:08x}", asset.id, at.to_bits()),
        None if vj => format!("{}.first", asset.id),
        None => asset.id.clone(),
    };
    let dir = probes.cache().join("thumbs");
    let (jpeg_path, meta_path) = (
        dir.join(format!("{name}.jpg")),
        dir.join(format!("{name}.json")),
    );
    let cached = std::fs::read(&jpeg_path).ok().zip(
        std::fs::read(&meta_path)
            .ok()
            .and_then(|meta| serde_json::from_slice::<VideoThumbs>(&meta).ok()),
    );
    let (jpeg, mut meta) = match cached {
        Some(found) => found,
        None => {
            let path = probes.resolve(session, asset, true)?;
            let made = match chosen {
                _ if asset.is_sound() => sound_poster(&path),
                Some(at) => xhape_video::poster_at(&path, at),
                None if vj => xhape_video::poster(&path),
                None => xhape_video::thumbnails_with(&path, progress),
            }
            .map_err(|err| ProjectError::Invalid(format!("{}: {err}", asset.name)))?;
            let meta = VideoThumbs {
                width: made.width,
                height: made.height,
                count: made.count,
                seconds: made.seconds,
                data: String::new(),
            };
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&jpeg_path, &made.jpeg)?;
            std::fs::write(
                &meta_path,
                serde_json::to_vec(&meta).map_err(|err| ProjectError::Io(io::Error::other(err)))?,
            )?;
            (made.jpeg, meta)
        }
    };
    meta.data = String::new();
    Ok((meta, jpeg))
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    All,
    Video,
    Image,
}

/// Up to two seconds of the start of a video, as a JPEG strip with what describes it, for the preview of a
/// hover in the media browser.
pub fn hover_jpeg(path: &Path) -> Result<(VideoThumbs, Vec<u8>)> {
    if media_kind(path) == Some(xhape_project::MediaKind::Audio) {
        return poster_jpeg(path);
    }
    strip_jpeg(path, xhape_video::hover_preview(path))
}

/// The still picture of a file of the media library as a JPEG, with what describes it (see [`VideoThumbs`], whose
/// `data` is empty), for a UI that decodes the picture itself.
pub fn poster_jpeg(path: &Path) -> Result<(VideoThumbs, Vec<u8>)> {
    if media_kind(path) == Some(xhape_project::MediaKind::Audio) {
        return strip_jpeg(path, sound_poster(path));
    }
    strip_jpeg(path, xhape_video::poster(path))
}

/// The lowest and highest sample, as signed bytes, of each of `bins` equal parts of `total` engine frames of sound;
/// what is past `end` is silence. At most the first `most` frames of a part are read.
fn read_peaks(
    reader: &mut xhape_video::AudioReader,
    bins: u64,
    total: u64,
    end: u64,
    most: u64,
) -> std::result::Result<Vec<i8>, xhape_video::VideoError> {
    const BLOCK: u64 = 48_000;
    let mut peaks = Vec::with_capacity(bins as usize * 2);
    for bin in 0..bins {
        let mut from = total * bin / bins;
        let end = (total * (bin + 1) / bins)
            .min(end)
            .min(from.saturating_add(most));
        let (mut low, mut high) = (0i16, 0i16);
        while from < end {
            let count = (end - from).min(BLOCK);
            for sample in reader.read(from, count as usize)? {
                low = low.min(sample);
                high = high.max(sample);
            }
            from += count;
        }
        peaks.push((low >> 8) as i8);
        peaks.push((high >> 8) as i8);
    }
    Ok(peaks)
}

/// The picture of a file that is only sound: its waveform, over black. A tenth of a second of each column is read, so
/// a set of an hour takes no longer than a song.
fn sound_poster(path: &Path) -> std::result::Result<xhape_video::Thumbs, xhape_video::VideoError> {
    use crate::timeline_view::tiles::{Peaks, TileReq, draw_wave};
    const WIDTH: u32 = 320;
    let height = xhape_video::POSTER_HEIGHT;
    let mut reader =
        xhape_video::AudioReader::open(path)?.ok_or(xhape_video::VideoError::NoSound)?;
    let total = reader.frames();
    let values = read_peaks(&mut reader, u64::from(WIDTH), total, total, 4_800)?;
    let mut tile = draw_wave(
        &Peaks {
            per_second: WIDTH,
            values,
        },
        &TileReq::Wave {
            asset: String::new(),
            x0: 0,
            x1: WIDTH,
            height,
            scale: 1,
            px_per_second: f64::from(WIDTH).to_bits(),
            start_seconds: 0.0f64.to_bits(),
            color: [198, 243, 165],
        },
    );
    for pixel in tile.rgba.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    Ok(xhape_video::Thumbs {
        width: tile.width,
        height: tile.height,
        count: 1,
        every: 1,
        seconds: 0.0,
        jpeg: xhape_video::jpeg(&tile.rgba, tile.width as u16, tile.height as u16)?,
    })
}

fn strip_jpeg(
    path: &Path,
    made: std::result::Result<xhape_video::Thumbs, xhape_video::VideoError>,
) -> Result<(VideoThumbs, Vec<u8>)> {
    let made = made.map_err(|err| ProjectError::Invalid(format!("{}: {err}", path.display())))?;
    let meta = VideoThumbs {
        width: made.width,
        height: made.height,
        count: made.count,
        seconds: made.seconds,
        data: String::new(),
    };
    Ok((meta, made.jpeg))
}

/// What the timeline draws of a video's sound: its waveform, as for an audio file, and its tempo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSound {
    pub duration_seconds: f64,
    pub peaks_per_second: u32,
    /// `[min0, max0, min1, max1, ...]` as signed bytes, full scale at -128 and 127.
    pub peaks: Vec<i8>,
    /// Beats per minute, or `None` when the sound shows no steady pulse.
    pub bpm: Option<f64>,
}

/// Previews a mapping gesture without changing the project.
pub fn video_mapping_preview(
    screen: &xhape_project::mapping::VideoScreen,
    transform: &xhape_project::mapping::MappingTransform,
) -> Result<xhape_project::mapping::MappingPreview> {
    xhape_project::mapping::preview_mapping_transform(screen, transform)
}

/// Saves just the video output as a reusable preset.
pub fn video_output_preset_export(project: &Project, path: &Path) -> Result<()> {
    xhape_project::mapping::OutputPreset::from_output(&project.output).write(path)
}

/// What a video file holds, for the list of the converter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFileInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub frames: u64,
    pub alpha: bool,
}

impl VideoFileInfo {
    /// `codec 3840×2160`.
    pub fn label(&self) -> String {
        format!("{} {}×{}", self.codec, self.width, self.height)
    }

    /// About how many bytes a HAP copy takes, scaled down to `max_height` rows when given.
    pub fn hap_bytes(&self, max_height: Option<u32>) -> u64 {
        xhape_video::hap_bytes(self.width, self.height, self.frames, self.alpha, max_height)
    }
}

/// About how many bytes a HAP copy of a `width` by `height` video of `frames` frames takes, scaled
/// down to `max_height` rows when given (see [`xhape_video::hap_bytes`]).
pub fn hap_bytes(width: u32, height: u32, frames: u64, max_height: Option<u32>) -> u64 {
    xhape_video::hap_bytes(width, height, frames, false, max_height)
}

/// What a video file holds; `None` when FFmpeg cannot read it.
pub fn video_file_info(path: &Path) -> Option<VideoFileInfo> {
    let info = xhape_video::info(path).ok()?;
    Some(VideoFileInfo {
        codec: info.codec,
        width: info.width,
        height: info.height,
        frames: info.frames,
        alpha: info.alpha,
    })
}

/// Whether this build of FFmpeg can write HAP, for the inspector to offer the conversion.
pub fn video_hap_available() -> bool {
    xhape_video::hap_available()
}

/// How far a conversion has got, announced about once a percent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertProgress {
    pub asset: String,
    pub done: u64,
    pub total: u64,
}

/// Set while a conversion runs: one at a time, as it already uses the whole CPU.
static CONVERTING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

/// `<name> (HAP).mov` in `dir`, or `<name> (HAP 2).mov` and on when that file exists.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{name} (HAP).mov")),
            n => dir.join(format!("{name} (HAP {n}).mov")),
        })
        .find(|path| !path.exists())
        .unwrap_or_else(|| dir.join("video (HAP).mov"))
}

/// Whether a file can be made at `path`: the folder of an imported video may be read-only.
fn writable(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .is_ok_and(|_| std::fs::remove_file(path).is_ok())
}

/// Stops the conversion running, if any; its call answers with the error.
pub fn video_convert_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}
