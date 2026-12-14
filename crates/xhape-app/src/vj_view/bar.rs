//! The composition bar: the tempo (typed, nudged, tapped), the beat lamp, the launch quantization, Link and the
//! timecode clock with its source.

use std::time::Instant;

use xhape_core::{FrameRate, Timecode};
use xhape_project::vj::{ClockSource, Vj, VjOp};

use crate::analysis::Levels;
use crate::timecode_in::{InputState, InputStatus};
use crate::vj::GridState;

/// Beats in a bar, which the lamp counts.
const BAR: i64 = 4;
/// The taps the backend reads the tempo from: the last ones are enough.
pub const TAPS: usize = 8;

/// The tempo as the field prints it: two decimals.
pub fn bpm_text(bpm: f64) -> String {
    format!("{bpm:.2}")
}

/// The number a typed tempo means, a comma standing for the point; `None` for an empty or unreadable one.
pub fn parse_bpm(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    text.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

/// The edit a typed tempo comes to.
pub fn commit_bpm(text: &str) -> Option<VjOp> {
    parse_bpm(text).map(|bpm| VjOp::SetBpm { bpm })
}

/// Which beat of its bar of four a count of beats is on, from 0.
pub fn beat_in_bar(beats: f64) -> u8 {
    let whole = beats.floor();
    if !whole.is_finite() {
        return 0;
    }
    (whole as i64).rem_euclid(BAR) as u8
}

/// The taps of the Tap key: the moments of the last ones, from which the backend reads the tempo.
#[derive(Debug, Default)]
pub struct Taps {
    at: Vec<Instant>,
}

impl Taps {
    /// Notes a tap at `now`; the edit it asks for once there are two.
    pub fn tap(&mut self, now: Instant) -> Option<VjOp> {
        self.at.push(now);
        if self.at.len() > TAPS {
            self.at.remove(0);
        }
        if self.at.len() < 2 {
            return None;
        }
        let first = self.at[0];
        let taps = self
            .at
            .iter()
            .map(|at| at.duration_since(first).as_secs_f64() * 1000.0)
            .collect();
        Some(VjOp::TapBpm { taps })
    }
}

/// How the launches are held to the clock: now, on the beat, or on a bar (`bars` of them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantize {
    Off,
    Beat,
    Bars(u16),
}

impl Quantize {
    /// From the interval of the grid, in beats.
    pub fn of(beats: u16) -> Self {
        match beats {
            0 => Self::Off,
            1 => Self::Beat,
            n => Self::Bars((n / 4).max(1)),
        }
    }

    /// The position in the list Immediate, Beat, Bars.
    pub fn index(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::Beat => 1,
            Self::Bars(_) => 2,
        }
    }

    /// The interval a pick of the list means (Bars starts at one bar).
    pub fn from_index(index: i32) -> u16 {
        match index {
            1 => 1,
            2 => 4,
            _ => 0,
        }
    }

    /// The interval a number of bars is, in beats.
    pub fn bars_to_beats(bars: u16) -> u16 {
        bars.clamp(1, 64) * 4
    }
}

/// The key of the words of a clock source (`vj.clock.short.<key>` and `vj.clock.<key>`).
pub fn source_key(source: ClockSource) -> &'static str {
    match source {
        ClockSource::Internal => "internal",
        ClockSource::Ltc => "ltc",
        ClockSource::Mtc => "mtc",
    }
}

/// The position of a source in the segments Internal, LTC, MTC.
pub fn source_index(source: ClockSource) -> i32 {
    match source {
        ClockSource::Internal => 0,
        ClockSource::Ltc => 1,
        ClockSource::Mtc => 2,
    }
}

pub fn source_at(index: i32) -> Option<ClockSource> {
    match index {
        0 => Some(ClockSource::Internal),
        1 => Some(ClockSource::Ltc),
        2 => Some(ClockSource::Mtc),
        _ => None,
    }
}

/// How the incoming timecode is doing, in one word for the lamp and its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Unset,
    Missing,
    Error,
    Waiting,
    Stopped,
    Running,
}

impl Signal {
    pub fn of(status: Option<&InputStatus>) -> Self {
        let Some(status) = status else {
            return Self::Waiting;
        };
        match status.state {
            InputState::Unset => Self::Unset,
            InputState::Missing => Self::Missing,
            InputState::Error => Self::Error,
            InputState::Listening => match &status.reading {
                None => Self::Waiting,
                Some(reading) if reading.running => Self::Running,
                Some(_) => Self::Stopped,
            },
        }
    }

