//! The mappings Xhape comes with for known MIDI controllers, made as the map file an import reads.
//!
//! Every one of them is laid out as the grid is: pads are clips, the bottom row the bottom layer, on whatever deck is
//! shown; faders are layer masters and knobs the dashboard. The numbers are the factory ones of each controller, from its
//! communications protocol.

use super::*;
use crate::vj_feedback::Lights;
use crate::vj_mapping::MidiKind::{self, Cc, Note};

/// A controller with a preset. The order is the one the menus list them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controller {
    ApcMini,
    ApcMiniMk2,
    Apc40,
    Apc40Mk2,
    /// The Mini MK3, the X and the Pro MK3, in their Programmer mode.
    Launchpad,
    NanoKontrol2,
}

/// Lamps that are only off, on (1) or blinking (2).
const LAMP_CLIPS: Lights = Lights {
    off: 0,
    loaded: 1,
    on: 2,
};
const LAMP: Lights = Lights {
    off: 0,
    loaded: 1,
    on: 1,
};
/// A pad of colours that says something can be stopped: red.
const RGB_STOP: Lights = Lights {
    off: 0,
    loaded: 5,
    on: 5,
};

/// The preset being written.
struct Sheet(Vec<FileMapping>);

impl Sheet {
    fn put(
        &mut self,
        kind: MidiKind,
        channel: u8,
        number: u8,
        target: Target,
        lights: Option<Lights>,
    ) {
        let mode = if target.class() == crate::vj_mapping::Class::Switch {
            ButtonMode::Toggle
        } else {
            ButtonMode::Trigger
        };
        let follow = if kind_of(&target) == Kind::Plain {
            Follow::Id
        } else {
            Follow::Position
        };
        self.0.push(FileMapping {
            source: Source::Midi {
                port: None,
                channel,
                kind,
                number,
            },
            target,
            ids: None,
            follow,
            min: 0.0,
            max: 1.0,
            invert: false,
            mode,
            lights,
        });
    }

    /// Eight controls of one kind, the `n`th of them on the channel and number `at` says.
    fn eight(
        &mut self,
        kind: MidiKind,
        lights: Option<Lights>,
        at: impl Fn(u8) -> (u8, u8),
        target: impl Fn(u8) -> Target,
    ) {
        for n in 0..8 {
            let (channel, number) = at(n);
            self.put(kind, channel, number, target(n), lights);
        }
    }

    /// Pads of `rows` layers by eight columns, `at` the channel and note of a row (from the bottom) and a column.
    fn clips(&mut self, rows: u8, lights: Lights, at: impl Fn(u8, u8) -> (u8, u8)) {
        for row in 0..rows {
            self.eight(
                Note,
                Some(lights),
                |column| at(row, column),
                |column| Target::ClipLaunch {
                    clip: format!("{row}/{}", shown(column)),
                },
            );
        }
    }

    /// The controls the two APC40s share.
    fn apc40(&mut self, stops: Lights, nudge_down: u8, nudge_up: u8) {
        self.eight(Note, Some(LAMP_CLIPS), |n| (n + 1, 52), column);
        self.eight(
            Note,
            Some(LAMP),
            |n| (n + 1, 50),
            |n| Target::LayerBypass {
                layer: n.to_string(),
            },
        );
        self.eight(
            Note,
            Some(LAMP),
            |n| (n + 1, 49),
            |n| Target::LayerSolo {
                layer: n.to_string(),
            },
        );
        self.eight(Cc, None, |n| (n + 1, 7), master);
        self.eight(Cc, None, |n| (1, 48 + n), knob);
        for row in 0..5 {
            self.put(Note, 1, 86 - row, stop(row), Some(stops));
        }
        for (kind, number, target) in [
            (Cc, 14, Target::CompositionMaster),
            (Cc, 15, Target::Crossfader),
            (Note, 81, Target::StopAll),
            (Note, 99, Target::BpmTap),
            (Note, nudge_down, Target::BpmNudgeDown),
            (Note, nudge_up, Target::BpmNudgeUp),
            (Note, 96, Target::DeckNext),
            (Note, 97, Target::DeckPrev),
        ] {
            self.put(kind, 1, number, target, None);
        }
    }

