//! Portable output settings are edits of the current document. The preferences
//! window has no copy of the undo stack and never owns the editor.
use super::CueEditor;
use crate::{PreferencesWindow, ProjectOutputs, ProjectRoute};
use slint::{ComponentHandle, ModelRc};
use std::rc::Rc;
use xhape_project::{CueOp, DmxOp, DmxProtocol, ProjectState, SignalOp, routing::AudioRoutingOp};

impl CueEditor {
    pub(crate) fn draw_outputs(&self, window: &PreferencesWindow) {
        let state = self.state.borrow();
        let out = &state.document.project().output;
        let heading = |name: String| ProjectRoute {
            kind: "heading".into(),
            name: name.into(),
            ..Default::default()
        };
        let mut routes = vec![heading(self.say("prefs.signals"))];
        let signal = |id: String, name: String| ProjectRoute {
            kind: "signal".into(),
            id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        for item in &out.ltc {
            routes.push(signal(
                format!("ltc:{}", item.slot),
                format!("LTC {}", item.slot),
            ));
        }
        routes.push(signal(String::new(), "LTC".into()));
        for item in &out.mtc {
            routes.push(signal(
                format!("mtc:{}", item.slot),
                format!("MTC {}", item.slot),
            ));
        }
        routes.push(signal(String::new(), "MTC".into()));
        let mut clock = signal(
            if out.midi_clock {
                "clock".into()
            } else {
                String::new()
            },
            self.say("prefs.clock"),
        );
        clock.host = "clock".into();
        routes.push(clock);
        let mut click = signal(
            if out.metronome.is_some() {
                "click".into()
            } else {
                String::new()
            },
            self.say("prefs.click"),
        );
        click.host = "click".into();
        routes.push(click);
        routes.push(heading(self.say("prefs.audio")));
        for bus in &out.audio {
            routes.push(ProjectRoute {
                kind: "bus".into(),
                id: bus.id.as_str().into(),
                name: bus.name.as_str().into(),
                ..Default::default()
            });
        }
        routes.push(ProjectRoute {
            kind: "bus".into(),
            ..Default::default()
        });
        routes.push(heading("OSC".into()));
        for target in &out.osc {
            routes.push(ProjectRoute {
                kind: "osc".into(),
                id: target.id.as_str().into(),
                name: target.name.as_str().into(),
                host: target.host.as_str().into(),
                number: target.port.to_string().into(),
                ..Default::default()
            });
        }
        routes.push(ProjectRoute {
            kind: "osc".into(),
            ..Default::default()
        });
        routes.push(heading("DMX · Art-Net / sACN".into()));
        for target in &out.dmx {
            routes.push(ProjectRoute {
                kind: "dmx".into(),
                id: target.id.as_str().into(),
                name: target.name.as_str().into(),
                host: target.host.as_str().into(),
                sacn: target.protocol == DmxProtocol::Sacn,
                ..Default::default()
            });
        }
        routes.push(ProjectRoute {
            kind: "dmx".into(),
            ..Default::default()
        });
        window
            .global::<ProjectOutputs>()
            .set_routes(ModelRc::from(routes.as_slice()));
    }

    pub(crate) fn edit_output(
        self: &Rc<Self>,
        row: ProjectRoute,
        remove: bool,
    ) -> Result<(), String> {
        if !self.can_import() || self.show.borrow().panel().is_some() {
            return Err(self.say("prefs.stop"));
        }
        let project = self.state.borrow().document.project().clone();
        let id = row.id.to_string();
        let name = row.name.to_string();
        let host = row.host.to_string();
        let new = id.is_empty();
        let invalid = || self.say("prefs.invalid");
        let answer: ProjectState = match row.kind.as_str() {
            "signal" => {
                let op = match host.as_str() {
                    "clock" => SignalOp::SetMidiClock { enabled: !remove },
                    "click" => SignalOp::SetMetronome { enabled: !remove },
                    _ if new && name == "LTC" => SignalOp::AddLtc,
                    _ if new && name == "MTC" => SignalOp::AddMtc,
                    _ => {
                        let (kind, slot) = id.split_once(':').ok_or_else(invalid)?;
                        let slot = slot.parse().map_err(|_| invalid())?;
                        if kind == "ltc" {
                            SignalOp::RemoveLtc { slot }
                        } else {
                            SignalOp::RemoveMtc { slot }
                        }
                    }
                };
                self.app
                    .output_signal_edit(project, op)
                    .map_err(|e| e.to_string())?
            }
            "bus" => {
                let op = if remove {
                    AudioRoutingOp::Remove { id }
                } else if new {
                    AudioRoutingOp::Add { name }
                } else {
                    AudioRoutingOp::Rename { id, name }
                };
                self.app
                    .audio_routing_edit(project, op)
                    .map_err(|e| e.to_string())?
            }
            "osc" => {
                let op = if remove {
                    CueOp::RemoveDestination { id }
                } else {
                    let port = row.number.trim().parse().map_err(|_| invalid())?;
                    if new {
                        CueOp::AddDestination { name, host, port }
                    } else {
                        CueOp::UpdateDestination {
                            id,
                            name,
                            host,
                            port,
                        }
                    }
                };
                self.app
                    .cue_edit(project, op)
                    .map_err(|e| e.to_string())?
                    .state
            }
            "dmx" => {
                let protocol = if row.sacn {
                    DmxProtocol::Sacn
                } else {
                    DmxProtocol::Artnet
                };
                let op = if remove {
                    DmxOp::RemoveDestination { id }
                } else if new {
                    DmxOp::AddDestination {
                        name,
                        protocol,
                        host,
                    }
                } else {
                    DmxOp::UpdateDestination {
                        id,
                        name,
                        protocol,
                        host,
                    }
                };
                self.app
                    .dmx_edit(project, op)
                    .map_err(|e| e.to_string())?
                    .state
            }
            _ => return Err(invalid()),
        };
        if self.state.borrow().document.project() != &answer.project {
            self.edited(Ok(answer));
            self.reopen_output();
        }
        Ok(())
    }
}