    /// The key of its words (`vj.clock.signal.<key>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Unset => "unset",
            Self::Missing => "missing",
            Self::Error => "error",
            Self::Waiting => "waiting",
            Self::Stopped => "stopped",
            Self::Running => "running",
        }
    }

    /// The lamp of the key that opens the input setting: on while it runs, a fault when it is not there.
    pub fn lamp(self) -> Lamp {
        match self {
            Self::Running => Lamp::On,
            Self::Missing | Self::Error => Lamp::Fault,
            _ => Lamp::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lamp {
    Off,
    On,
    Fault,
}

/// What the clock shows: the timecode and the frame rate it is at.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub text: String,
    pub rate: FrameRate,
}

/// The face of the clock: on the internal one the transport's frame at the show's rate, from LTC or MTC what comes
/// in (dashes until something has).
pub fn face(
    source: ClockSource,
    frame: u64,
    rate: FrameRate,
    incoming: Option<&InputStatus>,
) -> Face {
    let show = |frame, rate: FrameRate| Face {
        text: Timecode::from_frames(frame, rate).display(rate),
        rate,
    };
    if source == ClockSource::Internal {
        return show(frame, rate);
    }
    match incoming.and_then(|status| status.reading) {
        Some(reading) => show(reading.frame, reading.rate),
        None => Face {
            text: "--:--:--:--".into(),
            rate,
        },
    }
}

/// The bands of the analysis meter, as heights from 0 to 1, in the order low, mid, high, level.
pub fn meter(levels: Option<&Levels>) -> [f32; 4] {
    levels.map_or([0.0; 4], |l| {
        [l.low, l.mid, l.high, l.level].map(|v| v.clamp(0.0, 1.0))
    })
}

/// What the bar shows of the show and of what the grid plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub bpm: String,
    /// The beat in its bar, from 0, and whether the beats are held.
    pub beat: u8,
    pub held: bool,
    pub quantize: Quantize,
    pub link: bool,
    pub link_peers: u64,
    pub source: ClockSource,
    pub composition_effects: usize,
    pub composition_bypass: bool,
}

pub fn bar(vj: &Vj, bpm: f64, play: &GridState) -> Bar {
    Bar {
        bpm: bpm_text(bpm),
        beat: beat_in_bar(play.beats),
        held: play.beats_paused,
        quantize: Quantize::of(play.quantum),
        link: vj.link,
        link_peers: play.link_peers.unwrap_or(0),
        source: vj.clock,
        composition_effects: vj.composition_effects.len(),
        composition_bypass: vj.composition_bypass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parse_bpm_should_take_a_comma_and_refuse_nonsense() {
        assert_eq!(parse_bpm(" 128,5 "), Some(128.5));
        assert_eq!(parse_bpm("120"), Some(120.0));
        assert_eq!(parse_bpm(""), None);
        assert_eq!(parse_bpm("fast"), None);
        assert_eq!(parse_bpm("inf"), None);
    }

    #[test]
    fn bpm_text_should_print_two_decimals() {
        assert_eq!(bpm_text(120.0), "120.00");
        assert_eq!(bpm_text(99.456), "99.46");
    }

    #[test]
    fn beat_in_bar_should_count_from_zero_and_wrap() {
        assert_eq!(beat_in_bar(0.9), 0);
        assert_eq!(beat_in_bar(3.2), 3);
        assert_eq!(beat_in_bar(4.0), 0);
        assert_eq!(beat_in_bar(-0.5), 3);
    }

    #[test]
    fn taps_should_ask_for_the_tempo_from_the_second_tap_and_keep_the_last_eight() {
        let mut taps = Taps::default();
        let begin = Instant::now();
        assert!(taps.tap(begin).is_none());
        let Some(VjOp::TapBpm { taps: moments }) = taps.tap(begin + Duration::from_millis(500))
        else {
            panic!("the second tap asks for a tempo");
        };
        assert_eq!(moments, vec![0.0, 500.0]);
        for n in 2..12 {
            taps.tap(begin + Duration::from_millis(500 * n));
        }
        assert_eq!(taps.at.len(), TAPS);
    }

    #[test]
    fn quantize_should_map_beats_to_the_list_and_back() {
        assert_eq!(Quantize::of(0), Quantize::Off);
        assert_eq!(Quantize::of(1), Quantize::Beat);
        assert_eq!(Quantize::of(8), Quantize::Bars(2));
        assert_eq!(Quantize::of(8).index(), 2);
        assert_eq!(Quantize::from_index(2), 4);
        assert_eq!(Quantize::bars_to_beats(100), 256);
    }

    #[test]
    fn face_should_show_the_transport_or_what_comes_in() {
        use xhape_engine::chase::Reading;
        let rate = FrameRate::Fps25;
        assert_eq!(
            face(ClockSource::Internal, 25 * 3600, rate, None).text,
            "01:00:00:00"
        );
        assert_eq!(face(ClockSource::Ltc, 5, rate, None).text, "--:--:--:--");
        let status = InputStatus {
            state: InputState::Listening,
            reading: Some(Reading {
                frame: 30 * 60,
                rate: FrameRate::Fps30,
                running: true,
            }),
        };
        let seen = face(ClockSource::Mtc, 0, rate, Some(&status));
        assert_eq!(
            (seen.text.as_str(), seen.rate),
            ("00:01:00:00", FrameRate::Fps30)
        );
    }

    #[test]
    fn signal_should_follow_the_input() {
        use xhape_engine::chase::Reading;
        assert_eq!(Signal::of(None), Signal::Waiting);
        let listening = |reading| InputStatus {
            state: InputState::Listening,
            reading,
        };
        assert_eq!(Signal::of(Some(&listening(None))), Signal::Waiting);
        let reading = Reading {
            frame: 10,
            rate: xhape_core::FrameRate::Fps25,
            running: true,
        };
        assert_eq!(Signal::of(Some(&listening(Some(reading)))), Signal::Running);
        let missing = InputStatus {
            state: InputState::Missing,
            reading: None,
        };
        assert_eq!(Signal::of(Some(&missing)).lamp(), Lamp::Fault);
    }
}
