//! The web remote: a server on this computer that phones, tablets and other computers of the network open in a
//! browser, to follow the show or to help run it.
//!
//! It knows nothing of the application: [`Show`] says what to draw and takes what a device asks for, so the whole of it
//! is tested with a made-up show. What is here is who may do what ([`devices`]), the pages and the connections
//! ([`server`]). Nothing is logged or written to disk: the caller
//! keeps [`Devices::saved`] and the [`Certificates`].

pub mod certificates;
pub mod client;
pub mod devices;
pub mod name;
pub mod neighbours;
pub mod server;

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

pub use certificates::{Certificates, Kept};
pub use client::{Kind, System};
pub use devices::{Access, Device, Devices};
pub use name::Announced;
pub use neighbours::Mac;
pub use server::Server;

/// The two kinds of show, each with its own page and its own roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Cue,
    Vj,
}

/// What a device may do in one mode. Each allows what the ones before it do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    #[default]
    None,
    /// VJ only: sends its camera, and sees nothing of the show.
    Camera,
    /// Follows the show.
    Viewer,
    /// VJ only: launches clips and columns, stops layers and changes the deck.
    Launcher,
    /// Everything the page has.
    Operator,
}

impl Mode {
    /// The roles there are in this mode, in the order they are chosen from.
    pub fn roles(self) -> &'static [Role] {
        match self {
            Self::Cue => &[Role::None, Role::Viewer, Role::Operator],
            Self::Vj => &[
                Role::None,
                Role::Camera,
                Role::Viewer,
                Role::Launcher,
                Role::Operator,
            ],
        }
    }
}

/// A fader of a layer; a group has the master and the video only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fader {
    Master,
    Video,
    Audio,
    Transition,
}

/// A key of the tempo that acts once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TempoKey {
    /// One beat a minute more, or less.
    Plus,
    Minus,
    Double,
    Half,
    /// This moment is the first beat of a bar.
    Resync,
}

/// Whose dashboard a knob is on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Board {
    Composition,
    Layer(String),
    Clip(String),
}

/// The most taps the tempo is read from.
const MAX_TAPS: usize = 8;

/// What a device asks for.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Action {
    Go,
    Devamp,
    CancelDevamp,
    Play,
    Pause,
    Stop,
    /// Moves to a cue, by its number in the list, from 1.
    Cue {
        number: u32,
    },
    /// A finger on a clip, and off it: what a clip that plays while it is held needs.
    Press {
        clip: String,
    },
    Release {
        clip: String,
    },
    Column {
        column: String,
    },
    /// A column on the layers of one group only.
    GroupColumn {
        group: String,
        column: String,
    },
    StopLayer {
        layer: String,
    },
    StopGroup {
        group: String,
    },
    StopAll,
    Deck {
        deck: String,
    },
    /// The value goes from 0 to 1.
    Fader {
        layer: String,
        fader: Fader,
        value: f32,
    },
    GroupFader {
        group: String,
        fader: Fader,
        value: f32,
    },
    Master {
        value: f32,
    },
    Blackout {
        on: bool,
    },
    Tempo {
        key: TempoKey,
    },
    /// The tempo as it was typed.
    Bpm {
        text: String,
    },
    /// When each of the last taps was made, in milliseconds of the clock of the device: the network may delay them.
    Tap {
        taps: Vec<f64>,
    },
    /// Runs the beats faster (1) or slower (-1) while a finger is on the key, and at the tempo (0) when it goes up.
    Nudge {
        direction: i8,
    },
    HoldBeats {
        on: bool,
    },
    /// A knob of a dashboard, by its place from 0. The value goes from 0 to 1.
    Knob {
        board: Board,
        knob: usize,
        value: f32,
    },
}

