//! The updater of the Slint shell: it reads the `latest.json` of the newest GitHub Release, the
//! one the Tauri app reads, checks the minisign signature of the file with the same public key and
//! installs it (K2 of plans/slint-migration.md). The installers come from cargo-packager
//! (`Packager.toml`); a copy installed by the package manager is updated by it, not here.

use std::cell::RefCell;
use std::ffi::OsString;
use std::sync::{Mutex, PoisonError};

use cargo_packager_updater::semver::Version;
use cargo_packager_updater::url::Url;
use cargo_packager_updater::{
    Config, Update, Updater as Packager, UpdaterBuilder, WindowsConfig, WindowsUpdateInstallMode,
};
use xhape_app::update::{UpdateInfo, Updater};

/// The manifest the release workflow uploads; GitHub resolves `latest` to the newest published
/// Release and skips pre-releases.
const ENDPOINT: &str = "https://github.com/Blad3Mak3r/xhape/releases/latest/download/latest.json";

/// The public half of the key that signs the releases, the one of `src-tauri/tauri.conf.json`, so
/// installed copies update across the switch from the Tauri app. Never change it with the private
/// half still in use: copies carrying the old one would refuse every later release.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEYxNzQwQkY0ODk5OTdCOEYKUldTUGU1bUo5QXQwOGRmaUltMkYxVEVzVWJ6VGVZWDZGNmJZU1cvUSsxbGpUWFlFUmdxelQydWoK";

/// Finds and installs releases with cargo-packager-updater. The release found waits here for the
/// install.
pub struct PackagerUpdater {
    endpoints: Vec<Url>,
    found: Mutex<Option<Update>>,
}

impl Default for PackagerUpdater {
    fn default() -> Self {
        Self::with_endpoint(ENDPOINT.parse().expect("the endpoint is a valid URL"))
    }
}

impl PackagerUpdater {
    fn with_endpoint(endpoint: Url) -> Self {
        Self {
            endpoints: vec![endpoint],
            found: Mutex::default(),
        }
    }

    /// Why this copy cannot replace itself, when it cannot: on Linux only an AppImage can.
    fn blocker(appimage: Option<&OsString>) -> Option<&'static str> {
        (cfg!(target_os = "linux") && appimage.is_none())
            .then_some("this copy was installed with a package: update it with the package manager")
    }

    fn updater(&self) -> Result<Packager, String> {
        let current = env!("CARGO_PKG_VERSION")
            .parse::<Version>()
            .map_err(|err| err.to_string())?;
        let config = Config {
            endpoints: self.endpoints.clone(),
            pubkey: PUBKEY.into(),
            windows: Some(WindowsConfig {
                installer_args: None,
                install_mode: Some(WindowsUpdateInstallMode::Passive),
            }),
        };
        UpdaterBuilder::new(current, config)
            .build()
            .map_err(|err| err.to_string())
    }

    /// Asks the endpoint for a release newer than this one and keeps it for [`Updater::install`].
    fn find(&self) -> Result<Option<UpdateInfo>, String> {
        let found = self.updater()?.check().map_err(|err| err.to_string())?;
        let info = found.as_ref().map(|update| UpdateInfo {
            version: update.version.clone(),
            notes: update.body.clone(),
            date: update.date.map(|date| date.to_string()),
        });
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = found;
        Ok(info)
    }
}

impl Updater for PackagerUpdater {
    fn check(&self) -> Result<Option<UpdateInfo>, String> {
        if let Some(why) = Self::blocker(std::env::var_os("APPIMAGE").as_ref()) {
            return Err(why.into());
        }
        self.find()
    }

    fn install(&self, progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
        // Taken out so the lock is not held while downloading.
        let update = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or("check for updates first")?;
        let progress = RefCell::new(progress);
        // The Windows installer starts and ends this process itself; an AppImage is replaced in place.
        update
            .download_and_install_extended(
                |chunk, total| (progress.borrow_mut())(chunk, total),
                || {},
            )
            .map_err(|err| err.to_string())?;
        relaunch()
    }
}

