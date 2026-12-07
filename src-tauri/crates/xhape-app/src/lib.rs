//! The application API the UI calls: runtime state, one method per operation, the event bus and
//! platform paths. It knows no toolkit; its methods block, and the caller chooses the thread.

pub mod events;
pub mod paths;
pub mod preferences;
pub mod recents;
pub mod startup;

pub use events::{Event, Events};
pub use paths::Paths;

pub struct App {
    paths: Paths,
    events: Events,
    preferences: preferences::Store,
}

impl App {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            events: Events::default(),
            preferences: preferences::Store::default(),
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn events(&self) -> &Events {
        &self.events
    }
}