impl Action {
    /// The mode it belongs to and the least role that may ask for it.
    pub fn needs(&self) -> (Mode, Role) {
        match self {
            Self::Go
            | Self::Devamp
            | Self::CancelDevamp
            | Self::Play
            | Self::Pause
            | Self::Stop
            | Self::Cue { .. } => (Mode::Cue, Role::Operator),
            Self::Press { .. }
            | Self::Release { .. }
            | Self::Column { .. }
            | Self::GroupColumn { .. }
            | Self::StopLayer { .. }
            | Self::StopGroup { .. }
            | Self::StopAll
            | Self::Deck { .. } => (Mode::Vj, Role::Launcher),
            Self::Fader { .. }
            | Self::GroupFader { .. }
            | Self::Master { .. }
            | Self::Blackout { .. }
            | Self::Tempo { .. }
            | Self::Bpm { .. }
            | Self::Tap { .. }
            | Self::Nudge { .. }
            | Self::HoldBeats { .. }
            | Self::Knob { .. } => (Mode::Vj, Role::Operator),
        }
    }

    /// Whether its value is one its control can have.
    fn is_valid(&self) -> bool {
        match self {
            Self::Fader { value, .. } | Self::Master { value } | Self::Knob { value, .. } => {
                (0.0..=1.0).contains(value)
            }
            Self::Tap { taps } => (2..=MAX_TAPS).contains(&taps.len()),
            Self::Nudge { direction } => (-1..=1).contains(direction),
            Self::GroupFader { fader, value, .. } => {
                matches!(fader, Fader::Master | Fader::Video) && (0.0..=1.0).contains(value)
            }
            _ => true,
        }
    }
}

/// What the pages draw now: named parts, each already JSON, so that only those that changed are sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// `None` while no project is open.
    pub mode: Option<Mode>,
    pub parts: Vec<(&'static str, String)>,
}

/// The camera a device offers to send.
pub struct CameraOffer {
    /// The id and the name of the device.
    pub device: String,
    pub name: String,
    /// The address of this computer the device reaches.
    pub local: Ipv4Addr,
    /// The session description (SDP) of its browser.
    pub offer: String,
    /// Whether the device still may. Asked while the camera sends, and dropped when it ends.
    pub may_go_on: Box<dyn FnMut() -> bool + Send>,
}

/// Why a camera is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CameraRefused {
    /// The device is not in, or its role does not send a camera.
    Access,
    /// No VJ project is open.
    Show,
    /// There are too many cameras.
    Full,
    /// The browser and Xhape did not understand each other.
    Failed,
}

/// The application behind the server.
pub trait Show: Send + Sync + 'static {
    /// The version of the application, for the devices that are in.
    fn version(&self) -> &'static str;

    /// What there is to draw. Asked ten times a second while a device is connected, on a thread that may block.
    fn scene(&self) -> Scene;

    /// The still picture of a clip as a JPEG, if it has one. Called on a thread that may block, a few at a time.
    fn picture(&self, clip: &str) -> Option<Vec<u8>>;

    /// Does what a device that may do it asked for. It must not block.
    fn act(&self, action: Action);

    /// Takes the camera of a device that may send it, answering the session description for its browser. Called on a
    /// thread that may block.
    fn camera(&self, camera: CameraOffer) -> Result<String, CameraRefused>;

    /// A device asked to come in, arrived, left or is another one now. Called on a thread that may block.
    fn devices_changed(&self);
}

/// The QR code of `text`: how many squares a side has, and whether each is dark, by rows. It has the most correction
/// there is, so that it is still read with a symbol over its centre,
/// and the same size for every address of a network.
pub fn qr(text: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::with_version(text, qrcode::Version::Normal(4), qrcode::EcLevel::H)
        .or_else(|_| qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::H))
        .ok()?;
    let dark = code
        .to_colors()
        .into_iter()
        .map(|color| color == qrcode::Color::Dark)
        .collect();
    Some((code.width(), dark))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_address_should_have_a_code_of_the_same_size() {
        for url in ["http://10.0.0.2:8090", "http://255.255.255.255:65535"] {
            assert_eq!(super::qr(url).unwrap().0, 33);
        }
    }
}
