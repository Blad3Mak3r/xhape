//! The status bar and the composition bar of the VJ screen show the load of the computer and a recording on
//! the way: how a sample of either is worded, which the screen only draws.

use crate::video::RecordState;
use crate::vj::hardware::VjHardwareStats;

/// What a reading the computer cannot give shows.
pub const MISSING: &str = "—";

/// The load readout: each counter as it is written, and the details its tooltips give.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readout {
    pub fps: String,
    pub gpu: String,
    pub cpu: String,
    pub ram: String,
    /// The renderers' names, separated by commas; empty when there are none.
    pub gpu_names: String,
    /// The memory used and the memory there is, in GiB, when the system says both.
    pub ram_gib: Option<(String, String)>,
}

fn percent(value: Option<f32>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_owned(),
        |v| format!("{}%", v.clamp(0.0, 100.0).round() as u32),
    )
}

/// Bytes as GiB with one decimal.
pub fn gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

/// The readout of a sample; every counter is missing while there is none.
pub fn readout(stats: Option<&VjHardwareStats>) -> Readout {
    let Some(stats) = stats else {
        return Readout {
            fps: MISSING.into(),
            gpu: MISSING.into(),
            cpu: MISSING.into(),
            ram: MISSING.into(),
            ..Readout::default()
        };
    };
    let ram_gib = stats
        .ram_used_bytes
        .zip(stats.ram_total_bytes)
        .map(|(used, total)| (gib(used), gib(total)));
    let ram = stats
        .ram_used_bytes
        .zip(stats.ram_total_bytes)
        .filter(|(_, total)| *total > 0)
        .map(|(used, total)| used as f64 / total as f64 * 100.0);
    Readout {
        fps: stats
            .fps
            .filter(|fps| fps.is_finite())
            .map_or_else(|| MISSING.to_owned(), |fps| format!("{:.1}", fps.max(0.0))),
        gpu: percent(stats.gpu_percent),
        cpu: percent(stats.cpu_percent),
        ram: percent(ram.map(|p| p as f32)),
        gpu_names: stats.gpu_names.join(", "),
        ram_gib,
    }
}

/// Milliseconds as `H:MM:SS`.
pub fn elapsed(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
}

/// What the REC indicator shows of a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub elapsed: String,
    pub dropped: u64,
    /// Where the file is written, for the tooltip.
    pub path: String,
}

/// The indicator of a recording, or none while nothing records.
pub fn recording(state: &RecordState) -> Option<Recording> {
    state.recording.then(|| Recording {
        elapsed: elapsed(state.elapsed_ms),
        dropped: state.dropped,
        path: state.path.clone().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats() -> VjHardwareStats {
        VjHardwareStats {
            fps: Some(59.96),
            gpu_percent: Some(12.4),
            cpu_percent: Some(140.0),
            ram_used_bytes: Some(8 * 1024 * 1024 * 1024),
            ram_total_bytes: Some(32 * 1024 * 1024 * 1024),
            gpu_names: vec!["A".into(), "B".into()],
        }
    }

    #[test]
    fn the_readout_should_round_clamp_and_name_the_renderers() {
        let read = readout(Some(&stats()));
        assert_eq!(read.fps, "60.0");
        assert_eq!(read.gpu, "12%");
        assert_eq!(read.cpu, "100%");
        assert_eq!(read.ram, "25%");
        assert_eq!(read.gpu_names, "A, B");
        assert_eq!(read.ram_gib, Some(("8.0".into(), "32.0".into())));
    }

    #[test]
    fn a_counter_the_system_cannot_give_should_stay_missing() {
        assert_eq!(readout(None).fps, MISSING);
        let mut sample = stats();
        sample.gpu_percent = None;
        sample.ram_total_bytes = Some(0);
        sample.fps = Some(f32::NAN);
        let read = readout(Some(&sample));
        assert_eq!((read.gpu.as_str(), read.ram.as_str()), (MISSING, MISSING));
        assert_eq!(read.fps, MISSING);
    }

    #[test]
    fn a_recording_should_show_its_time_and_only_while_it_runs() {
        assert_eq!(elapsed(3_723_900), "1:02:03");
        let mut state = RecordState::default();
        assert!(recording(&state).is_none());
        state.recording = true;
        state.elapsed_ms = 65_000;
        state.dropped = 2;
        let shown = recording(&state).unwrap();
        assert_eq!((shown.elapsed.as_str(), shown.dropped), ("0:01:05", 2));
    }
}
