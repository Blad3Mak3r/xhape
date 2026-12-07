//! The application API the UI calls: runtime state, one method per operation, the event bus and
//! platform paths. It knows no toolkit; its methods block, and the caller chooses the thread.

pub mod dropped;
pub mod events;
pub mod history;
pub mod media;
pub mod paths;
pub mod preferences;
pub mod progress;
pub mod recents;
pub mod recovery;
pub mod session;
pub mod startup;
pub mod vj_media_tempos;
pub mod watch;

pub use events::{Event, Events};
pub use paths::Paths;
pub use session::SharedSession;

pub struct App {
    paths: Paths,
    events: Events,
    preferences: preferences::Store,
    session: SharedSession,
    recoveries: recovery::SharedRecoveries,
}

impl App {
    pub fn new(paths: Paths) -> Self {
        let recoveries =
            std::sync::Arc::new(recovery::Recoveries::new(paths.data.join("recovery")));
        Self {
            paths,
            events: Events::default(),
            preferences: preferences::Store::default(),
            session: SharedSession::default(),
            recoveries,
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn events(&self) -> &Events {
        &self.events
    }

    /// The project being edited. Shared with the parts of the app that are not moved here yet
    /// (the transport, the video output, the VJ grid...), which lock it as they always did.
    pub fn session(&self) -> &SharedSession {
        &self.session
    }
}
