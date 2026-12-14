//! Samples the computer load shown beside the VJ output. Missing counters are normal: a platform
//! or driver that cannot report one leaves it absent instead of substituting another measurement.

use std::collections::HashMap;
use std::time::Instant;

use sysinfo::System;

#[cfg(target_os = "linux")]
mod gpu_linux;
#[cfg(windows)]
mod gpu_windows;

/// A graphics adapter used by an open Xhape output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
}

/// One sample of the computer's load. Memory is in bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub cpu_percent: Option<f32>,
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    /// What this process holds in memory (the working set on Windows, the resident set elsewhere).
    pub process_ram_bytes: Option<u64>,
    pub gpu_percent: Option<f32>,
}

/// Keeps the previous CPU and GPU readings required to calculate utilization.
pub struct Sampler {
    /// Absent where the platform cannot start a system reading; the counters then stay absent.
    system: Option<System>,
    cpu_ready: bool,
    #[cfg(windows)]
    gpu: Option<gpu_windows::Sampler>,
}

impl Default for Sampler {
    fn default() -> Self {
        let mut system = System::new().ok();
        if let Some(system) = system.as_mut() {
            system.refresh_cpu_usage();
        }
        Self {
            system,
            cpu_ready: false,
            #[cfg(windows)]
            gpu: gpu_windows::Sampler::new(),
        }
    }
}

impl Sampler {
    /// Refreshes the system counters. `gpus` are the adapters used by open Xhape output windows.
    pub fn sample(&mut self, gpus: &[Gpu]) -> Usage {
        if let Some(system) = self.system.as_mut() {
            system.refresh_cpu_usage();
            system.refresh_memory();
        }
        let process_ram_bytes = sysinfo::get_current_pid().ok().and_then(|pid| {
            let system = self.system.as_mut()?;
            system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
            system.process(pid).map(sysinfo::Process::memory)
        });
        let cpu_percent = self
            .system
            .as_ref()
            .filter(|_| self.cpu_ready)
            .map(|system| bounded(system.global_cpu_usage()));
        self.cpu_ready = true;
        let memory = self.system.as_ref().and_then(|system| {
            let total = system.total_memory();
            (total > 0).then(|| (system.used_memory().min(total), total))
        });

        Usage {
            cpu_percent,
            ram_used_bytes: memory.map(|(used, _)| used),
            ram_total_bytes: memory.map(|(_, total)| total),
            process_ram_bytes,
            gpu_percent: gpu_percent(self, gpus).map(bounded),
        }
    }
}

/// Calculates the slowest output's presentation rate from cumulative frame counters.
#[derive(Default)]
pub struct Fps {
    at: Option<Instant>,
    frames: HashMap<String, u64>,
}

impl Fps {
    pub fn sample(
        &mut self,
        now: Instant,
        outputs: impl IntoIterator<Item = (String, u64)>,
    ) -> Option<f32> {
        let outputs: Vec<_> = outputs.into_iter().collect();
        let elapsed = self.at.replace(now).map(|at| now.duration_since(at));
        let rate = elapsed
            .filter(|elapsed| !elapsed.is_zero())
            .and_then(|elapsed| {
                outputs
                    .iter()
                    .filter_map(|(screen, frames)| {
                        let before = self.frames.get(screen)?;
                        Some(frames.saturating_sub(*before) as f32 / elapsed.as_secs_f32())
                    })
                    .reduce(f32::min)
            });
        self.frames = outputs.into_iter().collect();
        rate
    }
}

fn bounded(percent: f32) -> f32 {
    percent.clamp(0.0, 100.0)
}

#[cfg(windows)]
fn gpu_percent(sampler: &mut Sampler, gpus: &[Gpu]) -> Option<f32> {
    (!gpus.is_empty())
        .then(|| sampler.gpu.as_mut()?.sample())
        .flatten()
}

#[cfg(target_os = "linux")]
fn gpu_percent(_sampler: &mut Sampler, gpus: &[Gpu]) -> Option<f32> {
    gpu_linux::sample(gpus)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn gpu_percent(_sampler: &mut Sampler, _gpus: &[Gpu]) -> Option<f32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn percentage_should_stay_in_its_display_range() {
        assert_eq!(bounded(-2.0), 0.0);
        assert_eq!(bounded(42.5), 42.5);
        assert_eq!(bounded(145.0), 100.0);
    }

    #[test]
    fn the_process_should_report_its_own_memory() {
        let usage = Sampler::default().sample(&[]);
        // A platform that cannot read it leaves it absent; where it can, a running test holds some.
        if let Some(bytes) = usage.process_ram_bytes {
            assert!(bytes > 1 << 20, "{bytes} bytes is too little for a process");
        }
    }

    #[test]
    fn fps_should_wait_for_a_second_reading() {
        let now = Instant::now();
        assert_eq!(Fps::default().sample(now, [("main".into(), 10)]), None);
    }

    #[test]
    fn fps_should_show_the_slowest_open_output() {
        let now = Instant::now();
        let mut fps = Fps::default();
        fps.sample(now, [("main".into(), 10), ("side".into(), 20)]);
        assert_eq!(
            fps.sample(
                now + Duration::from_secs(1),
                [("main".into(), 70), ("side".into(), 50)]
            ),
            Some(30.0)
        );
    }

    #[test]
    fn fps_should_be_absent_without_an_open_output() {
        let now = Instant::now();
        let mut fps = Fps::default();
        fps.sample(now, [("main".into(), 10)]);
        assert_eq!(
            fps.sample(now + Duration::from_secs(1), std::iter::empty()),
            None
        );
    }
}
