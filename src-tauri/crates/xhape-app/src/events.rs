//! What the application announces; each front end subscribes and shows it its own way.

use std::sync::{Mutex, PoisonError};

use xhape_project::ProjectState;
use xhape_project::graph::{Macro, Patch};

use crate::media::CollectProgress;
use crate::preferences::Preferences;
use crate::progress::MediaProgress;
use crate::startup::Step;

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
    /// The autosave failed; told once until it works again.
    RecoveryError,
}

type Subscriber = Box<dyn Fn(&Event) + Send + Sync>;

#[derive(Default)]
pub struct Events(Mutex<Vec<Subscriber>>);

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
