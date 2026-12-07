//! Forwards what `xhape_app` announces to the webviews under the names the UI listens to.
use std::sync::Arc;

use tauri::{AppHandle, Emitter};
use xhape_app::{App, Event};

pub(crate) fn forward(core: &Arc<App>, app: &AppHandle) {
    let app = app.clone();
    core.events().subscribe(move |event| {
        let _ = match event {
            Event::PreferencesChanged(prefs) => app.emit("preferences-changed", prefs),
            Event::StartupStep(step) => app.emit("startup-step", step),
        };
    });
}
