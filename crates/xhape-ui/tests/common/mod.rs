//! What the screenshot tests share: the faceplate fed the way the app feeds it.

use slint::{ComponentHandle, Model as _};
use xhape_engine::transport::TransportState;
use xhape_project::{OutputConfig, Project};
use xhape_ui::editor::{self, LampInput, Presences, Readout};
use xhape_ui::{EditorWindow, Words};

/// The readout and the lamps of `window` as `CueEditor` sets them on open: the transport stopped at the start of
/// the active timeline and an output that is not set up. Panics when the readout or the lamps stay empty.
pub fn feed_faceplate(window: &EditorWindow, project: &Project, active: &str) {
    let timeline = project
        .timelines
        .iter()
        .find(|t| t.id == active)
        .unwrap_or(&project.timelines[0]);
    let words = window.global::<Words>();
    let say = |key: &str| words.invoke_label(key.into()).to_string();
    let say1 = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    editor::set_faceplate(
        window,
        &Readout {
            frame: timeline.timecode.start,
            start: timeline.timecode.start,
            rate: timeline.timecode.frame_rate,
            mode: TransportState::Stopped,
        },
        &LampInput {
            output: &OutputConfig::default(),
            presence: Presences::default(),
            info: None,
            position: None,
        },
        &say,
        &say1,
    );
    assert_eq!(window.get_glyphs().row_count(), 11, "the readout is fed");
    assert_eq!(window.get_lamps().row_count(), 3, "the lamps are fed");
}
