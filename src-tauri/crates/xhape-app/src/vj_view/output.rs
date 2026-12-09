//! The Output menu and the recording rows of the Composition menu on the VJ screen (plan item V6a): which of them are
//! ticked or off for what the output and the recorder report, which display each full screen row covers, and the words
//! of the files they write. The backend does the work (`App::video_output_*`, `vj_record_*`); the screen forwards the
//! intent and draws these rows.

use crate::video::OutputState;

/// What a preset of the video output is saved as.
pub const PRESET_EXTENSION: &str = "xhapeoutput";

/// The keys of the shortcuts that put the output full screen on display 1 to 9, in order.
pub const FULLSCREEN_ACTIONS: [&str; 9] = [
    "fullscreen1",
    "fullscreen2",
    "fullscreen3",
    "fullscreen4",
    "fullscreen5",
    "fullscreen6",
    "fullscreen7",
    "fullscreen8",
    "fullscreen9",
];

/// What the row that starts or stops a recording is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    Start,
    Stop,
    /// This FFmpeg cannot write HAP, which recordings use.
    NoHap,
}

/// What the menus read of the output and of the recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Menu {
    /// Every screen is black.
    pub disabled: bool,
    /// Every screen shows the test card.
    pub test_card: bool,
    /// How many displays there are.
    pub displays: u32,
    /// The display (from 1) the main screen covers; none while it is a window.
    pub fullscreen: Option<u32>,
    pub recording: bool,
    /// Whether FFmpeg writes HAP, once known.
    pub hap: Option<bool>,
}

impl Default for Menu {
    fn default() -> Self {
        Self::of(
            &OutputState {
                disabled: false,
                test_card: false,
                displays: 1,
                fullscreen: None,
            },
            false,
            None,
        )
    }
}

impl Menu {
    pub fn of(output: &OutputState, recording: bool, hap: Option<bool>) -> Self {
        Self {
            disabled: output.disabled,
            test_card: output.test_card,
            displays: output.displays,
            fullscreen: output.fullscreen,
            recording,
            hap,
        }
    }

    /// The row of the recording: it stops one that runs, and is off where HAP cannot be written.
    pub fn record(&self) -> Record {
        if self.recording {
            Record::Stop
        } else if self.hap == Some(false) {
            Record::NoHap
        } else {
            Record::Start
        }
    }

    /// The displays the Full screen rows list, from 1: at least one, whatever the system says.
    pub fn display_rows(&self) -> impl Iterator<Item = u32> {
        1..=self.displays.max(1)
    }

    /// Whether the output is a window.
    pub fn windowed(&self) -> bool {
        self.fullscreen.is_none()
    }
}

/// The keymap action of the shortcut for display `n` (from 1), when there is one.
pub fn fullscreen_action(n: u32) -> Option<&'static str> {
    FULLSCREEN_ACTIONS
        .get(usize::try_from(n.checked_sub(1)?).ok()?)
        .copied()
}

/// The display a shortcut action puts the output on.
pub fn display_of_action(action: &str) -> Option<u32> {
    FULLSCREEN_ACTIONS
        .iter()
        .position(|id| *id == action)
        .map(|at| at as u32 + 1)
}

/// The name a preset of the output is offered for saving as.
pub fn preset_file_name(show: &str) -> String {
    format!("{show}.{PRESET_EXTENSION}")
}

/// The last part of a path, for the messages.
pub fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(recording: bool, hap: Option<bool>) -> Menu {
        Menu {
            recording,
            hap,
            ..Menu::default()
        }
    }

    #[test]
    fn the_record_row_should_stop_a_recording_and_be_off_without_hap() {
        assert_eq!(menu(false, None).record(), Record::Start);
        assert_eq!(menu(false, Some(true)).record(), Record::Start);
        assert_eq!(menu(false, Some(false)).record(), Record::NoHap);
        assert_eq!(menu(true, Some(false)).record(), Record::Stop);
    }

    #[test]
    fn the_display_rows_should_list_at_least_one() {
        let rows = |displays| {
            Menu {
                displays,
                ..Menu::default()
            }
            .display_rows()
            .collect::<Vec<_>>()
        };
        assert_eq!(rows(0), [1]);
        assert_eq!(rows(3), [1, 2, 3]);
    }

    #[test]
    fn the_menu_should_follow_what_the_output_reports() {
        let output = OutputState {
            disabled: true,
            test_card: true,
            displays: 2,
            fullscreen: Some(2),
        };
        let menu = Menu::of(&output, true, Some(true));
        assert!(menu.disabled && menu.test_card && menu.recording);
        assert!(!menu.windowed());
        assert_eq!(menu.fullscreen, Some(2));
        assert!(Menu::default().windowed());
    }

    #[test]
    fn a_display_should_have_a_shortcut_up_to_nine() {
        assert_eq!(fullscreen_action(1), Some("fullscreen1"));
        assert_eq!(fullscreen_action(9), Some("fullscreen9"));
        assert_eq!(fullscreen_action(10), None);
        assert_eq!(fullscreen_action(0), None);
        assert_eq!(display_of_action("fullscreen3"), Some(3));
        assert_eq!(display_of_action("testCard"), None);
    }

    #[test]
    fn the_files_should_be_named_for_the_messages() {
        assert_eq!(preset_file_name("Club night"), "Club night.xhapeoutput");
        assert_eq!(file_name("/a/b/rec.mov"), "rec.mov");
        assert_eq!(file_name("C:\\a\\rec.mov"), "rec.mov");
        assert_eq!(file_name("rec.mov"), "rec.mov");
    }
}
