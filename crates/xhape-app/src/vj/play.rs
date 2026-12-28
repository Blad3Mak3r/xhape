use super::*;
use xhape_project::vj::{Autopilot, Direction};

use crate::App;
use crate::video::SharedProbes;

fn grid_of(session: &SharedSession) -> Result<Arc<Vj>> {
    session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .grid_shared()
        .ok_or_else(|| ProjectError::Invalid("only a VJ project has a grid".into()))
}

/// Applies `change` to what the grid plays, with the grid as the project has it, and answers with
/// the new state.
pub(crate) fn play(
    app: &App,
    change: impl FnOnce(&mut GridPlay, &Vj, Tick) -> Result<()>,
) -> Result<GridState> {
    let session = app.session();
    let probes = app.video_probes();
    let vj = grid_of(session)?;
    let bpm = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tempo_bpm();
    let mut grid = app.grid().lock().unwrap_or_else(PoisonError::into_inner);
    let before = grid.play.clone();
    grid.play.retain(&vj);
    let now = grid.tick(&vj, bpm, &|id| probes.probed(id));
    grid.play.retime(&vj, now.time);
    change(&mut grid.play, &vj, now)?;
    let answer = state(session, probes, &vj, &grid, now, bpm);
    let advanced = grid.take_advanced();
    let changed = advanced || grid.play != before;
    let blackout_changed = grid.play.blackout() != before.blackout();
    drop(grid);
    if blackout_changed {
        log::info!(
            "VJ blackout: {}",
            if answer.blackout { "on" } else { "off" }
        );
    }
    // The window asks for the state all the time; the sound changes only when what plays does.
    if changed {
        app.vj_refresh_sound();
    }
    Ok(answer)
}

/// What the grid plays now; `None` when no VJ show is open.
pub(crate) fn play_state(app: &App) -> Option<GridState> {
    play(app, |_, _, _| Ok(())).ok()
}

/// Where the playhead of `clip` is while `grid` plays it, 0 to 1 of its length.
pub(crate) fn position(app: &App, grid: &mut Grid, vj: &Vj, bpm: f64, clip: &str) -> Option<f64> {
    let probes = app.video_probes();
    let tick = grid.tick(vj, bpm, &|id| probes.probed(id));
    state(app.session(), probes, vj, grid, tick, bpm)
        .playing
        .into_iter()
        .find(|playing| playing.clip == clip)?
        .position
}

/// Where a playing clip is and how it moves, for the window to draw its transport.
#[derive(Debug, PartialEq)]
pub(super) struct Report {
    pub(super) position: Option<f64>,
    pub(super) progress: Option<f64>,
    pub(super) remaining: Option<f64>,
    pub(super) rate: f64,
    pub(super) pass_seconds: Option<f64>,
}

impl Report {
    /// `length` is the video's, in seconds; `None` while it is not known, and for a generator.
    pub(super) fn of(head: &Playhead, tick: Tick, bpm: f64, length: Option<f64>) -> Self {
        let motion = head.motion();
        let Some(length) = length else {
            return Self {
                position: None,
                progress: None,
                remaining: None,
                rate: motion.direction.sign() * f64::from(motion.speed),
                pass_seconds: None,
            };
        };
        let u = head.phase(tick, length);
        let position = motion.place(u);
        let (start, span) = (
            f64::from(motion.region.start),
            f64::from(motion.region.span()),
        );
        let progress = position.map(|x| (x - start) / span);
        let speed = motion.rate(length, bpm);
        // Which edge of the region it moves towards: a ping-pong on its way back turns.
        let back = motion.playback == Playback::PingPong && u.rem_euclid(2.0) > 1.0;
        let towards = if back { -speed } else { speed };
        // Played at random, the place says nothing of what is left of the pass.
        let progress_left = if motion.direction == Direction::Random {
            position.map(|_| u - u.floor())
        } else {
            progress
        };
        let remaining = progress_left
            .filter(|_| speed != 0.0)
            .map(|inside| if towards > 0.0 { 1.0 - inside } else { inside } / speed.abs());
        Self {
            position,
            progress,
            remaining,
            rate: speed * span * length,
            pass_seconds: motion.pass_seconds(length, bpm),
        }
    }
}

pub(super) fn state(
    session: &SharedSession,
    probes: &SharedProbes,
    vj: &Vj,
    grid: &Grid,
    tick: Tick,
    bpm: f64,
) -> GridState {
    let now = tick.time;
    let mut playing: Vec<PlayingClip> = grid
        .play
        .playing()
        .iter()
        .filter_map(|(layer, launched)| {
            let (shown, at, head) = launched.shown(now)?;
            let elapsed = now.saturating_sub(at);
            let (_, clip) = vj.find_clip(shown)?;
            // Only the videos playing are copied, not the whole list on every poll. A generator
            // and a still image last the clip's duration.
            let duration = f64::from(clip.duration);
            let length = if let Some(generator) = &clip.generator {
                // A live input has no length: no position, progress or countdown.
                (!generator.is_endless() && !vj.flows(clip)).then_some(duration)
            } else {
                let asset = session
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .video_copy(&clip.asset);
                asset
                    .and_then(|asset| probes.known(session, &asset))
                    .map(|probe| {
                        if probe.still {
                            duration
                        } else {
                            probe.seconds()
                        }
                    })
            };
            let mut report = Report::of(head, tick, bpm, length);
            // Particles have no end: what is left is what the autopilot leaves them on.
            if vj.flows(clip)
                && vj
                    .layers
                    .iter()
                    .any(|l| &l.id == layer && l.autopilot != Autopilot::Off)
            {
                report.remaining =
                    Some(duration - elapsed.as_secs_f64()).filter(|left| *left > 0.0);
            }
            let fading = launched.fading(now);
            let transition = fading.map(|fade| fade.progress(now));
            let stopping = launched.clip.is_none();
            let fade = if stopping {
                fading
                    .and_then(|fade| {
                        fade.from
                            .as_ref()
                            .map(|left| left.level * (1.0 - fade.progress(now)))
                    })
                    .unwrap_or(0.0)
            } else {
                transition.unwrap_or(1.0)
            };
            let level = vj
                .layers
                .iter()
                .find(|l| &l.id == layer)
                .map_or(0.0, |l| grid.play.level(vj, l));
            Some(PlayingClip {
                level: level * fade,
                layer: layer.clone(),
                clip: shown.to_owned(),
                seconds: elapsed.as_secs_f64(),
                position: report.position,
                progress: report.progress,
                remaining: report.remaining,
                region: clip.region,
                cues: clip.cues,
                rate: report.rate,
                pass_seconds: report.pass_seconds,
                transition,
                stopping,
                line: clip
                    .generator
                    .as_ref()
                    .and_then(|generator| generator.shown_line(tick.beats))
                    .map(|line| line as u32),
            })
        })
        .collect();
    playing.sort_by(|a, b| a.layer.cmp(&b.layer));
    GridState {
        playing,
        pending: grid.play.pending_clips(tick),
        has_pending: grid.play.has_pending(),
        quantum: grid.play.quantum(),
        column: grid.play.column().map(str::to_owned),
        crossfader: grid.play.crossfader(),
        master: grid.play.master(),
        blackout: grid.play.blackout(),
        beats: tick.beats,
        beats_paused: grid.paused(),
        link_peers: grid.link.as_ref().map(|link| link.peers()),
    }
}
