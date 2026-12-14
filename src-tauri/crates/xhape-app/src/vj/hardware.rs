//! The VJ status bar's system load, sampled only while its window asks for it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::App;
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

impl App {
    /// Sends one load sample a second to `sink` until the watch `id` is stopped.
    pub fn vj_hardware_watch(
        &self,
        id: u32,
        sink: impl FnMut(VjHardwareStats) -> bool + Send + 'static,
    ) {
        let outputs = Arc::clone(self.video_output());
        let mut system = xhape_hardware::Sampler::default();
        let mut fps = xhape_hardware::Fps::default();
        let mut changes = Changes::default();
        let mut samples = 0_u32;
        self.watches().start(
            id,
            SAMPLE_EVERY,
            move || {
                let outputs = outputs.hardware_outputs();
                let mut seen = HashSet::new();
                let gpus: Vec<_> = outputs
                    .iter()
                    .map(|output| output.gpu.clone())
                    .filter(|gpu| seen.insert((gpu.vendor, gpu.device, gpu.name.clone())))
                    .collect();
                let usage = system.sample(&gpus);
                // One line every 30 s for the diagnostics: what Xhape itself holds, beside the whole computer.
                if samples.is_multiple_of(30) {
                    let mib = |bytes: Option<u64>| bytes.map_or(-1, |bytes| (bytes >> 20) as i64);
                    log::info!(
                        "VJ memory: process {} MiB, computer {} of {} MiB",
                        mib(usage.process_ram_bytes),
                        mib(usage.ram_used_bytes),
                        mib(usage.ram_total_bytes)
                    );
                }
                samples = samples.wrapping_add(1);
                changes.next(VjHardwareStats {
                    fps: fps.sample(
                        Instant::now(),
                        outputs
                            .iter()
                            .map(|output| (output.screen.clone(), output.frames)),
                    ),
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
