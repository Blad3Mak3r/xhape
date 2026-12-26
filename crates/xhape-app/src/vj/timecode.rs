//! Launching clips by timecode: a clip with a launch timecode starts when the show's clock (its own
//! transport, or the LTC or MTC coming in) passes it.
//!
//! One thread looks at the clock while the show has such clips, or a clock generator that shows the timecode, which
//! it tells where the clock is. Only running timecode launches, so
//! typing a place or parking the sender starts nothing.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use xhape_core::FrameRate;
use xhape_engine::chase::Reading;
use xhape_engine::transport::TransportState;
use xhape_project::generator::{ClockTime, Generator};
use xhape_project::vj::{Clip, ClockSource, Vj};

use super::play;
use crate::App;
use crate::timecode_in::{Source, Subscription};

/// How often the clock is looked at while a clip waits for it.
const EVERY: Duration = Duration::from_millis(10);

/// How often a show with no clip to launch is looked at.
const IDLE_EVERY: Duration = Duration::from_millis(250);

/// Starts the thread, for as long as the app lives.
pub(crate) fn start(app: &Arc<App>) {
    let app = Arc::downgrade(app);
    let _ = thread::Builder::new()
        .name("xhape-vj-timecode".into())
        .spawn(move || run(&app));
}

fn run(weak: &Weak<App>) {
    let mut follow = Follow::default();
    let mut input = None;
    let mut every = IDLE_EVERY;
    loop {
        thread::sleep(every);
        let Some(app) = weak.upgrade() else {
            return;
        };
        let vj = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .grid_shared()
            .filter(|vj| {
                vj.layers
                    .iter()
                    .flat_map(|layer| &layer.clips)
                    .any(|clip| clip.timecode.is_some() || shows_timecode(clip))
            });
        let Some(vj) = vj else {
            (follow, input, every) = (Follow::default(), None, IDLE_EVERY);
            app.modulation().set_timecode(None);
            continue;
        };
        every = EVERY;
        let reading = reading(&app, &vj, &mut input);
        app.modulation()
            .set_timecode(reading.map(|now| (now.frame, now.rate)));
        let clips = reading
            .map(|reading| follow.due(&vj, reading))
            .unwrap_or_default();
        if clips.is_empty() {
            continue;
        }
        let launched = play(&app, |play, vj, now| {
            for clip in &clips {
                play.launch_now(vj, clip, now);
            }
            Ok(())
        });
        match launched {
            Ok(_) => log::info!("timecode launched {} clips", clips.len()),
            Err(err) => log::warn!("timecode could not launch the clips: {err}"),
        }
    }
}

/// Whether the clip is a clock that shows the timecode.
fn shows_timecode(clip: &Clip) -> bool {
    matches!(
        clip.generator,
        Some(Generator::Clock {
            shows: ClockTime::Timecode,
            ..
        })
    )
}

/// Where the show's clock is. `input` keeps the LTC or MTC input open while it is the source.
fn reading(app: &Arc<App>, vj: &Vj, input: &mut Option<Subscription>) -> Option<Reading> {
    let source = match vj.clock {
        ClockSource::Internal => {
            *input = None;
            let clock = app
                .session()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .vj_project()?
                .timelines
                .first()?
                .timecode
                .clone();
            // The output is not open until something plays: the clock is then at its start.
            let position = app.transport_position();
            return Some(Reading {
                frame: position.map_or(clock.start, |position| position.frame),
                rate: clock.frame_rate,
                running: position.is_some_and(|position| position.state == TransportState::Playing),
            });
        }
        ClockSource::Ltc => Source::Ltc,
        ClockSource::Mtc => Source::Mtc,
    };
    if input.as_ref().is_none_or(|input| input.source != source) {
        *input = Some(Subscription::new(app, source));
    }
    app.timecode_status(source).reading
}

/// Where the clock was when it last ran.
#[derive(Debug, Default)]
struct Follow {
    last: Option<(u64, FrameRate)>,
}