/// Starts the new copy and ends this one.
fn relaunch() -> Result<(), String> {
    let path = std::env::var_os("APPIMAGE")
        .map(Into::into)
        .or_else(|| std::env::current_exe().ok())
        .ok_or("cannot find the program to start again")?;
    std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map_err(|err| err.to_string())?;
    log::logger().flush();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// Serves `body` (or an empty 204) to the next request and returns the address to ask.
    fn serve(body: Option<String>) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let url = format!("http://{}/latest.json", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let reply = match body {
                Some(body) => format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                ),
                None => "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n".into(),
            };
            stream.write_all(reply.as_bytes()).unwrap();
        });
        url.parse().unwrap()
    }

    /// A manifest the way the native release writes it: the Tauri fields plus `format`.
    fn manifest(version: &str) -> String {
        let target = cargo_packager_updater::target().expect("a supported platform");
        let (file, format) = if target.starts_with("windows") {
            ("Xhape_x64-setup.exe", "nsis")
        } else {
            ("Xhape_amd64.AppImage", "appimage")
        };
        format!(
            r#"{{"version":"{version}","notes":"Notes","pub_date":"2026-12-14T10:00:00Z",
            "platforms":{{"{target}":{{"url":"https://example.invalid/{file}","signature":"c2ln","format":"{format}"}}}}}}"#
        )
    }

    #[test]
    fn a_newer_release_should_be_found_and_kept_for_the_install() {
        let updater = PackagerUpdater::with_endpoint(serve(Some(manifest("99.0.0"))));

        let found = updater.find().unwrap().expect("a newer release");

        assert_eq!(found.version, "99.0.0");
        assert_eq!(found.notes.as_deref(), Some("Notes"));
        assert!(found.date.is_some());
        assert!(updater.found.lock().unwrap().is_some());
    }

    #[test]
    fn an_older_release_or_no_content_should_find_nothing() {
        let older = PackagerUpdater::with_endpoint(serve(Some(manifest("0.0.1"))));
        assert_eq!(older.find().unwrap(), None);

        let nothing = PackagerUpdater::with_endpoint(serve(None));
        assert_eq!(nothing.find().unwrap(), None);
    }

    #[test]
    fn a_manifest_without_formats_should_be_refused_not_guessed() {
        let target = cargo_packager_updater::target().unwrap();
        let body = format!(
            r#"{{"version":"99.0.0","platforms":{{"{target}":{{"url":"https://example.invalid/a","signature":"c2ln"}}}}}}"#
        );

        assert!(
            PackagerUpdater::with_endpoint(serve(Some(body)))
                .find()
                .is_err()
        );
    }

    #[test]
    fn install_should_need_a_check_that_found_a_release() {
        let updater = PackagerUpdater::default();

        assert_eq!(
            updater.install(&mut |_, _| {}),
            Err("check for updates first".into())
        );
    }

    #[test]
    fn only_an_appimage_should_replace_itself_on_linux() {
        let appimage = OsString::from("/home/me/Xhape.AppImage");

        assert_eq!(PackagerUpdater::blocker(Some(&appimage)), None);
        assert_eq!(
            PackagerUpdater::blocker(None).is_some(),
            cfg!(target_os = "linux")
        );
    }

    #[test]
    fn the_key_and_endpoint_should_match_the_ones_the_tauri_app_reads() {
        ENDPOINT.parse::<Url>().expect("a valid endpoint");
        // The legacy config goes away at X1, and with it this comparison.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tauri.conf.json");
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let conf: serde_json::Value = serde_json::from_str(&text).unwrap();
        let updater = &conf["plugins"]["updater"];

        assert_eq!(updater["pubkey"], PUBKEY);
        assert_eq!(updater["endpoints"][0], ENDPOINT);
    }
}
