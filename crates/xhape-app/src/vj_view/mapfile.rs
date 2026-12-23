//! The `.xhapemap` files of the VJ screen (plan item V7b): the question an import asks when it would overwrite
//! mappings the show has, and the choice it comes to. The backend reads the file, finds the conflicts and applies the
//! choice (`App::vj_mappings_import_preview`, `vj_mappings_import`); this says what each conflict is and keeps which
//! the user chose to leave as they are.

use std::collections::BTreeSet;

use xhape_project::VideoAsset;
use xhape_project::vj::Vj;
use xhape_project::vj_mapfile::{ImportChoice, ImportPlan};

use super::inspector::{Word, target_word};
use super::map::source_label;
use crate::session::MapSource;

/// What a file of mappings is saved as.
pub const EXTENSION: &str = "xhapemap";

/// The name a file of mappings is offered for saving as.
pub fn file_name(show: &str) -> String {
    format!("{show}.{EXTENSION}")
}

/// One line of the question: what drives, what it drove and what it would drive, and the answer so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub source: Word,
    pub existing: Word,
    pub incoming: Word,
    /// The mapping of the show is left as it is.
    pub keep: bool,
}

/// An import that waits for the user to decide about the mappings it would overwrite.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub from: MapSource,
    pub plan: ImportPlan,
    /// The conflicts left as they are, by their place in the file.
    keep: BTreeSet<usize>,
}

impl Pending {
    pub fn new(from: MapSource, plan: ImportPlan) -> Self {
        Self {
            from,
            plan,
            keep: BTreeSet::new(),
        }
    }

    /// Whether nothing clashes, so the file can be read at once.
    pub fn is_clear(&self) -> bool {
        self.plan.conflicts.is_empty()
    }

    /// The conflicts, as the question lists them.
    pub fn lines(&self, vj: &Vj, videos: &[VideoAsset]) -> Vec<Line> {
        self.plan
            .conflicts
            .iter()
            .map(|conflict| Line {
                source: source_label(&conflict.source),
                existing: target_word(vj, videos, &conflict.existing),
                incoming: target_word(vj, videos, &conflict.incoming),
                keep: self.keep.contains(&conflict.index),
            })
            .collect()
    }

    /// Leaves the conflict at `at` (its place in the list) as it is, or overwrites it.
    pub fn set(&mut self, at: usize, keep: bool) {
        let Some(conflict) = self.plan.conflicts.get(at) else {
            return;
        };
        if keep {
            self.keep.insert(conflict.index);
        } else {
            self.keep.remove(&conflict.index);
        }
    }

    /// The file takes the place of every mapping of the show.
    pub fn replace_all(&self) -> ImportChoice {
        ImportChoice {
            wipe: true,
            keep: Vec::new(),
        }
    }

    /// Every clash is left as the show has it.
    pub fn keep_existing(&self) -> ImportChoice {
        ImportChoice {
            wipe: false,
            keep: self.plan.conflicts.iter().map(|c| c.index).collect(),
        }
    }

    /// What was chosen conflict by conflict.
    pub fn choice(&self) -> ImportChoice {
        ImportChoice {
            wipe: false,
            keep: self.keep.iter().copied().collect(),
        }
    }

    /// The words of the key that goes with what was chosen: all overwritten, or some kept.
    pub fn go_key(&self) -> &'static str {
        if self.keep.is_empty() {
            "vj.mapfile.overwriteAll"
        } else {
            "vj.mapfile.apply"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::vj_mapfile::Conflict;
    use xhape_project::vj_mapping::{Source, Target};

    fn pending() -> Pending {
        let conflict = |index, number| Conflict {
            index,
            source: Source::Midi {
                port: None,
                channel: 1,
                kind: xhape_project::vj_mapping::MidiKind::Cc,
                number,
            },
            existing: Target::StopAll,
            incoming: Target::Blackout,
        };
        Pending::new(
            MapSource::File("/a.xhapemap".into()),
            ImportPlan {
                taken: 3,
                skipped: 1,
                conflicts: vec![conflict(2, 7), conflict(5, 8)],
            },
        )
    }

    #[test]
    fn the_files_should_be_named_for_the_show() {
        assert_eq!(file_name("Club night"), "Club night.xhapemap");
    }

    #[test]
    fn a_file_without_clashes_should_be_read_at_once() {
        let clear = Pending::new(MapSource::File("/a".into()), ImportPlan::default());
        assert!(clear.is_clear());
        assert!(!pending().is_clear());
    }

    #[test]
    fn the_choices_should_name_the_conflicts_by_their_place_in_the_file() {
        let mut ask = pending();
        assert_eq!(ask.go_key(), "vj.mapfile.overwriteAll");
        assert_eq!(ask.choice(), ImportChoice::default());
        ask.set(1, true);
        assert_eq!(ask.choice().keep, vec![5]);
        assert_eq!(ask.go_key(), "vj.mapfile.apply");
        ask.set(1, false);
        ask.set(9, true);
        assert!(ask.choice().keep.is_empty());
        assert_eq!(ask.keep_existing().keep, vec![2, 5]);
        assert!(!ask.keep_existing().wipe);
        assert!(ask.replace_all().wipe && ask.replace_all().keep.is_empty());
    }

    #[test]
    fn the_lines_should_say_what_clashes_and_what_was_chosen() {
        let vj = Vj::default();
        let mut ask = pending();
        ask.set(0, true);
        let lines = ask.lines(&vj, &[]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].source, source_label(&ask.plan.conflicts[0].source));
        assert_eq!(lines[0].existing, Word::key("vj.map.target.stopAll"));
        assert_eq!(lines[0].incoming, Word::key("vj.map.target.blackout"));
        assert!(lines[0].keep && !lines[1].keep);
    }
}
