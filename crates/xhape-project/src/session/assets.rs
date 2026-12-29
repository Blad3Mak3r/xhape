//! Reading the bytes of the assets, the media list and the stored waveforms.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};

use super::{ProjectState, Session, no_project};
use crate::archive::{self, AssetSource};
use crate::error::{ProjectError, Result};
use crate::media;
use crate::model::{AudioAsset, Project, VIDEO_DIR, VideoAsset};
use crate::preview::{AudioStamp, Preview, StoredPreview};

/// Where the file of a video is: ready, or still inside the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoLookup {
    Ready(PathBuf),
    Extract(VideoExtract),
}

/// The copy of one embedded video out of its archive into the cache. It owns what it needs and takes
/// no [`Session`], so it cannot run under the session lock by accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoExtract {
    archive: PathBuf,
    entry: String,
    target: PathBuf,
}

/// The targets being copied now, so two threads never write the same file.
static EXTRACTING: (Mutex<BTreeSet<PathBuf>>, Condvar) =
    (Mutex::new(BTreeSet::new()), Condvar::new());

impl VideoExtract {
    /// The archive entry this copies.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// Copies the entry (once: a thread that finds it being copied waits for that copy) and answers
    /// with the file. Slow for a large video: never call it under a lock or on a render thread.
    pub fn run(&self) -> Result<PathBuf> {
        let (busy, done) = &EXTRACTING;
        let mut busy_now = busy.lock().unwrap_or_else(PoisonError::into_inner);
        while busy_now.contains(&self.target) {
            busy_now = done.wait(busy_now).unwrap_or_else(PoisonError::into_inner);
        }
        if self.target.is_file() {
            return Ok(self.target.clone());
        }
        busy_now.insert(self.target.clone());
        drop(busy_now);
        let copied = self.copy();
        busy.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.target);
        done.notify_all();
        copied.map(|()| self.target.clone())
    }

    fn copy(&self) -> Result<()> {
        if let Some(cache) = self.target.parent() {
            fs::create_dir_all(cache)?;
        }
        let (_, mut archive) = archive::open(&self.archive)?;
        // Written aside first, so a copy cut short is never taken for the video.
        let mut partial = self.target.clone().into_os_string();
        partial.push(".part");
        let partial = PathBuf::from(partial);
        std::io::copy(
            &mut archive.video_reader(&self.entry)?,
            &mut fs::File::create(&partial)?,
        )?;
        fs::rename(&partial, &self.target)?;
        Ok(())
    }
}

/// Reads the audio of one asset. It owns what it needs and takes no [`Session`], as a drive can take long to answer and
/// every edit waits for the session.
#[derive(Debug, Clone)]
pub struct AudioReader {
    asset: AudioAsset,
    source: Option<AssetSource>,
    /// The `.xhape` of the document, which holds the waveforms of the linked audio.
    document: Option<PathBuf>,
    /// The waveform generated in this session.
    stored: Option<Preview>,
}

