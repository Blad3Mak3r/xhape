//! The web remote: whether the server of [`xhape_web`] runs and where, and the devices it lets in.
//!
//! The choices and the devices belong to this computer, not to the project, so they live in `web.json` in the app data
//! folder. That file is the only place their names and addresses are kept: they are not logged, nor put in the
//! diagnostics. It is off until the user switches it on.

mod scene;

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use xhape_engine::network::{self, NetworkInterface};
use xhape_web::{Announced, Certificates, Devices, Kept, Server};

pub use xhape_web::{Access, Device, Kind, Mode, Role, System, qr};

use crate::control::LinkState;
use crate::{App, Event};

const FILE_NAME: &str = "web.json";
/// The certificates and their private keys, apart from the rest: nobody else may read them.
const KEYS_NAME: &str = "web-keys.json";

/// TCP port of the pages until the user picks another.
pub const DEFAULT_PORT: u16 = 8090;
/// Ports below this one belong to the system.
const FIRST_USER_PORT: u16 = 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebPrefs {
    pub enabled: bool,
    pub port: u16,
    /// The only interface it is reached by; absent for all of them.
    pub interface: Option<NetworkInterface>,
}

impl Default for WebPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            interface: None,
        }
    }
}

/// What `web.json` holds.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    prefs: WebPrefs,
    devices: Vec<Device>,
}

/// What the preferences page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct WebView {
    pub prefs: WebPrefs,
    pub state: LinkState,
    /// What to type in the browser of the other device, while the server listens.
    pub url: Option<String>,
    /// The same by the name of this computer, which stays when its address changes, while the network can know it.
    pub name_url: Option<String>,
    /// What can be chosen; none is all of them.
    pub interfaces: Vec<NetworkInterface>,
    /// Every device, those waiting first.
    pub devices: Vec<Device>,
}

/// How the web remote is doing, for the lamp of the status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WebSummary {
    pub on: bool,
    /// Devices that wait for an answer.
    pub waiting: usize,
    /// Devices that are in and have a page open.
    pub connected: usize,
}

#[derive(Default)]
struct Engine {
    prefs: WebPrefs,
    server: Option<Server>,
    /// Makes the name of this computer known on the network while the server listens.
    announced: Option<Announced>,
    state: LinkState,
    /// What the file holds, not to write the same again.
    saved: Option<Saved>,
}

#[derive(Default)]
pub struct Web {
    engine: Mutex<Engine>,
    devices: Mutex<Option<Arc<Devices>>>,
    /// Made or read the first time the server opens.
    certificates: Mutex<Option<Arc<Certificates>>>,
}

impl App {
    /// Reads the preferences and the devices, and starts the server if it was on. Called once the app is up.
    pub fn web_start(self: &Arc<Self>) {
        let saved = load(&self.web_file());
        *lock(&self.web.devices) = Some(Arc::new(Devices::new(saved.devices.clone())));
        {
            let mut engine = lock(&self.web.engine);
            engine.prefs = saved.prefs.clone();
            engine.saved = Some(saved);
        }
        self.web_open();
    }

    /// Stops the server; the clips that devices hold are let go.
    pub fn web_stop(&self) {
        let (server, announced) = {
            let mut engine = lock(&self.web.engine);
            (engine.server.take(), engine.announced.take())
        };
        drop((server, announced));
    }

    /// What the preferences page shows. A server that could not start is tried again.
    pub fn web_view(self: &Arc<Self>) -> WebView {
        if matches!(
            lock(&self.web.engine).state,
            LinkState::Missing | LinkState::Error(_)
        ) {
            self.web_open();
        }
        let engine = lock(&self.web.engine);
        let interfaces = network::interfaces().unwrap_or_default();
        WebView {
            url: engine.server.as_ref().and_then(|server| {
                let address = server.address();
                let ip = if address.ip().is_unspecified() {
                    own_address(&interfaces)?
                } else {
                    *address.ip()
                };
                Some(format!("http://{ip}:{}", address.port()))
            }),
            name_url: engine
                .announced
                .as_ref()
                .zip(engine.server.as_ref())
                .zip(lock(&self.web.certificates).as_ref())
                .map(|((_, server), certificates)| {
                    format!("http://{}:{}", certificates.host(), server.address().port())
                }),
            prefs: engine.prefs.clone(),
            state: engine.state.clone(),
            interfaces,
            devices: self.web_devices().list(),
        }
    }

    pub fn web_summary(&self) -> WebSummary {
        let on = lock(&self.web.engine).server.is_some();
        let list = self.web_devices().list();
        let count = |access, online: bool| {
            list.iter()
                .filter(|d| d.access == access && (!online || d.online > 0))
                .count()
        };
        WebSummary {
            on,
            waiting: if on { count(Access::Pending, false) } else { 0 },
            connected: count(Access::Approved, true),
        }
    }

    /// Keeps `prefs` and starts or stops the server as they say.
    pub fn web_set(self: &Arc<Self>, prefs: WebPrefs) -> Result<(), String> {
        if prefs.port < FIRST_USER_PORT {
            return Err("prefs.web.portInvalid".into());
        }
        lock(&self.web.engine).prefs = prefs;
        self.web_open();
        self.web_changed();
        Ok(())
    }

