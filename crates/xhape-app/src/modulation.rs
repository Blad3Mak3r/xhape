//! Modulation of the VJ grid while it plays (see `xhape_project::vj_modulation`): every frame step
//! and the grid's sound ask for a copy of the grid with its modulated values in place of the
//! stored ones, evaluated on the composition's clock and the analysis' bands.
//!
//! The layer `volume` and `master` reach the grid's sound, which is mixed from a [`GridMix`]
//! built ahead of the audio callback: while any of them is modulated, a timer rebuilds it thirty
//! times a second, and the callback smooths the gain between two builds. Nothing is evaluated in
//! the callback.
//!
//! [`GridMix`]: xhape_engine::grid_audio::GridMix

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use chrono::Timelike;
use xhape_core::FrameRate;
use xhape_project::generator::Clocks;
use xhape_project::vj::Vj;
use xhape_project::vj_modulation::{self, Bands, Clock, Launches, Modulator, Sound, Values};

use crate::analysis::SharedAnalysis;
use crate::video::VideoProbes;
use crate::vj::SharedGrid;
use crate::watch::Changes;
use crate::{App, SharedSession};

/// How often the grid's sound is rebuilt while a layer's volume or master is modulated.
const SOUND_EVERY: Duration = Duration::from_millis(33);

/// The smoothing of the audio sources, shared by every screen and the sound.
pub struct Modulation {
    modulator: Mutex<Modulator>,
    analysis: SharedAnalysis,
    /// Where the show's timecode is, while a clock shows it (see `vj::timecode`).
    timecode: Mutex<Option<(u64, FrameRate)>>,
}

pub type SharedModulation = Arc<Modulation>;

impl Modulation {
    pub(crate) fn reset_project(&self) {
        *self
            .modulator
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Modulator::default();
    }