impl AudioReader {
    /// The bytes of the asset, from wherever the session knows them to be.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        if let Some(link) = &self.asset.link {
            // Asked first because it gives up on a drive that does not answer.
            if !media::is_file(Path::new(&link.path)) {
                return Err(ProjectError::MissingAsset(link.path.clone()));
            }
            return fs::read(&link.path).map_err(|_| ProjectError::MissingAsset(link.path.clone()));
        }
        match &self.source {
            Some(AssetSource::Disk(path)) => Ok(fs::read(path)?),
            Some(AssetSource::Archive(path)) => {
                let (_, mut archive) = archive::open(path)?;
                let mut bytes = Vec::new();
                archive
                    .asset_reader(&self.asset.file)?
                    .read_to_end(&mut bytes)?;
                Ok(bytes)
            }
            None => Err(ProjectError::MissingAsset(self.asset.id.clone())),
        }
    }

    /// The stored waveform of the asset, without decoding it: one generated in this session, or the one
    /// in the `.xhape` the asset is read from if it was made from the same audio.
    pub fn preview(&self) -> Result<Option<Preview>> {
        if let Some(stored) = &self.stored {
            return Ok(Some(stored.clone()));
        }
        if self.asset.link.is_some() {
            // Linked audio has no entry in the archive, so its stamp is the file's own.
            let (Some(stamp), Some(path)) = (self.stamp(None), &self.document) else {
                return Ok(None);
            };
            return archive::read_preview_of(path, &self.asset, Some(stamp)).or(Ok(None));
        }
        match &self.source {
            Some(AssetSource::Archive(path)) => archive::read_preview(path, &self.asset),
            _ => Ok(None),
        }
    }

    /// What identifies the audio a preview was made from: the size and CRC of its bytes, or for
    /// linked audio (read without the bytes) its size and modification time. `None` when a linked
    /// file is gone.
    pub fn stamp(&self, bytes: Option<&[u8]>) -> Option<AudioStamp> {
        let Some(link) = &self.asset.link else {
            return bytes.map(AudioStamp::of);
        };
        if !media::is_file(Path::new(&link.path)) {
            return None;
        }
        let meta = fs::metadata(&link.path).ok()?;
        let seconds = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());
        Some(AudioStamp {
            size: meta.len(),
            crc32: crc32fast::hash(&seconds.to_le_bytes()),
        })
    }
}

impl Session {
    /// What reads the audio of `asset`, to use after releasing the session.
    pub fn audio_reader(&self, asset: &AudioAsset) -> AudioReader {
        AudioReader {
            asset: asset.clone(),
            source: self.sources.get(&asset.id).cloned(),
            document: self.path().map(Path::to_path_buf),
            stored: self.previews.get(&asset.id).map(|s| s.preview.clone()),
        }
    }

    /// The bytes of an asset. It reads the file under the session lock: only for opening a project.
    pub fn asset_bytes(&self, asset: &AudioAsset) -> Result<Vec<u8>> {
        self.audio_reader(asset).bytes()
    }

    /// Where the file of a video is, without ever copying anything: the imported file itself, the
    /// copy of an embedded entry already in `cache`, or the job that makes that copy. It is safe under the
    /// session lock: a linked file, which can be on a drive that does not answer, is not looked at, so it can be
    /// missing. Run the job ([`VideoExtract::run`]) after releasing the lock.
    pub fn video_lookup(&self, asset: &VideoAsset, cache: &Path) -> Result<VideoLookup> {
        if let Some(link) = &asset.link {
            return Ok(VideoLookup::Ready(PathBuf::from(&link.path)));
        }
        match self.sources.get(&asset.id) {
            Some(AssetSource::Disk(path)) => Ok(VideoLookup::Ready(path.clone())),
            Some(AssetSource::Archive(path)) => {
                let name = asset.file.strip_prefix(VIDEO_DIR).unwrap_or(&asset.file);
                let target = cache.join(name);
                if target.is_file() {
                    return Ok(VideoLookup::Ready(target));
                }
                Ok(VideoLookup::Extract(VideoExtract {
                    archive: path.clone(),
                    entry: asset.file.clone(),
                    target,
                }))
            }
            None => Err(ProjectError::MissingAsset(asset.id.clone())),
        }
    }

    /// A file FFmpeg can open for a video, when it is ready: the imported file itself or the copy of
    /// its archive entry in `cache`. An embedded video not copied yet is [`ProjectError::Extracting`]
    /// instead of being copied here, so this never blocks (it is for the render and player threads).
    pub fn video_path(&self, asset: &VideoAsset, cache: &Path) -> Result<PathBuf> {
        match self.video_lookup(asset, cache)? {
            VideoLookup::Ready(path) => Ok(path),
            VideoLookup::Extract(job) => Err(ProjectError::Extracting(job.entry)),
        }
    }

