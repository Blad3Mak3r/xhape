//! Per-installation routing and language. Nothing here belongs to an undo history.
use crate::App;
use xhape_project::{
    AudioOutput, LtcOutput, MetronomeOutput, MidiClockOutput, MtcOutput, OutputConfig, ShowOutputs,
};

use xhape_engine::network::NetworkInterface;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Mutex, PoisonError},
};

mod change;
mod methods;
mod store;

pub use self::change::Change;
pub use self::methods::ResolvedOutputs;
use self::store::*;
pub use xhape_project::UNASSIGNED_DEVICE as UNASSIGNED;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub audio_routes: BTreeMap<String, AudioOutput>,
    pub locale: Option<Locale>,
    pub driver: Option<String>,
    pub audio: Option<AudioOutput>,
    pub preview: Option<AudioOutput>,
    pub operator: Option<AudioOutput>,
    pub voice: Option<String>,
    pub microphone: Option<Microphone>,
    /// The audio input and channel external LTC comes in on, for the VJ clock.
    pub ltc_in: Option<Microphone>,
    /// The MIDI input external MTC comes in on, for the VJ clock.
    pub mtc_in: Option<String>,
    /// What the VJ grid's audio modulation listens to; absent is the grid's own sound.
    pub analysis: Option<AnalysisSource>,
    pub metronome: Option<AudioOutput>,
    pub ltc: BTreeMap<u32, LtcOutput>,
    pub mtc: BTreeMap<u32, MtcOutput>,
    /// The MIDI port MIDI clock goes to, for a cue show and a VJ show alike; the show decides
    /// whether it is sent.
    pub midi_clock: Option<MtcOutput>,
    /// The network interface Art-Net and sACN leave by; absent leaves it to the system.
    pub lighting_network: Option<NetworkInterface>,
    /// The computers asked for NDI sources besides those of the local network, which announce
    /// themselves: addresses separated by commas.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ndi_addresses: String,
    /// Open the last project again when Xhape starts; absent is on.
    pub reopen_last: Option<bool>,
    /// The groups folded in the page list of Preferences.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folded_groups: Vec<String>,
    /// Look for a newer release in the launcher, before a show opens.
    pub check_updates: bool,
    /// The folder Output > Snapshot saves into; absent is `Pictures/Xhape Snapshots`.
    pub snapshot_dir: Option<String>,
    /// A snapshot is also added to the project's media as an image clip.
    pub snapshot_media: bool,
    /// The folder the VJ recording saves into; absent is `Videos/Xhape`.
    pub recordings_dir: Option<String>,
    /// The keys the user changed in a cue show; see `xhape_project::keymap`.
    pub shortcuts: xhape_project::keymap::Overrides,
    /// The keys every action has now: what the window looks key presses up in. Worked out when sent.
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pub keymap: Vec<xhape_project::keymap::ActionView>,
    #[serde(skip_deserializing)]
    pub revision: u64,
    #[serde(skip_deserializing)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Microphone {
    pub driver: Option<String>,
    pub device: String,
    pub channel: u16,
}

/// What the audio analysis of the VJ grid listens to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AnalysisSource {
    /// Nothing: audio modulation stays still.
    Off,
    /// The sound of the grid's own clips.
    #[default]
    Grid,
    /// One channel of an audio input.
    Input {
        driver: Option<String>,
        device: String,
        channel: u16,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    En,
    Es,
}

/// The preferences once loaded, kept by the `App`.
#[derive(Default)]
pub struct Store(pub Mutex<Option<Preferences>>);

#[cfg(test)]
mod tests;
