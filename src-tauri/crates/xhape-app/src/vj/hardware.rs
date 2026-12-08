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
