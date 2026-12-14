//! The folders the application keeps its files in.

use std::path::PathBuf;

/// The app's identifier (`tauri.conf.json`), which names its folder in the system's app data.
pub const IDENTIFIER: &str = "app.xhape.desktop";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Preferences, recents and the other per-installation files.
    pub data: PathBuf,
    /// The rotating `xhape.log`.
    pub logs: PathBuf,
    /// What can be made again: the microphone takes before they are saved.
    pub cache: PathBuf,
}

impl Paths {
    /// The folders Tauri v2's path resolver gives `IDENTIFIER` (`app_data_dir`, `app_log_dir`, `app_cache_dir`).
    pub fn system() -> Option<Self> {
        Some(Self {
            data: dirs::data_dir()?.join(IDENTIFIER),
            cache: dirs::cache_dir()?.join(IDENTIFIER),
            #[cfg(target_os = "macos")]
            logs: dirs::home_dir()?.join("Library/Logs").join(IDENTIFIER),
            #[cfg(not(target_os = "macos"))]
            logs: dirs::data_local_dir()?.join(IDENTIFIER).join("logs"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_paths_should_follow_the_identifier_folder_rule() {
        let Some(paths) = Paths::system() else {
            return;
        };

        assert_eq!(paths.data, dirs::data_dir().unwrap().join(IDENTIFIER));
        assert_eq!(paths.cache, dirs::cache_dir().unwrap().join(IDENTIFIER));
        #[cfg(target_os = "macos")]
        assert_eq!(
            paths.logs,
            dirs::home_dir()
                .unwrap()
                .join("Library/Logs")
                .join(IDENTIFIER)
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            paths.logs,
            dirs::data_local_dir()
                .unwrap()
                .join(IDENTIFIER)
                .join("logs")
        );
    }
}
