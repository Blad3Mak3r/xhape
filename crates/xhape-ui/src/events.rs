//! From the application's event bus to the UI thread.

use slint::ComponentHandle;
use std::sync::Arc;

use xhape_app::{App, Event};

use crate::language;

use crate::shell::on_ui;

/// Subscribes once; each event that a window shows is handed to the event loop.
///
/// Each window receives the events it displays.
pub fn bridge(app: &Arc<App>) {
    app.events().subscribe(|event| match event {
        Event::PreferencesChanged(prefs) => {
            let locale = prefs.locale;
            on_ui(move |_| language::select(locale));
            let keys = crate::editor::Keys::new(&prefs.keymap);
            crate::shell::on_editor(move |editor| editor.update_keys(keys));
            let actions = prefs.keymap.clone();
            crate::shell::on_vj(move |editor| editor.update_keys(actions));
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
            let again = progress.clone();
            crate::shell::on_editor(move |editor| editor.convert_progress(&progress));
            let last = again.clone();
            crate::shell::on_vj(move |editor| editor.convert_progress(&again));
            crate::shell::on_converter(move |converter| converter.progress(&last));
        }
        Event::MediaCollectProgress(progress) => {
            let percent = progress
                .done_bytes
                .saturating_mul(100)
                .checked_div(progress.total_bytes)
                .unwrap_or(0)
                .min(100) as i32;
            crate::shell::on_editor(move |e| {
                crate::media::progress(e.window().global::<crate::MediaData>(), percent)
            });
            crate::shell::on_vj(move |e| {
                crate::media::progress(e.window().global::<crate::MediaData>(), percent)
            });
        }
        Event::MediaProgress(progress) => {
            let progress = progress.clone();
            crate::shell::on_vj(move |editor| editor.media_progress(&progress));
        }
        Event::GraphProjectChanged(state) => {
            let project_id = state.project.meta.id.clone();
            let graphs = state.project.vj.graphs.clone();
            crate::shell::on_vj(move |editor| editor.graph_changed(&project_id, graphs));
        }
        Event::GraphPatchesChanged(_) => on_ui(|shell| shell.graph_changed()),
        Event::VjControl(controlled) => {
            let controlled = controlled.clone();
            crate::shell::on_vj(move |editor| editor.controlled(*controlled));
        }
        Event::ControlAction(action) => {
            let action = *action;
            crate::shell::on_editor(move |editor| editor.remote_action(action));
            if action == xhape_app::control::WindowAction::Play {
                crate::shell::on_vj(|editor| editor.remote_play());
            }
        }
        Event::TimelineAdvanced(state) => {
            let project = state.project.meta.id.clone();
            let active = state.active.clone();
            crate::shell::on_editor(move |editor| editor.timeline_advanced(&project, active));
        }
        Event::ControlLearned(trigger) => {
            let trigger = *trigger;
            on_ui(move |shell| shell.learned(trigger));
        }
        Event::VjLearned(source) => {
            let source = source.clone();
            crate::shell::on_vj(move |editor| editor.map_learned(source));
        }
        Event::VjLearnRefused(source) => {
            let source = source.clone();
            crate::shell::on_vj(move |editor| editor.map_refused(source));
        }
        Event::VjLearnFailed(why) => {
            let why = why.clone();
            crate::shell::on_vj(move |editor| editor.map_failed(&why));
        }
        Event::OutputDeviceBack => {
            crate::shell::on_editor(|editor| editor.device_back());
            crate::shell::on_vj(|editor| editor.device_back());
        }
        Event::TransportFailed(error) => {
            let (cue, vj) = (error.clone(), error.clone());
            crate::shell::on_editor(move |editor| editor.transport_failed(&cue));
            crate::shell::on_vj(move |editor| editor.transport_failed(&vj));
        }
        Event::MediaFailed(name) => {
            let (cue, vj) = (name.clone(), name.clone());
            crate::shell::on_editor(move |editor| editor.media_failed(&cue));
            crate::shell::on_vj(move |editor| editor.media_failed(&vj));
        }
        Event::CutoutFailed => {
            crate::shell::on_vj(|editor| editor.cutout_failed());
        }
        Event::PanicFailed(what) => {
            let (cue, vj) = (what.clone(), what.clone());
            crate::shell::on_editor(move |editor| editor.panic_failed(&cue));
            crate::shell::on_vj(move |editor| editor.panic_failed(&vj));
        }
        Event::WebChanged(summary) => {
            let summary = *summary;
            on_ui(move |shell| shell.web_changed(summary));
        }
        Event::RecoveryError => {
            crate::shell::on_editor(|editor| editor.autosave_failed());
            crate::shell::on_vj(|editor| editor.autosave_failed());
        }
        _ => {}
    });
}
