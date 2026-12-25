//! The automatic update: look for a newer release and install it.
//!
//! What finds and installs a release is the [`Updater`] the platform gives the app (a Tauri
//! plugin today). The window only shows what these methods answer: a check finds a release or
//! not, an install downloads it, verifies its signature and restarts the app. Xhape drives
//! timecode on stage, so an install is refused while the transport plays.

use std::sync::{Arc, Mutex, PoisonError, RwLock, mpsc};
use std::time::Duration;

use serde::{Serialize, Serializer};
use xhape_engine::network;

use crate::App;
use crate::transport::is_playing;

/// How long the launcher waits for the release server: a slow network must not hold a show back.
const LAUNCH_WAIT: Duration = Duration::from_secs(5);

/// A release newer than the running app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

/// Finds and installs releases. The platform keeps what it found, so [`Updater::install`] installs
/// the release the last [`Updater::check`] found.
pub trait Updater: Send + Sync {
    /// The release newer than the running app, or `None` when the app is up to date.
    fn check(&self) -> Result<Option<UpdateInfo>, String>;

    /// Downloads and installs the release found, telling `progress` the bytes of each chunk and
    /// the total when it is known, and restarts the app.
    fn install(&self, progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String>;
}

/// The updater of an app that set none: there is never a release.
pub(crate) struct NoUpdater;

impl Updater for NoUpdater {
    fn check(&self) -> Result<Option<UpdateInfo>, String> {
        Ok(None)
    }

    fn install(&self, _progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
        Err("there is no updater".into())
    }
}

/// The updater and the release its last check found, waiting for the install.
pub struct Updates {
    updater: RwLock<Arc<dyn Updater>>,
    pending: Mutex<Option<UpdateInfo>>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            updater: RwLock::new(Arc::new(NoUpdater)),
            pending: Mutex::default(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("stop the transport before installing an update")]
    Playing,
    #[error("check for updates first")]
    NothingPending,
    #[error("{0}")]
    Updater(String),
}

impl Serialize for UpdateError {
    /// The window translates the two codes; any other error is shown as the updater worded it.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Playing => serializer.serialize_str("updatePlaying"),
            Self::NothingPending => serializer.serialize_str("updateNothingPending"),
            Self::Updater(err) => serializer.serialize_str(err),
        }
    }
}

impl App {
    /// Gives the app the updater of the platform.
    pub fn set_updater(&self, updater: Arc<dyn Updater>) {
        *self
            .updates
            .updater
            .write()
            .unwrap_or_else(PoisonError::into_inner) = updater;
    }

