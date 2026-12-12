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
            Event::GraphPatchesChanged(patches) => app.emit("graph-patches-changed", patches),
            Event::GraphMacrosChanged(macros) => app.emit("graph-macros-changed", macros),
            Event::GraphProjectChanged(state) => app.emit("graph-project-changed", state),
            Event::MediaProgress(progress) => app.emit("media-progress", progress),
            Event::MediaCollectProgress(progress) => app.emit("media-collect-progress", progress),
            Event::VideoConvertProgress(progress) => app.emit("video-convert-progress", progress),
            Event::RecoveryError => app.emit("recovery-error", ()),
            Event::TimelineAdvanced(state) => app.emit("timeline-advanced", state),
            Event::OutputDeviceBack => app.emit("output-device-back", ()),
            Event::ControlAction(action) => app.emit("control-action", action),
            Event::ControlLearned(trigger) => app.emit("control-learned", trigger),
            Event::VjControl(controlled) => app.emit("vj-control", controlled),
            Event::VjLearned(source) => app.emit("vj-learned", source),
            Event::VjLearnRefused(source) => app.emit("vj-learn-refused", source),
        };
    });
}
