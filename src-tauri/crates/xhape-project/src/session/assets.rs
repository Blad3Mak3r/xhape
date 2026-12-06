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
use crate::model::{AudioAsset, VIDEO_DIR, VideoAsset};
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

impl Session {
    /// The bytes of an asset, from wherever the session knows them to be.
    pub fn asset_bytes(&self, asset: &AudioAsset) -> Result<Vec<u8>> {
        if let Some(link) = &asset.link {
            return fs::read(&link.path).map_err(|_| ProjectError::MissingAsset(link.path.clone()));
        }
        match self.sources.get(&asset.id) {
            Some(AssetSource::Disk(path)) => Ok(fs::read(path)?),
            Some(AssetSource::Archive(path)) => {
                let (_, mut archive) = archive::open(path)?;
                let mut bytes = Vec::new();
                archive.asset_reader(&asset.file)?.read_to_end(&mut bytes)?;
                Ok(bytes)
            }
            None => Err(ProjectError::MissingAsset(asset.id.clone())),
        }
    }

    /// Where the file of a video is, without ever copying anything: the imported file itself, the
    /// copy of an embedded entry already in `cache`, or the job that makes that copy. Cheap, so it
    /// is safe under the session lock; run the job ([`VideoExtract::run`]) after releasing it.
    pub fn video_lookup(&self, asset: &VideoAsset, cache: &Path) -> Result<VideoLookup> {
        if let Some(link) = &asset.link {
            // Offline media is an error for this one video, which its caller shows as offline.
            return Path::new(&link.path)
                .is_file()
                .then(|| VideoLookup::Ready(PathBuf::from(&link.path)))
                .ok_or_else(|| ProjectError::MissingAsset(link.path.clone()));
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

    /// The media of the document, linked or embedded, and which of them are offline.
    pub fn media_list(&self) -> media::MediaList {
        self.document.as_ref().map_or(
            media::MediaList {
                items: Vec::new(),
                missing: 0,
            },
            |d| media::list(&d.project),
        )
    }

    /// Links the media `id` to the file at `file`, and the other offline media found beside it.
    /// Answers with how many it linked.
    pub fn media_relink(&mut self, id: &str, file: &Path) -> Result<(ProjectState, usize)> {
        let mut count = 0;
        let state = self.change(|project, _| {
            count = media::relink(project, id, file)?;
            Ok(())
        })?;
        Ok((state, count))
    }

    /// Looks for the offline media in `folder` and under it. Answers with how many it found and how
    /// many are still offline.
    pub fn media_search(&mut self, folder: &Path) -> Result<(ProjectState, usize, usize)> {
        let (mut found, mut left) = (0, 0);
        let state = self.change(|project, _| {
            (found, left) = media::search_folder(project, folder)?;
            Ok(())
        })?;
        Ok((state, found, left))
    }

    /// What collecting the media would copy, for [`media::CollectPlan::run`] to do without the
    /// session. The project must be saved: the media goes beside its file.
    pub fn media_collect_plan(&self) -> Result<media::CollectPlan> {
        let document = self.document.as_ref().ok_or_else(no_project)?;
        let xhape_file = document
            .path
            .as_deref()
            .ok_or_else(|| ProjectError::Invalid("media.error.unsaved".into()))?;
        media::plan_collect(
            &document.project,
            xhape_file,
            |id| self.sources.get(id).cloned(),
            archive::entry_size,
        )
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

    /// The stored waveform of an asset, without decoding it: one generated in this session, or the one
    /// in the `.xhape` the asset is read from if it was made from the same audio.
    pub fn preview(&self, asset: &AudioAsset) -> Result<Option<Preview>> {
        if let Some(stored) = self.previews.get(&asset.id) {
            return Ok(Some(stored.preview.clone()));
        }
        if asset.link.is_some() {
            // Linked audio has no entry in the archive, so its stamp is the file's own.
            let (Some(stamp), Some(path)) = (self.stamp_of(asset, None), self.path()) else {
                return Ok(None);
            };
            return archive::read_preview_of(path, asset, Some(stamp)).or(Ok(None));
        }
        match self.sources.get(&asset.id) {
            Some(AssetSource::Archive(path)) => archive::read_preview(path, asset),
            _ => Ok(None),
        }
    }

    /// The file the document was opened from or saved to.
    pub(super) fn path(&self) -> Option<&Path> {
        self.document.as_ref()?.path.as_deref()
    }

    /// What identifies the audio a preview was made from: the size and CRC of its bytes, or for
    /// linked audio (read without the bytes) its size and modification time. `None` when a linked
    /// file is gone.
    pub fn stamp_of(&self, asset: &AudioAsset, bytes: Option<&[u8]>) -> Option<AudioStamp> {
        let Some(link) = &asset.link else {
            return bytes.map(AudioStamp::of);
        };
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

    /// Keeps the waveform of the audio with this `stamp` for the next save.
    pub fn remember_preview(&mut self, asset: &AudioAsset, stamp: AudioStamp, preview: Preview) {
        std::sync::Arc::make_mut(&mut self.previews)
            .insert(asset.id.clone(), StoredPreview { stamp, preview });
    }
}
