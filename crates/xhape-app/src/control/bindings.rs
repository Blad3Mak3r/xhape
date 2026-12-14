//! Remote control actions exposed by the native preferences window.
use super::{MidiPrefs, prefs};
use ControlAction::*;
use xhape_engine::control::{Binding, ControlAction, Feedback, MidiTrigger, TriggerKind};

pub const ACTIONS: &[(&str, ControlAction)] = &[
    ("go", Go),
    ("devamp", Devamp),
    ("cancelDevamp", CancelDevamp),
    ("play", Play),
    ("pause", Pause),
    ("toggle", Toggle),
    ("stop", Stop),
    ("nextCue", NextCue),
    ("prevCue", PrevCue),
    ("nextMarker", NextMarker),
    ("prevMarker", PrevMarker),
    ("gotoCue", GotoCue(1)),
    ("stepFrames", StepFrames(1)),
    ("stepSeconds", StepSeconds(1)),
    ("nextTimeline", NextTimeline),
    ("prevTimeline", PrevTimeline),
    ("selectTimeline", SelectTimeline(1)),
    ("viewEdit", ViewEdit),
    ("viewLive", ViewLive),
    ("panic", Panic),
];

pub fn action_index(action: ControlAction) -> usize {
    ACTIONS
        .iter()
        .position(|(_, a)| std::mem::discriminant(a) == std::mem::discriminant(&action))
        .expect("all remote actions are listed")
}
pub fn value(action: ControlAction) -> Option<String> {
    match action {
        GotoCue(n) | SelectTimeline(n) => Some(n.to_string()),
        StepSeconds(n) | StepFrames(n) => Some(n.to_string()),
        _ => None,
    }
}
pub fn trigger_label(t: MidiTrigger) -> String {
    let name = match t.kind {
        TriggerKind::Note => format!("Note {}", crate::vj_view::map::note_name(t.number)),
        TriggerKind::Cc => format!("CC {}", t.number),
        TriggerKind::Program => format!("Program {}", t.number),
    };
    format!("{name} · ch {}", t.channel)
}

impl MidiPrefs {
    pub fn assign(&mut self, trigger: MidiTrigger, action: ControlAction) {
        let feedback = self
            .bindings
            .iter()
            .find(|b| b.trigger == trigger)
            .and_then(|b| b.feedback);
        self.bindings.retain(|b| b.trigger != trigger);
        self.bindings.insert(
            0,
            Binding {
                trigger,
                action,
                feedback,
            },
        );
    }

    pub fn edit_binding(
        &mut self,
        slot: usize,
        field: &str,
        text: &str,
        index: i32,
    ) -> Result<(), String> {
        let invalid = || "prefs.invalid".to_owned();
        let binding = self.bindings.get_mut(slot).ok_or_else(invalid)?;
        let text = text.trim();
        match field {
            "remove" => {
                self.bindings.remove(slot);
            }
            "action" => binding.action = ACTIONS.get(index as usize).ok_or_else(invalid)?.1,
            "value" => {
                let action = match binding.action {
                    GotoCue(_) => GotoCue(text.parse().map_err(|_| invalid())?),
                    SelectTimeline(_) => SelectTimeline(text.parse().map_err(|_| invalid())?),
                    StepFrames(_) => StepFrames(text.parse().map_err(|_| invalid())?),
                    StepSeconds(_) => StepSeconds(text.parse().map_err(|_| invalid())?),
                    _ => return Err(invalid()),
                };
                if !prefs::valid(action) {
                    return Err("prefs.actionNumber".into());
                }
                binding.action = action;
            }
            "reset" => binding.feedback = None,
            "on" | "off" => {
                let mut feedback = binding.feedback.unwrap_or_else(|| {
                    Feedback::preset(self.port_name.as_deref().unwrap_or_default())
                });
                let n = text
                    .parse()
                    .ok()
                    .filter(|n: &u8| *n < 128)
                    .ok_or("prefs.midiByte")?;
                if field == "on" {
                    feedback.on = n;
                } else {
                    feedback.off = n;
                }
                binding.feedback = Some(feedback);
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reassigning_a_pad_preserves_feedback_and_rejects_bad_values() {
        let mut midi = MidiPrefs::default();
        let t = MidiTrigger {
            kind: TriggerKind::Note,
            channel: 1,
            number: 60,
        };
        midi.assign(t, Go);
        midi.edit_binding(0, "on", "20", -1).unwrap();
        midi.assign(t, StepFrames(1));
        assert_eq!(midi.bindings.len(), 1);
        assert!(midi.edit_binding(0, "on", "128", -1).is_err());
        assert_eq!(midi.bindings[0].feedback.unwrap().on, 20);
        assert!(midi.edit_binding(0, "value", "0", -1).is_err());
        midi.edit_binding(0, "value", "-5", -1).unwrap();
        assert_eq!(midi.bindings[0].action, StepFrames(-5));
        for (i, (_, action)) in ACTIONS.iter().enumerate() {
            assert_eq!(action_index(*action), i);
        }
        midi.edit_binding(0, "remove", "", -1).unwrap();
        assert!(midi.bindings.is_empty());
    }
}