impl Follow {
    /// The clips whose timecode the clock has passed since the last call, one a layer: the last it
    /// passed. A clock that starts or jumps launches what is up to half a second behind it, as the
    /// first frames are lost while a reader locks, and none of the clips it jumped over.
    fn due(&mut self, vj: &Vj, now: Reading) -> Vec<String> {
        if !now.running {
            return Vec::new();
        }
        let second = u64::from(now.rate.nominal_fps());
        let before = self.last.replace((now.frame, now.rate));
        let passed: Box<dyn Fn(u64) -> bool> = match before {
            Some((last, rate))
                if rate == now.rate && last <= now.frame && now.frame - last <= second =>
            {
                Box::new(move |frame| frame > last && frame <= now.frame)
            }
            _ => Box::new(move |frame| frame <= now.frame && now.frame - frame <= second / 2),
        };
        let mut due: HashMap<&str, (u64, &str)> = HashMap::new();
        for layer in &vj.layers {
            for clip in &layer.clips {
                let Some(frame) = clip.launch_frame(now.rate).filter(|frame| passed(*frame)) else {
                    continue;
                };
                let best = due.entry(&layer.id).or_insert((frame, &clip.id));
                if frame > best.0 {
                    *best = (frame, &clip.id);
                }
            }
        }
        due.into_values().map(|(_, clip)| clip.to_owned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::VjOp;
    use xhape_project::{Project, ProjectMode};

    /// A show with two solids on one layer, launched at 10 and 12 seconds.
    fn show() -> (Vj, [String; 2]) {
        let mut project = Project::new("Show", FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut id = 0;
        let mut new_id = || {
            id += 1;
            format!("g{id}")
        };
        project.vj = Vj::starting(&mut new_id);
        let layer = project.vj.layers[0].id.clone();
        let columns: Vec<String> = project.vj.decks[0].columns[..2]
            .iter()
            .map(|column| column.id.clone())
            .collect();
        for (column, at) in columns.iter().zip(["00:00:10:00", "00:00:12:00"]) {
            let place = VjOp::PlaceGenerator {
                generator: Generator::Bars,
                layer: layer.clone(),
                column: column.clone(),
            };
            xhape_project::vj::apply(&mut project, place, &mut new_id).unwrap();
            project.vj.layers[0].clips.last_mut().unwrap().timecode = Some(at.into());
        }
        let ids = [0, 1].map(|at: usize| project.vj.layers[0].clips[at].id.clone());
        (project.vj, ids)
    }

    fn at(frame: u64, running: bool) -> Reading {
        Reading {
            frame,
            rate: FrameRate::Fps25,
            running,
        }
    }

    #[test]
    fn a_clip_should_launch_once_when_the_clock_passes_it() {
        let (vj, [first, second]) = show();
        let mut follow = Follow::default();
        assert!(follow.due(&vj, at(248, true)).is_empty());
        assert_eq!(follow.due(&vj, at(251, true)), [first]);
        assert!(follow.due(&vj, at(252, true)).is_empty());
        assert!(follow.due(&vj, at(252, false)).is_empty(), "paused");
        assert!(follow.due(&vj, at(253, true)).is_empty(), "and gone on");
        assert!(
            follow.due(&vj, at(299, true)).is_empty(),
            "a jump short of it"
        );
        assert_eq!(follow.due(&vj, at(300, true)), [second]);
    }

    #[test]
    fn a_jump_should_launch_only_what_it_lands_on() {
        let (vj, [first, _]) = show();
        let mut follow = Follow::default();
        assert!(follow.due(&vj, at(0, true)).is_empty());
        assert!(
            follow.due(&vj, at(400, true)).is_empty(),
            "both were skipped"
        );
        assert!(follow.due(&vj, at(250, false)).is_empty(), "parked on it");
        assert_eq!(follow.due(&vj, at(252, true)), [first], "back to it");
    }
}