    /// Lets a device that waits in, with `role` in the mode of the project that is open.
    pub fn web_approve(&self, id: &str, role: Role) {
        self.web_devices().approve(id, self.web_mode(), role);
        self.web_changed();
    }

    /// Changes what a device may do in the mode of the project that is open.
    pub fn web_role(&self, id: &str, role: Role) {
        self.web_devices().set_role(id, self.web_mode(), role);
        self.web_changed();
    }

    /// Refuses a device that waits, puts one that is in out, or lifts a ban: it can ask again.
    pub fn web_forget(&self, id: &str) {
        self.web_devices().forget(id);
        self.web_changed();
    }

    /// Puts a device out and keeps it out.
    pub fn web_ban(&self, id: &str) {
        self.web_devices().ban(id);
        self.web_changed();
    }

    /// The mode whose roles are given now.
    pub fn web_mode(&self) -> Mode {
        let session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if session.is_vj() { Mode::Vj } else { Mode::Cue }
    }

    fn web_devices(&self) -> Arc<Devices> {
        let mut devices = lock(&self.web.devices);
        Arc::clone(devices.get_or_insert_with(|| Arc::new(Devices::new(Vec::new()))))
    }

    fn web_certificates(&self) -> Result<Arc<Certificates>, String> {
        let mut held = lock(&self.web.certificates);
        if let Some(certificates) = &*held {
            return Ok(Arc::clone(certificates));
        }
        let file = self.paths.data.join(KEYS_NAME);
        let kept = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let save = move |kept: &Kept| {
            if let Err(err) = save_keys(&file, kept) {
                log::warn!("the certificates of the web remote were not saved: {err}");
            }
        };
        let made = Certificates::new(kept, save).map_err(|err| err.to_string())?;
        Ok(Arc::clone(held.insert(Arc::new(made))))
    }

    /// Opens the server the preferences ask for, in the place of the one that ran.
    fn web_open(self: &Arc<Self>) {
        let devices = self.web_devices();
        let mut engine = lock(&self.web.engine);
        // Closed first, so that the same port can be bound again.
        engine.server = None;
        engine.announced = None;
        engine.state = LinkState::Off;
        if !engine.prefs.enabled {
            return;
        }
        let ip = match &engine.prefs.interface {
            None => Ipv4Addr::UNSPECIFIED,
            Some(chosen) => {
                let connected = network::interfaces().unwrap_or_default();
                let Some(at) = network::position(chosen, &connected) else {
                    engine.state = LinkState::Missing;
                    return;
                };
                connected[at].address
            }
        };
        let address = SocketAddrV4::new(ip, engine.prefs.port);
        let certificates = match self.web_certificates() {
            Ok(certificates) => certificates,
            Err(err) => {
                log::warn!("web remote: the certificates could not be made: {err}");
                engine.state = LinkState::Error(err);
                return;
            }
        };
        let host = certificates.host();
        let show = Arc::new(scene::AppShow::new(self));
        match Server::start(address, devices, certificates, show) {
            Ok(server) => {
                log::info!("web remote: listening on port {}", address.port());
                // The pages still open by address without it.
                engine.announced = Announced::new(&host, server.address())
                    .inspect_err(|err| log::warn!("web remote: no name on the network: {err}"))
                    .ok();
                engine.server = Some(server);
                engine.state = LinkState::Listening(address.port().to_string());
            }
            Err(err) => {
                log::warn!(
                    "web remote: port {} could not be opened: {err}",
                    address.port()
                );
                engine.state = LinkState::Error(err.to_string());
            }
        }
    }

    /// Something of the preferences or the devices changed: keeps it and tells the windows.
    fn web_changed(&self) {
        let devices = self.web_devices().saved();
        {
            let mut engine = lock(&self.web.engine);
            let saved = Saved {
                prefs: engine.prefs.clone(),
                devices,
            };
            if engine.saved.as_ref() != Some(&saved) {
                match crate::control::save_json(&self.web_file(), &saved) {
                    Ok(()) => engine.saved = Some(saved),
                    Err(err) => log::warn!("the web remote was not saved: {err}"),
                }
            }
        }
        self.events.emit(Event::WebChanged(self.web_summary()));
    }

    fn web_file(&self) -> PathBuf {
        self.paths.data.join(FILE_NAME)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes the private keys to a file that only the user reads. On Windows the folder already is only theirs.
fn save_keys(file: &Path, kept: &Kept) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = file.with_extension("json.tmp");
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    serde_json::to_writer(options.open(&new)?, kept)?;
    std::fs::rename(&new, file)
}

fn load(file: &Path) -> Saved {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Saved::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|err| {
        log::warn!("the web remote could not be read and starts afresh: {err}");
        Saved::default()
    })
}

/// The address other devices most likely reach this computer by: that of the way out to other networks, or else the
/// first there is. Connecting a UDP socket sends nothing; it only asks the system for the way.
fn own_address(interfaces: &[NetworkInterface]) -> Option<Ipv4Addr> {
    let way_out = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            socket.local_addr()
        })
        .ok()
        .and_then(|address| match address.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        });
    interfaces
        .iter()
        .map(|interface| interface.address)
        .find(|address| Some(*address) == way_out)
        .or_else(|| interfaces.first().map(|interface| interface.address))
}

#[cfg(test)]
mod tests;
