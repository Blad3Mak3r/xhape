//! The devices that asked to come in, what each may do and which are banned.
//!
//! A device types a name and waits; the operator sees it in Xhape with a code both show, and lets it in with a role. It
//! is known afterwards by a random token in a cookie, of which only the hash is kept, so the file of devices lets nobody
//! in. A token that comes from another hardware address was copied, or the device changed network card: it waits again.

use std::net::Ipv4Addr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::{Kind, Mac, Mode, Role, System};

/// The longest name a device can give itself, in characters.
pub const MAX_NAME: usize = 40;
/// Devices that can be waiting at once, in all and from one address.
const MAX_WAITING: usize = 16;
const MAX_WAITING_PER_ADDRESS: usize = 4;
/// How long a device that left before it was let in is still listed.
const KEEP_WAITING: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// Waiting for the operator.
    Pending,
    Approved,
    Banned,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    /// What the device called itself: text a stranger wrote.
    pub name: String,
    #[serde(default)]
    pub system: System,
    #[serde(default)]
    pub kind: Kind,
    pub ip: Ipv4Addr,
    #[serde(default)]
    pub mac: Option<Mac>,
    #[serde(default)]
    pub cue: Role,
    #[serde(default)]
    pub vj: Role,
    pub access: Access,
    /// When it was last here, in seconds since 1970.
    #[serde(default)]
    pub seen: u64,
    /// The SHA-256 of its token, in hexadecimal.
    token: String,
    /// Four digits that both screens show while it waits.
    #[serde(skip)]
    pub code: String,
    /// How many pages it has open now.
    #[serde(skip)]
    pub online: usize,
}

impl Device {
    pub fn role(&self, mode: Mode) -> Role {
        match mode {
            Mode::Cue => self.cue,
            Mode::Vj => self.vj,
        }
    }

    fn set_role(&mut self, mode: Mode, role: Role) {
        match mode {
            Mode::Cue => self.cue = role,
            Mode::Vj => self.vj = role,
        }
    }
}

/// Why a device cannot ask to come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refused {
    /// The name is empty.
    Name,
    Banned,
    /// Too many are waiting.
    Full,
}

/// Who is asking, as the server sees it.
#[derive(Debug, Clone, Copy)]
pub struct Peer {
    pub ip: Ipv4Addr,
    pub mac: Option<Mac>,
}

pub struct Devices {
    list: Mutex<Vec<Device>>,
    changes: watch::Sender<u64>,
}

