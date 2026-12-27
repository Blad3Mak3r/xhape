//! Listing and looking up devices; the work is in [`xhape_engine::devices`]. Enumeration can probe
//! hardware and block, so the caller runs these off its main thread.

use xhape_engine::devices::{
    AudioDevice, AudioHost, DeviceError, MidiPort, find_by_name, list_audio, list_hosts, list_midi,
};

use crate::App;

impl App {
    pub fn devices_list_hosts(&self) -> Vec<AudioHost> {
        list_hosts()
    }

    /// The output devices of the audio driver `driver` names; `None` is the system's default driver.
    pub fn devices_list_audio(&self, driver: Option<&str>) -> Vec<AudioDevice> {
        list_audio(driver)
    }

    pub fn devices_list_midi(&self) -> Result<Vec<MidiPort>, DeviceError> {
        list_midi()
    }

    /// Whether Xhape's own MIDI port comes from the preview of Windows MIDI Services it ships.
    pub fn devices_midi_preview(&self) -> bool {
        xhape_engine::virtual_port::uses_preview()
    }

    /// The audio device a project's name hint refers to on `driver`, or `None` when it is not
    /// connected.
    pub fn devices_find_audio(&self, name: &str, driver: Option<&str>) -> Option<AudioDevice> {
        find_by_name(name, &list_audio(driver), 0, |d| &d.name).cloned()
    }

    /// The MIDI port a project's name hint refers to, or `None` when it is not connected. A system
    /// without MIDI support has no ports, so that also resolves to `None` instead of an error.
    pub fn devices_find_midi(&self, name: &str, index: usize) -> Option<MidiPort> {
        let ports = list_midi().unwrap_or_default();
        find_by_name(name, &ports, index, |p| &p.name).cloned()
    }
}
