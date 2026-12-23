//! The files written from a timeline: the LTC sound and the cue sheet.

use super::*;

impl CueEditor {
    pub(super) fn export_ltc(self: &Rc<Self>) {
        let panel = self.window.global::<crate::LtcExport>();
        if !panel.get_visible() || panel.get_busy() || !panel.get_saved_path().is_empty() {
            return;
        }
        let Some(options) = xhape_app::export::LtcOptions::from_selection(
            panel.get_rate(),
            panel.get_depth(),
            &panel.get_pre_roll(),
        ) else {
            panel.set_error(self.say("show.error.ltcOptions").into());
            return;
        };
        panel.set_error(Default::default());
        panel.set_busy(true);
        let project = self.state.borrow().document.project().clone();
        let work = Arc::clone(&self.project_work);
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV", &["wav"])
                    .set_file_name(format!("{}.wav", project.name))
                    .save_file()
                else {
                    return Ok(None);
                };
                let mut last = -1;
                app.ltc_export(&project, &path, Some(options), |fraction| {
                    let percent = (fraction * 100.0).round() as i32;
                    if percent == last {
                        return;
                    }
                    last = percent;
                    let work = Arc::clone(&work);
                    on_editor(move |editor| {
                        if Arc::ptr_eq(&work, &editor.project_work) && work.active() {
                            editor
                                .window
                                .global::<crate::LtcExport>()
                                .set_percent(percent);
                        }
                    });
                })?;
                Ok(Some(path))
            },
            |editor, result: Result<_, xhape_project::ProjectError>| {
                let panel = editor.window.global::<crate::LtcExport>();
                panel.set_busy(false);
                panel.set_percent(-1);
                match result {
                    Ok(Some(path)) => {
                        let saved = slint::SharedString::from(path.display().to_string());
                        panel.set_saved_path(saved.clone());
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(saved);
                    }
                    Ok(None) => {}
                    Err(err) => panel.set_error(editor.told(&err.to_string()).into()),
                }
            },
        );
    }

    pub(super) fn export_sheet(self: &Rc<Self>, all: bool) {
        use xhape_app::export::SheetScope;
        use xhape_engine::cue_sheet::SheetLabels;
        let project = self.state.borrow().document.project().clone();
        let labels = |prefix: &str, keys: &[&str]| {
            keys.iter()
                .map(|key| (key.to_string(), self.say(&format!("{prefix}.{key}"))))
                .collect()
        };
        let (scope, labels) = (
            if all {
                SheetScope::All
            } else {
                SheetScope::Active
            },
            SheetLabels {
                lang: self.say("cueSheet.lang"),
                title: self.say("cueSheet.title"),
                timeline: self.say("cueSheet.timeline"),
                frame_rate: self.say("project.frameRate"),
                empty: self.say("cueSheet.empty"),
                number: self.say("cueSheet.number"),
                timecode: self.say("cueSheet.timecode"),
                name: self.say("cueSheet.name"),
                kind: self.say("cueSheet.kind"),
                action: self.say("cueSheet.action"),
                detail: self.say("cueSheet.detail"),
                track: self.say("cueSheet.track"),
                duration: self.say("cueSheet.duration"),
                kinds: labels(
                    "live.kind",
                    &["operator", "audio", "note", "midi", "osc", "dmx", "video"],
                ),
                actions: labels(
                    "live.action",
                    &[
                        "noteOn",
                        "noteOff",
                        "controlChange",
                        "programChange",
                        "msc",
                        "sysEx",
                        "osc",
                    ],
                ),
                rates: labels("frameRate", &["fps24", "fps25", "fps2997Drop", "fps30"]),
            },
        );
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("CSV", &["csv"])
                    .add_filter("HTML", &["html"])
                    .set_file_name(format!("{}.csv", project.name))
                    .save_file()
                else {
                    return Ok(None);
                };
                app.cue_sheet_export(&project, scope, &labels, &path)
                    .map_err(|e| e.to_string())?;
                Ok(Some(path))
            },
            |editor, result: Result<_, String>| match result {
                Err(e) => editor.tell_error(&e),
                Ok(Some(path)) => editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(path.display().to_string().into()),
                Ok(None) => {}
            },
        );
    }
}
