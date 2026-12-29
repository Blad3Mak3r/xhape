//! Whether a file is there, asked of a drive that may never answer: one asleep, unplugged or on a network that is gone
//! can keep the system call for minutes, or for ever.

use std::path::{Component, Path, PathBuf};

use xhape_core::patience::{self, PATIENCE};

/// Whether `path` is a file. It can wait for [`PATIENCE`], so it is for a thread that may wait and never under a lock that
/// the UI takes. A drive that does not answer counts as one without the file.
pub fn is_file(path: &Path) -> bool {
    ask(path, |path| path.is_file())
}

/// `Ok` once `path` has answered; otherwise the error to show.
pub fn reach(path: &Path) -> crate::Result<()> {
    ask(path, |path| path.try_exists().is_ok_and(|there| there))
        .then_some(())
        .ok_or_else(|| crate::ProjectError::MissingAsset(path.to_string_lossy().into_owned()))
}

/// The drive or share `path` is on, as near as its text tells: the prefix on Windows, and elsewhere the first folders,
/// which reach the mounts of `/media/<user>`, `/mnt` and `/Volumes`.
fn place(path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(path);
    let deep = match folder.components().next() {
        Some(Component::Prefix(_)) => 2,
        _ => 4,
    };
    folder.components().take(deep).collect()
}

fn ask(path: &Path, look: impl FnOnce(&Path) -> bool + Send + 'static) -> bool {
    let place = place(path);
    let path = path.to_path_buf();
    patience::ask(&place.to_string_lossy(), PATIENCE, move || look(&path)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_of_a_drive_share_its_place() {
        let place = |path: &str| place(Path::new(path));
        assert_eq!(
            place("/media/ana/usb/one.mov"),
            place("/media/ana/usb/show/two.mov")
        );
        assert_ne!(
            place("/media/ana/usb/one.mov"),
            place("/media/ana/other/one.mov")
        );
    }

    #[test]
    fn a_file_is_found_and_a_folder_or_nothing_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.wav");
        std::fs::write(&file, "x").unwrap();
        assert!(is_file(&file));
        assert!(!is_file(dir.path()));
        assert!(!is_file(&dir.path().join("b.wav")));
        assert!(reach(dir.path()).is_ok());
        assert!(reach(&dir.path().join("b.wav")).is_err());
    }
}
