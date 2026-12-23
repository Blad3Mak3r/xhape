//! The VJ show's place in an Ableton Link session: joined while the show asks for it, with its
//! tempo shared both ways.
//!
//! The beat phase is the grid's (see `Grid::count`); what this thread does is
//! join and leave the session as `vj.link` says, and carry the tempo across: the operator's tempo
//! goes to the session, a peer's comes into the show as a change of the project that the window
//! is told of, like a controller's. Which way a tempo goes is decided by [`xhape_link::sync_tempo`].

use std::sync::{Arc, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use xhape_link::{Link, Tempo, sync_tempo};
use xhape_project::VjOp;
use xhape_project::vj_mapping::Target;

use super::control::{make_move, send_moves};
use crate::App;

/// How often the session is looked at.
const POLL: Duration = Duration::from_millis(20);
/// The least time between two changes of the project made by a peer dragging the tempo.
const APPLY_EVERY: Duration = Duration::from_millis(100);

/// A session that was joined, and the tempo both sides had last.
struct Joined {
    link: Arc<Link>,
    known: f64,
    /// When the project last took a peer's tempo.
    applied: Option<Instant>,
}

/// Starts the thread that follows `vj.link` of the open project for as long as the app runs.
pub(crate) fn start(app: &Arc<App>) {
    let app = Arc::downgrade(app);
    let _ = thread::Builder::new()
        .name("xhape-link".into())
        .spawn(move || run(&app));
}

fn run(weak: &Weak<App>) {
    let mut joined: Option<Joined> = None;
    loop {
        thread::sleep(POLL);
        let Some(app) = weak.upgrade() else {
            return;
        };
        let (wanted, bpm) = {
            let session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
            (
                session.grid_ref().is_some_and(|vj| vj.link),
                session.tempo_bpm(),
            )
        };
        let grid = app.grid();
        match (wanted, joined.as_mut()) {
            (true, None) => {
                let link = Arc::new(Link::new(bpm));
                link.set_enabled(true);
                grid.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .set_link(Some(Arc::clone(&link)), bpm);
                log::info!("joined the Ableton Link session at {bpm} BPM");
                joined = Some(Joined {
                    link,
                    known: bpm,
                    applied: None,
                });
            }
            (false, Some(_)) => {
                if let Some(left) = joined.take() {
                    grid.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .set_link(None, bpm);
                    left.link.set_enabled(false);
                    log::info!("left the Ableton Link session");
                }
            }
            (true, Some(session)) => follow(&app, session, bpm),
            (false, None) => {}
        }
    }
}

/// Carries the tempo across to the side that did not change it.
fn follow(app: &App, session: &mut Joined, bpm: f64) {
    let now = Instant::now();
    match sync_tempo(session.known, session.link.tempo(), bpm) {
        Tempo::ToLink(tempo) => {
            session.link.set_tempo(tempo);
            session.known = tempo;
        }
        Tempo::ToShow(tempo) => {
            if session
                .applied
                .is_some_and(|at| now.duration_since(at) < APPLY_EVERY)
            {
                return;
            }
            match make_move(app, &Target::Bpm, VjOp::SetBpm { bpm: tempo }) {
                Ok(()) => {
                    session.known = tempo;
                    session.applied = Some(now);
                    send_moves(app);
                }
                Err(err) => log::warn!("the Link tempo {tempo} was refused: {err}"),
            }
        }
        Tempo::Same => {
            // The show has the session's tempo to the two decimals it keeps.
            if (session.link.tempo() - bpm).abs() <= xhape_link::TEMPO_EPSILON {
                session.known = bpm;
            }
        }
    }
}