    /// Like [`Self::video_lookup`], for a video of the document known by its id.
    pub fn video_lookup_id(&self, id: &str, cache: &Path) -> Result<VideoLookup> {
        let document = self.document.as_ref().ok_or_else(no_project)?;
        let asset = document
            .project
            .videos
            .iter()
            .find(|video| video.id == id)
            .ok_or_else(|| ProjectError::MissingAsset(id.to_owned()))?;
        self.video_lookup(asset, cache)
    }

    /// Like [`Self::video_path`], for a video of the document known by its id.
    pub fn video_file(&self, id: &str, cache: &Path) -> Result<PathBuf> {
        match self.video_lookup_id(id, cache)? {
            VideoLookup::Ready(path) => Ok(path),
            VideoLookup::Extract(job) => Err(ProjectError::Extracting(job.entry)),
        }
    }

    /// The copies the embedded videos of the document still need, for a background thread to make.
    pub fn pending_video_extracts(&self, cache: &Path) -> Vec<VideoExtract> {
        let Some(document) = &self.document else {
            return Vec::new();
        };
        document
            .project
            .videos
            .iter()
            .filter_map(|video| match self.video_lookup(video, cache) {
                Ok(VideoLookup::Extract(job)) => Some(job),
                _ => None,
            })
            .collect()
    }

    /// Links the media of the document to where `found` has them, a copy of the project that [`media::relink`] or
    /// [`media::search_folder`] worked on without the session.
    pub fn media_links(&mut self, found: &Project) -> Result<ProjectState> {
        self.change(|project, _| {
            media::take_links(project, found);
            Ok(())
        })
    }

    /// What finds out what collecting the media would copy, and then [`media::CollectPlan::run`] does, both without the
    /// session as they look at the files. The project must be saved: the media goes beside its file.
    pub fn media_collect_plan(
        &self,
    ) -> Result<impl FnOnce() -> Result<media::CollectPlan> + use<>> {
        let document = self.document.as_ref().ok_or_else(no_project)?;
        let xhape_file = document
            .path
            .clone()
            .ok_or_else(|| ProjectError::Invalid("media.error.unsaved".into()))?;
        let (project, sources) = (document.project.clone(), self.sources.clone());
        Ok(move || {
            media::plan_collect(
                &project,
                &xhape_file,
                |id| sources.get(id).cloned(),
                archive::entry_size,
            )
        })
    }

    /// Links the media to the files [`media::CollectPlan::run`] made. The project is changed, so it
    /// must be saved to keep them; that save leaves the media out of the archive.
    pub fn media_collect_apply(&mut self, placed: &[(String, PathBuf)]) -> Result<ProjectState> {
        let xhape_file = self.path().map(Path::to_path_buf);
        let embedded: HashSet<String> = self
            .document
            .iter()
            .flat_map(|d| {
                let audio = d.project.assets.iter().filter(|a| a.link.is_none());
                let video = d.project.videos.iter().filter(|v| v.link.is_none());
                audio
                    .map(|a| a.id.clone())
                    .chain(video.map(|v| v.id.clone()))
            })
            .collect();
        let state = self.change(|project, _| {
            media::apply_collected(project, placed);
            if let Some(xhape_file) = &xhape_file {
                media::relativize(project, xhape_file);
            }
            Ok(())
        })?;
        // An undo can bring the embedded asset back: it re-embeds from the collected copy.
        for (id, dest) in placed.iter().filter(|(id, _)| embedded.contains(id)) {
            self.sources
                .insert(id.clone(), AssetSource::Disk(dest.clone()));
        }
        Ok(state)
    }

    /// The file the document was opened from or saved to.
    pub(super) fn path(&self) -> Option<&Path> {
        self.document.as_ref()?.path.as_deref()
    }

    /// Keeps the waveform of the audio with this `stamp` for the next save.
    pub fn remember_preview(&mut self, asset: &AudioAsset, stamp: AudioStamp, preview: Preview) {
        std::sync::Arc::make_mut(&mut self.previews)
            .insert(asset.id.clone(), StoredPreview { stamp, preview });
    }
}