impl Devices {
    /// With the devices of [`Self::saved`]. One that was waiting asks again.
    pub fn new(mut saved: Vec<Device>) -> Self {
        saved.retain(|device| device.access != Access::Pending);
        Self {
            list: Mutex::new(saved),
            changes: watch::Sender::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Device>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes `change` to the list and tells the connections when it says that it did something.
    fn change(&self, change: impl FnOnce(&mut Vec<Device>) -> bool) -> bool {
        let changed = change(&mut self.lock());
        if changed {
            self.changes.send_modify(|version| *version += 1);
        }
        changed
    }

    /// Makes `change` to the device `id`; false when there is none.
    fn with(&self, id: &str, change: impl FnOnce(&mut Device)) -> bool {
        self.change(|list| {
            let found = list.iter_mut().find(|device| device.id == id);
            found.map(change).is_some()
        })
    }

    /// Hears of every change of the list.
    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Every device, those waiting first.
    pub fn list(&self) -> Vec<Device> {
        let mut list = self.lock().clone();
        list.sort_by_key(|device| match device.access {
            Access::Pending => 0,
            Access::Approved => 1,
            Access::Banned => 2,
        });
        list
    }

    /// The devices to keep between runs.
    pub fn saved(&self) -> Vec<Device> {
        let mut list = self.lock().clone();
        list.retain(|device| device.access != Access::Pending);
        list
    }

    pub(crate) fn get(&self, id: &str) -> Option<Device> {
        self.lock().iter().find(|device| device.id == id).cloned()
    }

    /// A device asks to come in under `name`. Answers its token, which is never seen again.
    pub(crate) fn sign_in(
        &self,
        name: &str,
        (system, kind): (System, Kind),
        peer: Peer,
    ) -> Result<String, Refused> {
        let name = clean(name).ok_or(Refused::Name)?;
        let token = random_hex::<32>();
        let mut answer = Ok(());
        self.change(|list| {
            forget_the_gone(list);
            let waiting = |device: &&Device| device.access == Access::Pending;
            if is_banned(list, peer.mac) {
                answer = Err(Refused::Banned);
            } else if list.iter().filter(waiting).count() >= MAX_WAITING
                || list
                    .iter()
                    .filter(waiting)
                    .filter(|device| device.ip == peer.ip)
                    .count()
                    >= MAX_WAITING_PER_ADDRESS
            {
                answer = Err(Refused::Full);
            } else {
                list.push(Device {
                    id: random_hex::<8>(),
                    name,
                    system,
                    kind,
                    ip: peer.ip,
                    mac: peer.mac,
                    cue: Role::None,
                    vj: Role::None,
                    access: Access::Pending,
                    seen: now(),
                    token: hash(&token),
                    code: code(),
                    online: 0,
                });
            }
            answer.is_ok()
        });
        answer.map(|()| token)
    }

    /// The device of `token` opens a page. Every arrival is answered by [`Self::leave`] with the id it gives.
    pub(crate) fn arrive(&self, token: &str, peer: Peer) -> Option<String> {
        let token = hash(token);
        let mut found = None;
        self.change(|list| {
            forget_the_gone(list);
            let banned = is_banned(list, peer.mac);
            let Some(device) = list.iter_mut().find(|device| device.token == token) else {
                return false;
            };
            let moved = matches!((device.mac, peer.mac), (Some(old), Some(new)) if old != new);
            if banned {
                device.access = Access::Banned;
            } else if moved && device.access == Access::Approved {
                device.access = Access::Pending;
                device.code = code();
            }
            // A ban is of the address it was given for.
            if device.access != Access::Banned || device.mac.is_none() {
                device.mac = peer.mac.or(device.mac);
            }
            device.ip = peer.ip;
            device.seen = now();
            device.online += 1;
            found = Some(device.id.clone());
            true
        });
        found
    }

    /// The device of `token`, if it is in and has a page open: it was looked at when it arrived.
    pub(crate) fn approved(&self, token: &str) -> Option<Device> {
        let token = hash(token);
        self.lock()
            .iter()
            .find(|device| device.token == token)
            .filter(|device| device.access == Access::Approved && device.online > 0)
            .cloned()
    }

    pub(crate) fn leave(&self, id: &str) {
        self.with(id, |device| {
            device.online = device.online.saturating_sub(1);
            device.seen = now();
        });
    }

    /// Lets a device that waits in, with `role` in `mode`.
    pub fn approve(&self, id: &str, mode: Mode, role: Role) -> bool {
        self.with(id, |device| {
            if device.access == Access::Pending {
                device.access = Access::Approved;
                device.set_role(mode, role);
            }
        })
    }

    pub fn set_role(&self, id: &str, mode: Mode, role: Role) -> bool {
        self.with(id, |device| device.set_role(mode, role))
    }

    /// Forgets a device: one that waits is refused, one that is in is out, and one that was banned can ask again.
    pub fn forget(&self, id: &str) -> bool {
        self.change(|list| {
            let before = list.len();
            list.retain(|device| device.id != id);
            list.len() != before
        })
    }

    /// Puts a device out and keeps it out: by its token, and by its hardware address when that is known.
    pub fn ban(&self, id: &str) -> bool {
        self.with(id, |device| device.access = Access::Banned)
    }
}

fn is_banned(list: &[Device], mac: Option<Mac>) -> bool {
    mac.is_some()
        && list
            .iter()
            .any(|device| device.access == Access::Banned && device.mac == mac)
}

/// Drops the devices that left without waiting for an answer.
fn forget_the_gone(list: &mut Vec<Device>) {
    let gone = now().saturating_sub(KEEP_WAITING.as_secs());
    list.retain(|d| d.access != Access::Pending || d.online > 0 || d.seen >= gone);
}

/// A name as it can be listed: one line of at most [`MAX_NAME`] characters. `None` when nothing is left.
fn clean(name: &str) -> Option<String> {
    let line: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(MAX_NAME)
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// The marks that hide or turn round the text beside them, with which a name could pass for another.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // Without random numbers a token could be guessed: better no web remote at all.
    getrandom::fill(&mut bytes).expect("the system has no random numbers");
    bytes
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn random_hex<const N: usize>() -> String {
    hex(&random::<N>())
}

fn code() -> String {
    format!("{:04}", u32::from_le_bytes(random()) % 10_000)
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: (System, Kind) = (System::Ios, Kind::Phone);

    fn peer(last: u8) -> Peer {
        Peer {
            ip: Ipv4Addr::new(192, 168, 1, last),
            mac: Some(Mac([0xa4, 0, 0, 0, 0, last])),
        }
    }

    /// A device that was let in as an operator, with its token and id.
    fn approved(devices: &Devices, last: u8) -> (String, String) {
        let token = devices.sign_in("Phone", PHONE, peer(last)).unwrap();
        let id = devices.arrive(&token, peer(last)).unwrap();
        devices.approve(&id, Mode::Cue, Role::Operator);
        (token, id)
    }

    #[test]
    fn a_new_device_should_wait_with_no_role() {
        let devices = Devices::new(Vec::new());
        devices.sign_in("  Ana's\nphone ", PHONE, peer(2)).unwrap();
        let device = &devices.list()[0];
        assert_eq!(device.name, "Ana's phone");
        assert_eq!(device.access, Access::Pending);
        assert_eq!((device.cue, device.vj), (Role::None, Role::None));
        assert_eq!(device.code.len(), 4);
        assert!(devices.saved().is_empty());
    }

    #[test]
    fn a_name_should_be_one_visible_line() {
        assert_eq!(clean(" \u{202E}\u{0007} "), None);
        assert_eq!(clean(&"x".repeat(100)).unwrap().len(), MAX_NAME);
    }

    #[test]
    fn an_approved_device_should_come_back_after_a_restart() {
        let devices = Devices::new(Vec::new());
        let (token, id) = approved(&devices, 2);
        let text = serde_json::to_string(&devices.saved()).unwrap();
        assert!(!text.contains(&token), "only the hash is kept");
        let again = Devices::new(serde_json::from_str(&text).unwrap());
        assert_eq!(again.arrive(&token, peer(2)), Some(id.clone()));
        assert_eq!(again.get(&id).unwrap().role(Mode::Cue), Role::Operator);
        assert_eq!(again.arrive("guess", peer(2)), None);
    }

    #[test]
    fn a_token_from_another_card_should_wait_again() {
        let devices = Devices::new(Vec::new());
        let (token, id) = approved(&devices, 2);
        devices.arrive(&token, peer(3));
        assert_eq!(devices.get(&id).unwrap().access, Access::Pending);
    }

    #[test]
    fn a_banned_card_should_not_ask_again_until_it_is_forgiven() {
        let devices = Devices::new(Vec::new());
        let (token, id) = approved(&devices, 2);
        devices.ban(&id);
        assert_eq!(
            devices.sign_in("Other", PHONE, peer(2)),
            Err(Refused::Banned)
        );
        devices.arrive(&token, peer(3));
        assert_eq!(devices.get(&id).unwrap().access, Access::Banned);
        assert_eq!(
            devices.sign_in("Other", PHONE, peer(2)),
            Err(Refused::Banned),
            "the ban stays on the card it was given for"
        );
        devices.forget(&id);
        assert!(devices.sign_in("Other", PHONE, peer(2)).is_ok());
    }

    #[test]
    fn the_devices_that_wait_should_be_few() {
        let devices = Devices::new(Vec::new());
        for _ in 0..MAX_WAITING_PER_ADDRESS {
            devices.sign_in("Phone", PHONE, peer(1)).unwrap();
        }
        assert_eq!(devices.sign_in("P", PHONE, peer(1)), Err(Refused::Full));
        for last in 2..=(MAX_WAITING - MAX_WAITING_PER_ADDRESS) as u8 + 1 {
            devices.sign_in("Phone", PHONE, peer(last)).unwrap();
        }
        assert_eq!(devices.sign_in("P", PHONE, peer(99)), Err(Refused::Full));
    }
}
