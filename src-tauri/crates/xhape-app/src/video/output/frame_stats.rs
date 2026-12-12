//! What an output window's frames cost, summed on its render thread and written to the log as one
//! line every [`REPORT_EVERY`]: frame times, missed refreshes and where the CPU time goes, with
//! the GPU time when the adapter measures it. Diagnostics only; nothing here waits or locks.

use std::time::{Duration, Instant};
use xhape_render::DrawStats;

/// How often a window writes its line.
pub(super) const REPORT_EVERY: Duration = Duration::from_secs(10);

/// The refresh period assumed when a window is slower than 60 Hz.
const BUDGET_MS: f32 = 1000.0 / 60.0;

/// An interval longer than this many refresh periods missed at least one refresh.
const MISSED_AFTER: f32 = 1.5;

/// The most intervals kept in a window of [`REPORT_EVERY`]: 400 fps for 10 s.
const MAX_SAMPLES: usize = 4096;

/// The value below which `percent` of `sorted` (ascending) falls, by nearest rank.
pub(super) fn percentile(sorted: &[f32], percent: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (percent / 100.0 * sorted.len() as f32).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// The median, P95 and P99 of a set of times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Summary {
    pub median: f32,
    pub p95: f32,
    pub p99: f32,
}

/// Summarises `samples`, sorting them; `None` when there are none.
pub(super) fn summarize(samples: &mut [f32]) -> Option<Summary> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_by(f32::total_cmp);
    Some(Summary {
        median: percentile(samples, 50.0),
        p95: percentile(samples, 95.0),
        p99: percentile(samples, 99.0),
    })
}

/// The refresh period to judge by: the typical interval of a window at 60 Hz or faster (a 144 Hz
/// display is judged by 6.9 ms), and the 60 Hz budget when it runs slower.
pub(super) fn refresh_period(median_ms: f32) -> f32 {
    median_ms.clamp(1.0, BUDGET_MS)
}

/// How many `intervals` lasted longer than [`MISSED_AFTER`] refresh periods.
pub(super) fn missed_refreshes(intervals: &[f32], period_ms: f32) -> usize {
    intervals
        .iter()
        .filter(|&&interval| interval > period_ms * MISSED_AFTER)
        .count()
}

