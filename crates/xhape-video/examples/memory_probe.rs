//! How much memory video players hold while they play: `cargo run --release -p xhape-video --example
//! memory_probe -- <speed> <seconds> <clip>...`. Each clip gets a player that is asked for the frame
//! of a clock running at `speed` times its rate (negative: backwards); the resident memory of the
//! process is printed after each second. Meant for a before/after of changes to the decoder.

use std::time::{Duration, Instant};

use xhape_video::VideoPlayer;

/// Resident memory of this process in MiB (Linux; elsewhere 0).
fn resident_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        })
        .map_or(0, |kib| kib / 1024)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let speed: f64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.0);
    let seconds: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(10);
    // `STOP_AFTER=<s>` stops asking for frames after that many seconds, like clips that stopped playing.
    let stop_after: Option<u64> = std::env::var("STOP_AFTER")
        .ok()
        .and_then(|v| v.parse().ok());
    let clips: Vec<String> = args.collect();
    assert!(!clips.is_empty(), "give at least one clip");

    println!("start: {} MiB", resident_mib());
    let players: Vec<VideoPlayer> = clips
        .iter()
        .map(|clip| VideoPlayer::start(clip).expect("the player thread starts"))
        .collect();
    while players
        .iter()
        .any(|p| p.state() == xhape_video::PlayerState::Pending)
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("open: {} MiB", resident_mib());

    let frames: Vec<u64> = players
        .iter()
        .map(|p| p.info().map_or(0, |info| info.frames))
        .collect();
    let began = Instant::now();
    let mut peak = 0;
    let mut next_report = 1;
    while began.elapsed().as_secs() < seconds {
        let t = began.elapsed().as_secs_f64();
        let stopped = stop_after.is_some_and(|after| began.elapsed().as_secs() >= after);
        for (player, &total) in players.iter().zip(&frames) {
            if total == 0 || stopped {
                continue;
            }
            let source = (t * 30.0 * speed).rem_euclid(total as f64) as u64;
            player.request(source);
            let _ = player.latest();
        }
        std::thread::sleep(Duration::from_millis(8));
        peak = peak.max(resident_mib());
        if began.elapsed().as_secs() >= next_report {
            println!("{next_report:>3} s: {} MiB (peak {peak})", resident_mib());
            next_report += 1;
        }
    }
    let delivered: Vec<_> = players
        .iter()
        .map(|p| p.latest().map(|f| (f.width, f.height)))
        .collect();
    for player in &players {
        let t = player.stats().take_timing();
        println!(
            "decoded {} (avg {:.1} ms, max {:.1} ms), seeks {}, source pictures {}",
            t.frames,
            t.total_nanos as f64 / t.frames.max(1) as f64 / 1e6,
            t.max_nanos as f64 / 1e6,
            t.seeks,
            t.source_pictures
        );
    }
    println!("last pictures: {delivered:?}; peak {peak} MiB");
}
