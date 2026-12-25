//! Portable output settings are edits of the current document. The preferences
//! window has no copy of the undo stack and never owns the editor.
use super::CueEditor;
use crate::ProjectRoute;
use std::rc::Rc;
use xhape_project::{CueOp, DmxOp, DmxProtocol, ProjectState, SignalOp, routing::AudioRoutingOp};

impl CueEditor {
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
            "signal" | "level" | "clock" => {
                let op = match host.as_str() {
                    "clock" => SignalOp::SetMidiClock { enabled: !remove },
                    "click" => SignalOp::SetMetronome { enabled: !remove },
                    _ => crate::preferences::timecode_op(&row, remove).ok_or_else(invalid)?,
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