    /// The modulator, told what plays when `vj` has envelopes that ask.
    fn modulator(
        &self,
        vj: &Vj,
        launches: impl FnOnce() -> Launches,
    ) -> std::sync::MutexGuard<'_, Modulator> {
        let launches = vj.has_envelopes().then(launches);
        let mut modulator = self
            .modulator
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        modulator.launches = launches.unwrap_or_default();
        modulator
    }

    pub fn new(analysis: SharedAnalysis) -> Self {
        Self {
            modulator: Mutex::default(),
            analysis,
            timecode: Mutex::default(),
        }
    }

    /// `vj` with its modulated values at `clock`; the grid itself, borrowed, when it has none. `launches` says what
    /// plays (see [`xhape_video::GridPlay::launches`]) and is only asked when an envelope needs it.
    pub fn apply<'a>(
        &self,
        vj: &'a Vj,
        clock: Clock,
        launches: impl FnOnce() -> Launches,
    ) -> Cow<'a, Vj> {
        if !vj.is_modulated() {
            return Cow::Borrowed(vj);
        }
        let bands = self.analysis.bands.load();
        let mut modulator = self.modulator(vj, launches);
        vj_modulation::modulate(vj, &mut modulator, clock, bands)
    }

    /// What to draw of `vj` at `clock`: `vj` itself when nothing is modulated, else `drawn`, a
    /// copy kept by the caller between frames (it must be reset to `None` whenever `vj`
    /// changes) and patched in place.
    pub fn draw<'a>(
        &self,
        vj: &'a Vj,
        drawn: &'a mut Option<Vj>,
        clock: Clock,
        launches: impl FnOnce() -> Launches,
    ) -> &'a Vj {
        if !vj.is_modulated() {
            *drawn = None;
            return vj;
        }
        let bands = self.analysis.bands.load();
        let mut modulator = self.modulator(vj, launches);
        let copy = drawn.get_or_insert_with(|| vj.clone());
        vj_modulation::modulate_into(vj, copy, &mut modulator, clock, bands);
        copy
    }

    pub fn bands(&self) -> Bands {
        self.analysis.bands.load()
    }

    /// The clocks for the generators that show one.
    pub fn clocks(&self) -> Clocks {
        let now = chrono::Local::now().time();
        Clocks {
            day: Duration::from_secs(now.num_seconds_from_midnight().into()),
            timecode: *self.timecode.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// Says where the show's timecode is, for [`Self::clocks`].
    pub fn set_timecode(&self, timecode: Option<(u64, FrameRate)>) {
        *self.timecode.lock().unwrap_or_else(PoisonError::into_inner) = timecode;
    }

    /// The sound for the generators that draw it.
    pub fn sound(&self) -> Arc<Sound> {
        self.analysis.sound()
    }

    /// The modulated values of `vj` at `clock`.
    pub fn values(&self, vj: &Vj, clock: Clock, launches: impl FnOnce() -> Launches) -> Values {
        let bands: Bands = self.analysis.bands.load();
        let mut modulator = self.modulator(vj, launches);
        vj_modulation::values(vj, &mut modulator, clock, bands)
    }
}

/// How often the timer looks at the grid while nothing needs it.
const IDLE_EVERY: Duration = Duration::from_millis(250);

/// The timer's thread, to wake it when the grid is edited.
static TIMER: OnceLock<thread::Thread> = OnceLock::new();

/// Wakes the timer after an edit of the grid, so a new modulation is followed at once.
pub fn wake() {
    if let Some(timer) = TIMER.get() {
        timer.unpark();
    }
}

/// Starts the timer that keeps the grid's sound following a modulated volume, for as long as the
/// app lives. It runs at full pace only while the sound is modulated or a clip lasts beats; else it
/// looks every [`IDLE_EVERY`], or when [`wake`] is called.
pub(crate) fn start(app: &Arc<App>) {
    let app = Arc::downgrade(app);
    let _ = thread::Builder::new()
        .name("xhape-vj-modulation".into())
        .spawn(move || timer(&app));
}

fn timer(app: &Weak<App>) {
    let mut tempo = 0.0;
    let _ = TIMER.set(thread::current());
    let mut busy = false;
    loop {
        if busy {
            thread::sleep(SOUND_EVERY);
        } else {
            thread::park_timeout(IDLE_EVERY);
        }
        let Some(app) = app.upgrade() else {
            return;
        };
        let session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
        let modulated = session.grid_ref().is_some_and(Vj::is_sound_modulated);
        // A clip that lasts a number of beats sounds at the speed the tempo makes of it.
        let bpm = session.tempo_bpm();
        let retempo = bpm != tempo && session.grid_ref().is_some_and(Vj::has_beat_clips);
        tempo = bpm;
        busy = modulated || session.grid_ref().is_some_and(Vj::has_beat_clips);
        drop(session);
        if modulated || retempo {
            app.vj_refresh_sound();
        }
    }
}

impl App {
    /// Sends the modulated values of the grid to `sink` whenever they change, until the watch `id`
    /// is stopped: for the inspector to mark on its controls. Empty outside a VJ project or when
    /// nothing is modulated.
    pub fn vj_modulation_watch(&self, id: u32, sink: impl FnMut(Values) -> bool + Send + 'static) {
        let session = Arc::clone(self.session());
        let (grid, modulation) = (Arc::clone(self.grid()), Arc::clone(self.modulation()));
        let probes = Arc::clone(self.video_probes());
        let mut changes = Changes::default();
        self.watches().start(
            id,
            Duration::from_millis(33),
            move || changes.next(values(&session, &grid, &probes, &modulation)),
            sink,
        );
    }
}

fn values(
    session: &SharedSession,
    grid: &SharedGrid,
    probes: &VideoProbes,
    modulation: &Modulation,
) -> Values {
    let Some(vj) = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .grid_shared()
    else {
        return Values::default();
    };
    if !vj.is_modulated() {
        return Values::default();
    }
    let bpm = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tempo_bpm();
    let (play, tick, clock) = crate::video::output::tick_grid(grid, probes, &vj, bpm);
    modulation.values(&vj, clock, || play.launches(&vj, tick, &probes.lengths()))
}
