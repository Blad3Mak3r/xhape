//! The VJ status bar's system load, sampled only while its window asks for it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::App;
use crate::video::HardwareOutput;
use crate::watch::Changes;

const SAMPLE_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VjHardwareStats {
    pub fps: Option<f32>,
    pub gpu_percent: Option<f32>,
    pub cpu_percent: Option<f32>,
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub gpu_names: Vec<String>,
}

/// The frames of the outputs whose rate is shown: the windows, or the screens sent to other programs
/// when there is no window. Those are sent at the show's rate, far below that of a fast display.
fn counted(outputs: &[HardwareOutput]) -> impl Iterator<Item = (String, u64)> {
    let windows = outputs.iter().any(|output| output.window);
    outputs
        .iter()
        .filter(move |output| output.window == windows)
        .map(|output| (output.screen.clone(), output.frames))
}

impl App {
    /// Sends one load sample a second to `sink` until the watch `id` is stopped.
    pub fn vj_hardware_watch(
        &self,
        id: u32,
        sink: impl FnMut(VjHardwareStats) -> bool + Send + 'static,
    ) {
        let video = Arc::clone(self.video_output());
        let mut system = xhape_hardware::Sampler::default();
        let mut fps = xhape_hardware::Fps::default();
        let mut changes = Changes::default();
        let mut samples = 0_u32;
        let mut logged: Option<u64> = None;
        self.watches().start(
            id,
            SAMPLE_EVERY,
            move || {
                let outputs = video.hardware_outputs();
                let mut seen = HashSet::new();
                let gpus: Vec<_> = outputs
                    .iter()
                    .map(|output| output.gpu.clone())
                    .filter(|gpu| seen.insert((gpu.vendor, gpu.device, gpu.name.clone())))
                    .collect();
                let usage = system.sample(&gpus);
                // A line every 30 s for the diagnostics, and one when the process grows or shrinks by
                // 64 MiB or more, so a jump lands beside the clip or window that caused it in the log.
                let held = usage.process_ram_bytes.map(|bytes| bytes >> 20);
                let moved = held
                    .zip(logged)
                    .is_some_and(|(now, then): (u64, u64)| now.abs_diff(then) >= 64);
                if samples.is_multiple_of(30) || moved {
                    let mib = |bytes: Option<u64>| bytes.map_or(-1, |bytes| (bytes >> 20) as i64);
                    log::info!(
                        "VJ memory: process {} MiB, computer {} of {} MiB; {}",
                        mib(usage.process_ram_bytes),
                        mib(usage.ram_used_bytes),
                        mib(usage.ram_total_bytes),
                        video.held()
                    );
                    logged = held;
                }
                samples = samples.wrapping_add(1);
                changes.next(VjHardwareStats {
                    fps: fps.sample(Instant::now(), counted(&outputs)),
                    gpu_percent: usage.gpu_percent,
                    cpu_percent: usage.cpu_percent,
                    ram_used_bytes: usage.ram_used_bytes,
                    ram_total_bytes: usage.ram_total_bytes,
                    gpu_names: gpus.into_iter().map(|gpu| gpu.name).collect(),
                })
            },
            sink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(screen: &str, window: bool) -> HardwareOutput {
        HardwareOutput {
            screen: screen.into(),
            frames: 7,
            window,
            gpu: xhape_hardware::Gpu {
                name: String::new(),
                vendor: 0,
                device: 0,
            },
        }
    }

    #[test]
    fn counted_should_leave_out_the_screens_sent_while_there_is_a_window() {
        let outputs = [output("main", true), output("ndi", false)];

        let screens: Vec<_> = counted(&outputs).map(|(screen, _)| screen).collect();

        assert_eq!(screens, ["main"]);
    }

    #[test]
    fn counted_should_take_the_screens_sent_when_there_is_no_window() {
        let outputs = [output("ndi", false)];

        assert_eq!(counted(&outputs).count(), 1);
    }
}
