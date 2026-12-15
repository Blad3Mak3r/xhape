//! The VJ media library: the user's list of media folders and files, kept in the app data folder
//! (`vj-media-library.json`), and what is asked of it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use xhape_project::vj_library::{LibraryKind, LibraryOp, LibraryView, VjLibrary};
use xhape_project::{ProjectError, Result, VideoAsset};

use crate::App;
use crate::video::VideoThumbs;

static STORE: Mutex<()> = Mutex::new(());
static EDITING: Mutex<()> = Mutex::new(());

fn read(path: &Path) -> Result<VjLibrary> {
    let bytes = {
        let _guard = STORE.lock().unwrap_or_else(PoisonError::into_inner);
        fs::read(path)
    };
    match bytes {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(VjLibrary::default()),
        Err(err) => Err(err.into()),
    }
}

fn save(path: &Path, library: &VjLibrary) -> Result<()> {
    let bytes = serde_json::to_vec(library)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes)?;
    let _guard = STORE.lock().unwrap_or_else(PoisonError::into_inner);
    fs::rename(temp, path)?;
    Ok(())
}

impl App {
    fn vj_library_file(&self) -> PathBuf {
        self.paths().data.join("vj-media-library.json")
    }

    /// Lists the library or changes it with `op`, and answers with what the window shows.
    pub fn vj_media_library(
        &self,
        op: LibraryOp,
        query: &str,
        kind: LibraryKind,
        favorites: bool,
        scope: Option<&Path>,
        legacy: Option<Vec<VideoAsset>>,
    ) -> Result<LibraryView> {
        let path = self.vj_library_file();
        let library = if matches!(op, LibraryOp::List) && legacy.is_none() {
            read(&path)?
        } else {
            // Serialize changes to avoid lost updates, while reads can serve the previous scan.
            let _editing = EDITING.lock().unwrap_or_else(PoisonError::into_inner);
            let mut library = read(&path)?;
            let migrated = legacy.is_some_and(|videos| library.migrate(&videos));
            if library.change(op)? || migrated {
                save(&path, &library)?;
            }
            library
        };
        Ok(library.view(query, kind, favorites, scope))
    }

    /// The poster of a file of the library, as a JPEG with its description.
    pub fn vj_library_poster(&self, path: &Path) -> Result<(VideoThumbs, Vec<u8>)> {
        crate::video::files::poster_jpeg(path)
    }

    /// The thumbnails of a hover over a file of the library, which refuses one that is not in it.
    pub fn vj_library_hover(&self, path: &Path, moving: bool) -> Result<VideoThumbs> {
        if !read(&self.vj_library_file())?.contains(path) {
            return Err(ProjectError::Invalid("media is not in the library".into()));
        }
        crate::video::files::hover_thumbs(path, moving)
    }
}