    /// The faders of the two APC minis.
    fn mini_faders(&mut self) {
        self.eight(Cc, None, |n| (1, 48 + n), master);
        self.put(Cc, 1, 56, Target::CompositionMaster, None);
    }
}

/// Column `n` of the deck that is shown.
fn shown(n: u8) -> String {
    format!("{SHOWN}.{n}")
}

fn column(n: u8) -> Target {
    Target::ColumnLaunch { column: shown(n) }
}

fn master(n: u8) -> Target {
    Target::LayerMaster {
        layer: n.to_string(),
    }
}

fn stop(n: u8) -> Target {
    Target::LayerStop {
        layer: n.to_string(),
    }
}

fn knob(n: u8) -> Target {
    Target::Dashboard {
        knob: usize::from(n),
    }
}

impl Controller {
    pub const ALL: [Self; 6] = [
        Self::ApcMini,
        Self::ApcMiniMk2,
        Self::Apc40,
        Self::Apc40Mk2,
        Self::Launchpad,
        Self::NanoKontrol2,
    ];

    /// The name of the hardware, as its maker writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::ApcMini => "Akai APC mini",
            Self::ApcMiniMk2 => "Akai APC mini mk2",
            Self::Apc40 => "Akai APC40",
            Self::Apc40Mk2 => "Akai APC40 mkII",
            Self::Launchpad => "Launchpad Mini MK3 / X",
            Self::NanoKontrol2 => "Korg nanoKONTROL2",
        }
    }

    /// The preset. What this show has no place for waits on its slot instead of being skipped.
    pub fn map_file(self) -> MapFile {
        let mut sheet = Sheet(Vec::new());
        match self {
            Self::ApcMini => {
                sheet.clips(8, Lights::APC, |row, column| (1, row * 8 + column));
                sheet.eight(Note, Some(LAMP_CLIPS), |n| (1, 64 + n), column);
                sheet.eight(Note, Some(LAMP), |n| (1, 89 - n), stop);
                sheet.mini_faders();
            }
            Self::ApcMiniMk2 => {
                sheet.clips(8, Lights::RGB, |row, column| (1, row * 8 + column));
                sheet.eight(Note, Some(LAMP_CLIPS), |n| (1, 100 + n), column);
                sheet.eight(Note, Some(LAMP), |n| (1, 119 - n), stop);
                sheet.mini_faders();
            }
            Self::Apc40 => {
                // A channel for each column, and a note for each row from the top.
                sheet.clips(5, Lights::APC, |row, column| (column + 1, 57 - row));
                sheet.apc40(LAMP, 101, 100);
            }
            Self::Apc40Mk2 => {
                sheet.clips(5, Lights::RGB, |row, column| (1, row * 8 + column));
                sheet.apc40(RGB_STOP, 100, 101);
            }
            Self::Launchpad => {
                sheet.clips(8, Lights::RGB, |row, column| {
                    (1, (row + 1) * 10 + column + 1)
                });
                sheet.eight(Cc, Some(Lights::RGB), |n| (1, 91 + n), column);
                sheet.eight(Cc, Some(RGB_STOP), |n| (1, (n + 1) * 10 + 9), stop);
            }
            Self::NanoKontrol2 => {
                sheet.eight(Cc, None, |n| (1, n), master);
                sheet.eight(Cc, None, |n| (1, 16 + n), knob);
                sheet.eight(
                    Cc,
                    None,
                    |n| (1, 32 + n),
                    |n| Target::LayerSolo {
                        layer: n.to_string(),
                    },
                );
                sheet.eight(
                    Cc,
                    None,
                    |n| (1, 48 + n),
                    |n| Target::LayerBypass {
                        layer: n.to_string(),
                    },
                );
                sheet.eight(Cc, None, |n| (1, 64 + n), stop);
                for (number, target) in [
                    (41, Target::BpmPause),
                    (42, Target::StopAll),
                    (45, Target::Blackout),
                    (46, Target::BpmTap),
                    (58, Target::DeckPrev),
                    (59, Target::DeckNext),
                    (60, Target::BpmResync),
                ] {
                    sheet.put(Cc, 1, number, target, None);
                }
            }
        }
        MapFile {
            format: FORMAT.into(),
            version: VERSION,
            mappings: sheet.0,
            dashboard: Vec::new(),
            park: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vj::VjOp;
    use crate::vj_mapfile::support::*;
    use std::collections::HashSet;

    #[test]
    fn a_preset_should_use_each_control_and_target_once_and_fit_any_show() {
        for controller in Controller::ALL {
            let file = controller.map_file();
            let sources: HashSet<_> = file.mappings.iter().map(|m| &m.source).collect();
            let targets: HashSet<_> = file.mappings.iter().map(|m| &m.target).collect();
            assert_eq!(sources.len(), file.mappings.len(), "{controller:?}");
            assert_eq!(targets.len(), file.mappings.len(), "{controller:?}");

            let mut show = show("a");
            let report = import(&mut show.vj, &file, &ImportChoice::default(), ids());
            assert_eq!(report.imported, file.mappings.len(), "{controller:?}");
            assert_eq!(report.skipped, 0);
            show.validate().unwrap();
        }
    }

    #[test]
    fn the_pads_should_wait_for_clips_and_follow_the_deck_shown() {
        let mut project = show("a");
        let file = Controller::ApcMini.map_file();
        import(&mut project.vj, &file, &ImportChoice::default(), ids());
        let columns = |project: &crate::Project| {
            project
                .vj
                .mappings
                .iter()
                .find(|m| m.place == Some(column(0)))
                .unwrap()
                .target
                .clone()
        };
        let first = project.vj.decks[0].columns[0].id.clone();
        assert_eq!(columns(&project), Target::ColumnLaunch { column: first });

        apply(&mut project, VjOp::AddDeck);
        let deck = project.vj.decks[1].clone();
        apply(
            &mut project,
            VjOp::SelectDeck {
                deck: deck.id.clone(),
            },
        );
        assert_eq!(
            columns(&project),
            Target::ColumnLaunch {
                column: deck.columns[0].id.clone()
            }
        );

        // The pad of an empty slot launches the clip that fills it.
        let layer = project.vj.layers[1].id.clone();
        let pad = |project: &crate::Project| {
            let source = Target::ClipLaunch {
                clip: format!("1/{}", shown(2)),
            };
            let pad = project.vj.mappings.iter();
            let pad = pad.clone().find(|m| m.place.as_ref() == Some(&source));
            pad.map(|m| (m.parked, m.target.clone())).unwrap()
        };
        assert!(pad(&project).0);
        let mut clip = crate::vj::new_clip("new".into(), "v".into(), None);
        clip.column = Some(deck.columns[2].id.clone());
        let at = project.vj.layers.iter().position(|l| l.id == layer);
        project.vj.layers[at.unwrap()].clips.push(clip);
        crate::vj_mapping::rebind(&mut project.vj);
        assert_eq!(
            pad(&project),
            (false, Target::ClipLaunch { clip: "new".into() })
        );
    }

    #[test]
    fn a_second_preset_should_ask_about_what_it_overwrites_and_leave_no_leftovers() {
        let mut project = show("a");
        let choice = ImportChoice::default();
        let mini = Controller::ApcMini.map_file();
        import(&mut project.vj, &mini, &choice, ids());
        // The same controller again changes nothing but the ids.
        let mut next = 1000;
        let mut more = || {
            next += 1;
            format!("m{next}")
        };
        import(&mut project.vj, &mini, &choice, &mut more);
        assert_eq!(project.vj.mappings.len(), mini.mappings.len());

        let nano = Controller::NanoKontrol2.map_file();
        assert!(!plan(&project.vj, &nano).conflicts.is_empty());
        import(&mut project.vj, &nano, &choice, &mut more);
        project.validate().unwrap();
        let places: Vec<_> = project
            .vj
            .mappings
            .iter()
            .filter_map(|m| m.place.as_ref())
            .collect();
        let unique: HashSet<_> = places.iter().collect();
        assert_eq!(unique.len(), places.len());
    }
}
