//! What the application announces; each front end subscribes and shows it its own way.

use std::sync::{Arc, Mutex, PoisonError};

use xhape_project::ProjectState;
use xhape_project::graph::{Macro, Patch};

use xhape_engine::control::MidiTrigger;
use xhape_project::vj_mapping::Source;

use crate::control::WindowAction;
use crate::media::CollectProgress;
use crate::preferences::Preferences;
use crate::progress::MediaProgress;
use crate::startup::Step;
use crate::video::ConvertProgress;
use crate::vj::control::Controlled;

#[derive(Debug, Clone)]
pub enum Event {
    PreferencesChanged(Box<Preferences>),
    StartupStep(Step),
    /// The patches of the VJ project's Graph Editor library changed outside its window.
    GraphPatchesChanged(Vec<Patch>),
    GraphMacrosChanged(Vec<Macro>),
    GraphProjectChanged(Box<ProjectState>),
    MediaProgress(MediaProgress),
    MediaCollectProgress(CollectProgress),
    /// How far the conversion of a video to HAP has got.
    VideoConvertProgress(ConvertProgress),
    /// The autosave failed; told once until it works again.
    RecoveryError,
    /// The show ended and the next timeline was made the active one; the project after the change.
    TimelineAdvanced(Box<ProjectState>),
    /// The programme's audio device, lost while the output ran, can be opened again.
    OutputDeviceBack,
    /// The remote control asked for something of the transport or the show and it was not done; why.
    TransportFailed(String),
    /// A video or a drawing could not be opened or decoded: the name of its file.
    MediaFailed(String),
    /// Nobody can be cut out of a live input on this computer.
    CutoutFailed,
    /// The MIDI panic of the remote control did not reach everything: the ports, or why.
    PanicFailed(String),
    /// What only the window can do, asked by the remote control: open the output to play, switch
    /// the view.
    ControlAction(WindowAction),
    /// The trigger the user touched while learning a binding.
    ControlLearned(MidiTrigger),
    /// A controller or the Link session changed the VJ project.
    VjControl(Box<Controlled>),
    /// The control the user touched while learning the source of a VJ mapping.
    VjLearned(Source),
    /// The web remote was switched, or its devices changed.
    WebChanged(crate::web::WebSummary),
    /// The key the learn refused because the app uses it.
    VjLearnRefused(Source),
    /// What the user touched could not be mapped, and why: the wait for a control is over.
    VjLearnFailed(String),
}

type Subscriber = Box<dyn Fn(&Event) + Send + Sync>;

/// A handle to the subscribers: a clone reaches the same ones, so a thread can keep its own.
#[derive(Default, Clone)]
pub struct Events(Arc<Mutex<Vec<Subscriber>>>);

impl Events {
    pub fn subscribe(&self, subscriber: impl Fn(&Event) + Send + Sync + 'static) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(subscriber));
    }

    /// Hands `event` to every subscriber, in the order they subscribed. A subscriber must not
    /// subscribe from inside the call. Subscribers run on the caller's thread, so a caller must not
    /// hold any lock of its own while emitting: a subscriber that takes it would deadlock.
    pub fn emit(&self, event: Event) {
        for subscriber in self.0.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            subscriber(&event);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;
    use crate::startup::{Step, StepId, StepState};

    #[test]
    fn emit_should_reach_every_subscriber() {
        let events = Events::default();
        let count = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let count = count.clone();
            events.subscribe(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
            });
        }

        events.emit(Event::StartupStep(Step {
            id: StepId::Audio,
            state: StepState::Ready,
            count: None,
            message: None,
        }));

        assert_eq!(count.load(Ordering::SeqCst), 2);
    }
}