fn ms(duration: Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

/// One window's measurements since its last line.
pub(super) struct WindowMetrics {
    since: Instant,
    last_present: Option<Instant>,
    /// Milliseconds between consecutive presented frames.
    intervals: Vec<f32>,
    /// Refreshing the mapping from the session (its lock and the copy).
    pub lock: Duration,
    /// Taking the grid snapshot (its lock and the modulation).
    pub grid: Duration,
    /// The renderer's own counters, summed.
    draw: DrawStats,
    gpu: Vec<f32>,
    /// The window's pictures that could not be opened from the decoder's texture were logged.
    noted: bool,
    /// The last interval presented nothing and said so, so that a window that stays black does not
    /// repeat itself.
    quiet: bool,
    /// Draws that returned an error.
    failed: u32,
}

impl WindowMetrics {
    pub(super) fn new() -> Self {
        Self {
            since: Instant::now(),
            last_present: None,
            intervals: Vec::new(),
            lock: Duration::ZERO,
            grid: Duration::ZERO,
            draw: DrawStats::default(),
            gpu: Vec::new(),
            noted: false,
            quiet: false,
            failed: 0,
        }
    }

    /// A frame reached the display now.
    pub(super) fn presented(&mut self, now: Instant) {
        if let Some(last) = self.last_present.replace(now)
            && self.intervals.len() < MAX_SAMPLES
        {
            self.intervals.push(ms(now.duration_since(last)));
        }
    }

    /// A draw returned an error (the surface or the device, which the renderer reports apart).
    pub(super) fn failed(&mut self) {
        self.failed += 1;
    }

    /// Nothing was presented (idle or black): the next interval starts afresh.
    pub(super) fn paused(&mut self) {
        self.last_present = None;
    }

    pub(super) fn due(&self) -> bool {
        self.since.elapsed() >= REPORT_EVERY
    }

    /// Adds what the renderer counted and measured on the GPU since the last call.
    pub(super) fn add(&mut self, stats: DrawStats, gpu: &[Duration]) {
        let d = &mut self.draw;
        d.frames += stats.frames;
        d.compositions += stats.compositions;
        d.acquire += stats.acquire;
        d.stage += stats.stage;
        d.upload += stats.upload;
        d.uploads += stats.uploads;
        d.upload_bytes += stats.upload_bytes;
        d.yuv += stats.yuv;
        d.shared += stats.shared;
        d.shared_fallbacks += stats.shared_fallbacks;
        d.shared_refusal = d.shared_refusal.or(stats.shared_refusal);
        d.encode += stats.encode;
        d.submit += stats.submit;
        d.submits += stats.submits;
        d.present += stats.present;
        d.timeouts += stats.timeouts;
        d.occluded += stats.occluded;
        d.outdated += stats.outdated;
        d.lost += stats.lost;
        self.gpu.extend(gpu.iter().map(|&time| ms(time)));
    }

    /// The line for the window `name`, or `None` when it presented nothing.
    pub(super) fn line(&mut self, name: &str) -> Option<String> {
        let seconds = self.since.elapsed().as_secs_f32().max(f32::EPSILON);
        let frames = self.draw.frames;
        let times = summarize(&mut self.intervals);
        if frames == 0 || times.is_none() {
            return None;
        }
        let times = times?;
        let period = refresh_period(times.median);
        let missed = missed_refreshes(&self.intervals, period);
        let n = frames as f32;
        let per = |d: Duration| ms(d) / n;
        let d = &self.draw;
        let gpu = summarize(&mut self.gpu).map_or_else(
            || "gpu n/a".to_owned(),
            |g| {
                format!(
                    "gpu median {:.2} ms p95 {:.2} ms (n={})",
                    g.median,
                    g.p95,
                    self.gpu.len()
                )
            },
        );
        Some(format!(
            "VJ output {name}: {:.1} fps over {:.0} s ({frames} frames), \
             frame median {:.2} ms p95 {:.2} ms p99 {:.2} ms, missed {missed} (period {period:.1} ms); \
             cpu per frame: lock {:.2} ms grid {:.2} ms stage {:.2} ms \
             (upload {:.2} ms: {} textures {:.1} MB, {} yuv, {} shared) encode {:.2} ms \
             submit {:.2} ms ({:.1} submits) present {:.2} ms, acquire {:.2} ms; \
             compositions {:.2}/frame; {}; {gpu}",
            n / seconds,
            seconds,
            times.median,
            times.p95,
            times.p99,
            per(self.lock),
            per(self.grid),
            per(d.stage),
            per(d.upload),
            d.uploads,
            d.upload_bytes as f64 / 1e6,
            d.yuv,
            d.shared,
            per(d.encode),
            per(d.submit),
            d.submits as f32 / n,
            per(d.present),
            per(d.acquire),
            d.compositions as f32 / n,
            self.refused(),
        ))
    }

    /// The draws that gave no frame since the last line, by why.
    fn refused(&self) -> String {
        let d = &self.draw;
        format!(
            "draws with no frame: {} timeout, {} occluded, {} outdated, {} lost, {} failed",
            d.timeouts, d.occluded, d.outdated, d.lost, self.failed
        )
    }

    /// Writes the line and starts a new window, keeping the last present so the interval across
    /// the boundary is not lost.
    pub(super) fn report(&mut self, name: &str) {
        if let Some(line) = self.line(name) {
            log::info!("{line}");
            self.quiet = false;
        } else if !self.quiet {
            // A window that stays white or black says why once, instead of saying nothing.
            self.quiet = true;
            log::info!(
                "VJ output {name}: no frame presented in {:.0} s ({} drawn); {}",
                self.since.elapsed().as_secs_f32(),
                self.draw.frames,
                self.refused()
            );
        }
        let fallbacks = self.draw.shared_fallbacks;
        if fallbacks > 0
            && !self.noted
            && let Some(reason) = self.draw.shared_refusal
        {
            log::warn!(
                "VJ output {name}: {fallbacks} D3D12 pictures could not be opened by this screen \
                 and were copied to memory: {reason}"
            );
        }
        *self = Self {
            last_present: self.last_present,
            noted: self.noted || fallbacks > 0,
            quiet: self.quiet,
            ..Self::new()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let mut samples: Vec<f32> = (1..=100).rev().map(|n| n as f32).collect();
        let summary = summarize(&mut samples).unwrap();
        assert_eq!(
            summary,
            Summary {
                median: 50.0,
                p95: 95.0,
                p99: 99.0
            }
        );
        assert_eq!(percentile(&[7.0], 99.0), 7.0);
        assert_eq!(percentile(&[], 50.0), 0.0);
        assert!(summarize(&mut []).is_none());
    }

    #[test]
    fn a_spike_shows_in_the_tail_and_not_the_median() {
        let mut samples = vec![16.7; 98];
        samples.extend([50.0, 80.0]);
        let summary = summarize(&mut samples).unwrap();
        assert_eq!(summary.median, 16.7);
        assert_eq!(summary.p99, 50.0);
    }

    #[test]
    fn a_missed_refresh_is_an_interval_over_one_and_a_half_periods() {
        let intervals = [16.7, 25.0, 25.1, 33.4, 50.0];
        assert_eq!(missed_refreshes(&intervals, 16.667), 3);
        assert_eq!(missed_refreshes(&[], 16.667), 0);
    }

    #[test]
    fn the_period_follows_a_fast_display_and_is_capped_at_the_60_hz_budget() {
        assert_eq!(refresh_period(6.9), 6.9);
        assert_eq!(refresh_period(33.3), BUDGET_MS);
    }

    #[test]
    fn the_line_reports_frame_times_and_no_gpu_without_timestamps() {
        let mut metrics = WindowMetrics::new();
        let start = Instant::now();
        for n in 0..10 {
            metrics.presented(start + Duration::from_millis(17 * n));
        }
        metrics.add(
            DrawStats {
                frames: 10,
                compositions: 10,
                submits: 20,
                uploads: 4,
                upload_bytes: 2_000_000,
                ..Default::default()
            },
            &[],
        );
        let line = metrics.line("main").unwrap();
        assert!(line.starts_with("VJ output main: "), "{line}");
        assert!(line.contains("frame median 17.00 ms"), "{line}");
        assert!(line.contains("missed 0"), "{line}");
        assert!(line.contains("4 textures 2.0 MB"), "{line}");
        assert!(line.contains("(2.0 submits)"), "{line}");
        assert!(line.contains("compositions 1.00/frame"), "{line}");
        assert!(line.contains("0 timeout, 0 occluded"), "{line}");
        assert!(line.ends_with("gpu n/a"), "{line}");
        metrics.add(DrawStats::default(), &[Duration::from_micros(2500)]);
        assert!(
            metrics
                .line("main")
                .unwrap()
                .ends_with("gpu median 2.50 ms p95 2.50 ms (n=1)")
        );
    }

    #[test]
    fn a_window_that_presented_nothing_writes_no_line() {
        assert!(WindowMetrics::new().line("main").is_none());
    }
}
