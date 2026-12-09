//! From the application's event bus to the UI thread.

use std::sync::Arc;

use xhape_app::{App, Event};

use crate::language;

use crate::shell::on_ui;

/// Subscribes once; each event that a window shows is handed to the event loop.
///
/// Only the startup steps are shown so far. The other events are left out until their windows
/// exist: the project and the transport streams arrive with the editor (C1), the media and
/// conversion progress with the media dialog (R2), the Graph Editor ones with its window (G1), the
/// VJ ones with the VJ views (V1) and the control ones with the setup pages (R1).
pub fn bridge(app: &Arc<App>) {
    app.events().subscribe(|event| match event {
        Event::PreferencesChanged(prefs) => {
            let locale = prefs.locale;
            on_ui(move |_| language::select(locale));
        }
        Event::StartupStep(step) => {
            if let Some(message) = &step.message {
                log::warn!("startup step {:?}: {message}", step.id);
            }
            let step = step.clone();
            on_ui(move |shell| shell.set_startup_step(&step));
        }
        Event::VideoConvertProgress(progress) => {
            let progress = progress.clone();
            crate::shell::on_editor(move |editor| editor.convert_progress(&progress));
        }
        Event::MediaProgress(progress) => {
            let progress = progress.clone();
            crate::shell::on_vj(move |editor| editor.media_progress(&progress));
        }
        Event::VjControl(controlled) => {
            let controlled = controlled.clone();
            crate::shell::on_vj(move |editor| editor.controlled(*controlled));
        }
        Event::VjLearned(source) => {
            let source = source.clone();
            crate::shell::on_vj(move |editor| editor.map_learned(source));
        }
        Event::VjLearnRefused(source) => {
            let source = source.clone();
            crate::shell::on_vj(move |editor| editor.map_refused(source));
        }
        _ => {}
    });
}
