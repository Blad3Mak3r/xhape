//! Whether a file is there, asked of a drive that may never answer: one asleep, unplugged or on a network that is gone
//! can keep the system call for minutes, or for ever.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long a drive may take to answer: a disk that was asleep takes some seconds to spin up.
const PATIENCE: Duration = Duration::from_secs(10);

/// The places that did not answer in time and still have not, so the next file of one is not waited for.
static SILENT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Whether `path` is a file. It can wait for [`PATIENCE`], so it is for a thread that may wait and never under a lock that
/// the UI takes. A drive that does not answer counts as one without the file.
pub fn is_file(path: &Path) -> bool {
    ask(path, PATIENCE, |path| path.is_file())
}

/// `Ok` once `path` has answered; otherwise the error to show.
pub fn reach(path: &Path) -> crate::Result<()> {
    ask(path, PATIENCE, |path| {
        path.try_exists().is_ok_and(|there| there)
    })
    .then_some(())
    .ok_or_else(|| crate::ProjectError::MissingAsset(path.to_string_lossy().into_owned()))
}

fn silent() -> MutexGuard<'static, Option<HashSet<PathBuf>>> {
    SILENT.lock().unwrap_or_else(PoisonError::into_inner)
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

fn ask(path: &Path, patience: Duration, look: impl FnOnce(&Path) -> bool + Send + 'static) -> bool {
    let place = place(path);
    if silent()
        .as_ref()
        .is_some_and(|silent| silent.contains(&place))
    {
        return false;
    }
    let (tell, answer) = mpsc::channel();
    let asked = std::thread::Builder::new()
        .name("xhape-presence".into())
        .spawn({
            let (path, place) = (path.to_path_buf(), place.clone());
            move || {
                let _ = tell.send(look(&path));
                // After the answer: whoever gives up looks for it once more with the lock held.
                if let Some(silent) = silent().as_mut() {
                    silent.remove(&place);
                }
            }
        });
    if asked.is_err() {
        return false;
    }
    match answer.recv_timeout(patience) {
        Ok(found) => found,
        Err(RecvTimeoutError::Disconnected) => false,
        Err(RecvTimeoutError::Timeout) => {
            let mut silent = silent();
            if let Ok(found) = answer.try_recv() {
                return found;
            }
            silent.get_or_insert_default().insert(place);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_drive_that_does_not_answer_is_waited_for_once_and_asked_again_when_it_does() {
        let (answer, stuck) = mpsc::channel::<()>();
        let first = Path::new("/stuck/user/drive/one.mov");
        let short = Duration::from_millis(50);
        assert!(!ask(first, short, move |_| stuck.recv().is_ok()));

        let started = Instant::now();
        let second = Path::new("/stuck/user/drive/show/two.mov");
        assert!(!ask(second, Duration::from_secs(30), |_| true));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "it was waited for again"
        );
        assert!(ask(Path::new("/other/user/drive/a.mov"), PATIENCE, |_| {
            true
        }));

        answer.send(()).unwrap();
        while silent()
            .as_ref()
            .is_some_and(|all| all.contains(&place(first)))
        {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ask(second, PATIENCE, |_| true));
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