    fn updater(&self) -> Arc<dyn Updater> {
        Arc::clone(
            &self
                .updates
                .updater
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Looks for a release newer than the running app. `None` means the app is up to date.
    pub fn update_check(&self) -> Result<Option<UpdateInfo>, UpdateError> {
        let found = match self.updater().check() {
            Ok(found) => found,
            Err(err) => {
                log::warn!("update check failed: {err}");
                return Err(UpdateError::Updater(err));
            }
        };
        match &found {
            Some(update) => log::info!("update {} is available", update.version),
            None => log::info!("the app is up to date"),
        }
        *self
            .updates
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = found.clone();
        Ok(found)
    }

    /// Whether the launcher looks for a release: the user asked for it and the computer has a network.
    pub fn update_wanted_on_launch(&self) -> bool {
        self.preferences_get()
            .is_ok_and(|prefs| prefs.check_updates)
            && network::interfaces().is_ok_and(|found| !found.is_empty())
    }

    /// [`Self::update_check`] for the launcher: a check that fails or takes too long finds nothing,
    /// so the show opens all the same.
    pub fn update_check_on_launch(self: &Arc<Self>) -> Option<UpdateInfo> {
        self.update_check_within(LAUNCH_WAIT)
    }

    fn update_check_within(self: &Arc<Self>, wait: Duration) -> Option<UpdateInfo> {
        let (answer, found) = mpsc::channel();
        let app = Arc::clone(self);
        std::thread::Builder::new()
            .name("xhape-update-check".into())
            .spawn(move || {
                let _ = answer.send(app.update_check().ok().flatten());
            })
            .inspect_err(|err| log::warn!("no thread to check for updates: {err}"))
            .ok()?;
        found
            .recv_timeout(wait)
            .inspect_err(|_| log::warn!("the update check took too long: opening without it"))
            .ok()?
    }

    /// Downloads the release [`Self::update_check`] found, installs it and restarts the app.
    pub fn update_install(
        &self,
        mut progress: impl FnMut(usize, Option<u64>),
    ) -> Result<(), UpdateError> {
        if is_playing(self.output()) {
            return Err(UpdateError::Playing);
        }
        // Taken out so the lock is not held while downloading.
        let update = self
            .updates
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(UpdateError::NothingPending)?;
        log::info!("installing update {}", update.version);
        if let Err(err) = self.updater().install(&mut progress) {
            log::warn!("update could not be installed: {err}");
            return Err(UpdateError::Updater(err));
        }
        log::info!("update installed, restarting");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Option<UpdateInfo>);

    impl Updater for Fake {
        fn check(&self) -> Result<Option<UpdateInfo>, String> {
            Ok(self.0.clone())
        }

        fn install(&self, progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
            progress(10, Some(10));
            Ok(())
        }
    }

    fn release() -> UpdateInfo {
        UpdateInfo {
            version: "9.9.9".into(),
            notes: None,
            date: None,
        }
    }

    fn app(found: Option<UpdateInfo>) -> App {
        let app = App::new(crate::Paths {
            data: "data".into(),
            logs: "logs".into(),
            cache: "cache".into(),
        });
        app.set_updater(Arc::new(Fake(found)));
        app
    }

    #[test]
    fn install_should_need_a_check_that_found_a_release() {
        let app = app(Some(release()));

        assert!(matches!(
            app.update_install(|_, _| {}),
            Err(UpdateError::NothingPending)
        ));
        assert_eq!(app.update_check().unwrap(), Some(release()));

        let mut chunks = Vec::new();
        app.update_install(|chunk, total| chunks.push((chunk, total)))
            .unwrap();
        assert_eq!(chunks, [(10, Some(10))]);
        // The release is taken: a second install needs a new check.
        assert!(matches!(
            app.update_install(|_, _| {}),
            Err(UpdateError::NothingPending)
        ));
    }

    #[test]
    fn check_should_find_nothing_when_up_to_date() {
        assert_eq!(app(None).update_check().unwrap(), None);
    }

    #[test]
    fn launch_check_should_be_off_until_asked_for() {
        use crate::preferences::Change;

        let dir = tempfile::tempdir().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
            cache: dir.path().to_path_buf(),
        });
        assert!(!app.preferences_get().unwrap().check_updates);
        assert!(!app.update_wanted_on_launch());

        app.preferences_change(Change::CheckUpdates { on: true })
            .unwrap();

        assert!(app.preferences_get().unwrap().check_updates);
        // A runner may have no network, and then there is nothing to ask.
        let connected = network::interfaces().is_ok_and(|found| !found.is_empty());
        assert_eq!(app.update_wanted_on_launch(), connected);
    }

    #[test]
    fn launch_check_should_give_up_on_a_failed_or_silent_server() {
        struct Failing;
        impl Updater for Failing {
            fn check(&self) -> Result<Option<UpdateInfo>, String> {
                Err("no net".into())
            }
            fn install(&self, _: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
                unreachable!()
            }
        }
        /// Answers only once the test is over.
        struct Silent(Mutex<mpsc::Receiver<()>>);
        impl Updater for Silent {
            fn check(&self) -> Result<Option<UpdateInfo>, String> {
                let _ = self.0.lock().unwrap().recv();
                Ok(Some(release()))
            }
            fn install(&self, _: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
                unreachable!()
            }
        }

        let app = Arc::new(app(Some(release())));
        assert_eq!(app.update_check_on_launch(), Some(release()));

        app.set_updater(Arc::new(Failing));
        assert_eq!(app.update_check_on_launch(), None);

        let (_hold, silence) = mpsc::channel();
        app.set_updater(Arc::new(Silent(Mutex::new(silence))));
        assert_eq!(app.update_check_within(Duration::from_millis(20)), None);
    }

    #[test]
    fn errors_should_serialize_as_codes_or_the_updaters_words() {
        let json = |err: UpdateError| serde_json::to_string(&err).unwrap();

        assert_eq!(json(UpdateError::Playing), "\"updatePlaying\"");
        assert_eq!(
            json(UpdateError::NothingPending),
            "\"updateNothingPending\""
        );
        assert_eq!(json(UpdateError::Updater("no net".into())), "\"no net\"");
    }
}
