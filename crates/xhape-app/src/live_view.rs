//! The view model of the Live screen (plan item C5): the rows of the cue list, the panels above it (standby,
//! playing, notes) and the search, worked out from the cues and the state the engine derives
//! (`xhape_engine::cues`). Nothing in this module knows Slint; words are asked of a `say` that the window
//! answers from `src/i18n`, so the screen only draws what it gets.

use xhape_engine::cue_search;
use xhape_engine::cues::{Cue, CueKind, CueStatus, LiveMark, LiveState};

use crate::timeline_view::lanes::hex;

/// How long the lock and the panic are held before they act: long enough that it cannot happen by accident.
pub const HOLD_MS: u32 = 700;

/// What to call a cue: its own name, what a MIDI or OSC cue sends with its notation, or its kind when it has none.
pub fn cue_name(cue: &Cue, say: &dyn Fn(&str) -> String) -> String {
    if let Some(action) = cue.action {
        let word = say(&format!("live.action.{}", action.key()));
        return match &cue.detail {
            Some(detail) => format!("{word} · {detail}"),
            None => word,
        };
    }
    if cue.name.trim().is_empty() {
        say(&format!("live.kind.{}", cue.kind.key()))
    } else {
        cue.name.clone()
    }
}

/// The state of a cue as `src/i18n` names it (`live.status.<key>`).
pub fn status_key(status: CueStatus) -> &'static str {
    match status {
        CueStatus::Pending => "pending",
        CueStatus::Next => "next",
        CueStatus::Running => "running",
        CueStatus::Done => "done",
        CueStatus::Muted => "muted",
    }
}

/// One row of the cue list. The glue writes only the rows that differ from the ones it drew last.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The id of the clip or note, which names a voice order too.
    pub id: String,
    pub number: u32,
    pub status: CueStatus,
    /// The word of the state, in the user's language.
    pub state: String,
    pub kind: CueKind,
    pub name: String,
    pub track: String,
    pub time: String,
    /// The length of a clip, or a dash.
    pub length: String,
    /// How far a running clip has played, 0 to 1.
    pub progress: f32,
    pub color: Option<[u8; 3]>,
    /// What follows the name of a voice order: its state; empty for any other cue. The window fills it in.
    pub voice: String,
}

/// The rows of the list, with the status and progress `state` says (all pending when it says nothing yet).
pub fn rows(cues: &[Cue], state: Option<&LiveState>, say: &dyn Fn(&str) -> String) -> Vec<Row> {
    cues.iter()
        .enumerate()
        .map(|(index, cue)| {
            let status = state
                .and_then(|state| state.statuses.get(index))
                .copied()
                .unwrap_or(CueStatus::Pending);
            let progress = state
                .and_then(|state| state.running.iter().find(|run| run.cue_id == cue.id))
                .map_or(0.0, |run| run.progress);
            Row {
                id: cue.id.clone(),
                number: cue.number,
                status,
                state: say(&format!("live.status.{}", status_key(status))),
                kind: cue.kind,
                name: cue_name(cue, say),
                track: cue.track_name.clone(),
                time: cue.timecode.clone(),
                length: cue.duration.clone().unwrap_or_else(|| "—".into()),
                progress,
                color: cue.color.as_deref().and_then(hex),
                voice: String::new(),
            }
        })
        .collect()
}

/// The row the list keeps in view: the cue on standby, or else the last one done.
pub fn follow(state: Option<&LiveState>) -> Option<usize> {
    let statuses = &state?.statuses;
    statuses
        .iter()
        .position(|status| *status == CueStatus::Next)
        .or_else(|| {
            statuses
                .iter()
                .rposition(|status| *status == CueStatus::Done)
        })
}

/// The cue on standby and the time left until it.
#[derive(Debug, Clone, PartialEq)]
pub struct Standby {
    pub number: u32,
    pub name: String,
    pub track: String,
    pub time: String,
    pub countdown: String,
    pub color: Option<[u8; 3]>,
}

/// A clip that sounds now.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    pub number: u32,
    pub name: String,
    pub remaining: String,
    pub progress: f32,
    pub color: Option<[u8; 3]>,
}

/// A note on show now.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub number: u32,
    pub text: String,
    /// The time left of a note that has a length, as a `live.notes.left` value.
    pub remaining: Option<String>,
    pub color: Option<[u8; 3]>,
}

/// What the panels above the list say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panels {
    pub standby: Option<Standby>,
    /// The show has no cue left to come.
    pub ended: bool,
    pub playing: Vec<Playing>,
    /// The cue the show is at, when nothing plays: its number and name.
    pub last: Option<(u32, String)>,
    pub notes: Vec<Note>,
}

pub fn panels(cues: &[Cue], state: Option<&LiveState>, say: &dyn Fn(&str) -> String) -> Panels {
    let Some(state) = state else {
        return Panels::default();
    };
    let find = |id: &str| cues.iter().find(|cue| cue.id == id);
    let color = |cue: &Cue| cue.color.as_deref().and_then(hex);
    Panels {
        standby: state.next.as_ref().and_then(|next| {
            let cue = find(&next.cue_id)?;
            Some(Standby {
                number: cue.number,
                name: cue_name(cue, say),
                track: cue.track_name.clone(),
                time: cue.timecode.clone(),
                countdown: next.text.clone(),
                color: color(cue),
            })
        }),
        ended: state.next.is_none() && !cues.is_empty(),
        playing: state
            .running
            .iter()
            .filter_map(|run| {
                let cue = find(&run.cue_id)?;
                Some(Playing {
                    number: cue.number,
                    name: cue_name(cue, say),
                    remaining: run.remaining.clone(),
                    progress: run.progress,
                    color: color(cue),
                })
            })
            .collect(),
        last: state
            .current
            .as_deref()
            .and_then(find)
            .map(|cue| (cue.number, cue_name(cue, say))),
        notes: state
            .notes
            .iter()
            .map(|note| {
                let cue = find(&note.cue_id);
                Note {
                    number: cue.map_or(0, |cue| cue.number),
                    text: note.text.clone(),
                    remaining: note.remaining.clone(),
                    color: cue.and_then(color),
                }
            })
            .collect(),
    }
}

/// What the map of the show says beside its bar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Whereabouts {
    /// The regions the show is in, the one around first, or the last marker it passed.
    pub now: String,
    /// The time left of the region.
    pub left: String,
    pub next: String,
    pub countdown: String,
    /// The playhead on the bar, from 0 to 1.
    pub at: f32,
    /// The mark the show is in, or the marker it passed last.
    pub current: Option<usize>,
}

pub fn whereabouts(marks: &[LiveMark], state: Option<&LiveState>) -> Whereabouts {
    let Some(place) = state.and_then(|state| state.place.as_ref()) else {
        return Whereabouts::default();
    };
    let name = |index: &usize| marks.get(*index).map_or("", |mark| mark.name.as_str());
    let regions: Vec<&str> = place.regions.iter().map(name).collect();
    let (next, countdown) = place
        .next
        .as_ref()
        .map_or_else(Default::default, |(index, time)| {
            (name(index).to_owned(), time.clone())
        });
    Whereabouts {
        now: if regions.is_empty() {
            place.marker.as_ref().map_or("", name).to_owned()
        } else {
            regions.join(" · ")
        },
        left: place.remaining.clone().unwrap_or_default(),
        next,
        countdown,
        at: place.at,
        current: place.regions.last().copied().or(place.marker),
    }
}

/// A key of the search box that does something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKey {
    Up,
    Down,
    Enter,
    Escape,
}

/// A cue the search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub number: u32,
    pub name: String,
    pub time: String,
}

/// What was typed to find a cue, the cues it matched (best first, as `cue_search` orders them) and the one
/// that Enter goes to.
#[derive(Debug, Default)]
pub struct Search {
    query: String,
    found: Vec<usize>,
    active: usize,
}

impl Search {
    /// Whether something is typed: the results show, even when they are none.
    pub fn typed(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    /// Sets what was typed and looks for it in `cues`; the first hit is the active one.
    pub fn set(&mut self, cues: &[Cue], query: &str) {
        self.query = query.to_owned();
        self.found = if self.typed() {
            cue_search::search(cues, query)
                .iter()
                .filter_map(|id| cues.iter().position(|cue| &cue.id == id))
                .collect()
        } else {
            Vec::new()
        };
        self.active = 0;
    }

    pub fn hits(&self, cues: &[Cue], say: &dyn Fn(&str) -> String) -> Vec<Hit> {
        self.found
            .iter()
            .filter_map(|index| cues.get(*index))
            .map(|cue| Hit {
                number: cue.number,
                name: cue_name(cue, say),
                time: cue.timecode.clone(),
            })
            .collect()
    }

    /// Points at the hit `index` (the pointer is over it).
    pub fn point(&mut self, index: usize) {
        if index < self.found.len() {
            self.active = index;
        }
    }

    /// The frame of the hit `index`, and the search empties: going to a cue ends it.
    pub fn go(&mut self, cues: &[Cue], index: usize) -> Option<u64> {
        let frame = cues.get(*self.found.get(index)?)?.frame;
        self.set(cues, "");
        Some(frame)
    }

    /// What a key does: moves the active hit, goes to it (the frame to seek to) or empties the search.
    /// `Some` is whether the key was taken; the frame is only for Enter.
    pub fn key(&mut self, cues: &[Cue], key: SearchKey) -> (bool, Option<u64>) {
        match key {
            SearchKey::Up | SearchKey::Down => {
                let last = self.found.len().saturating_sub(1);
                self.active = if key == SearchKey::Down {
                    (self.active + 1).min(last)
                } else {
                    self.active.saturating_sub(1)
                };
                (true, None)
            }
            SearchKey::Enter => (true, self.go(cues, self.active)),
            SearchKey::Escape if self.typed() => {
                self.set(cues, "");
                (true, None)
            }
            SearchKey::Escape => (false, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_engine::cues::{Countdown, CueAction, NoteNow, RunningCue};

    fn cue(number: u32, name: &str) -> Cue {
        let mut cue = Cue::default();
        cue.id = format!("c{number}");
        cue.number = number;
        cue.name = name.into();
        cue.track_name = "Tape".into();
        cue.frame = u64::from(number) * 100;
        cue.timecode = format!("00:00:0{number}:00");
        cue
    }

    fn say(key: &str) -> String {
        format!("<{key}>")
    }

    #[test]
    fn the_map_should_name_the_regions_or_else_the_marker_passed() {
        let mark = |name: &str| LiveMark {
            name: name.into(),
            ..LiveMark::default()
        };
        let marks = [mark("Song"), mark("Chorus"), mark("Bows")];
        let mut now = state(&[]);
        let place = |regions, next| {
            Some(xhape_engine::cues::Place {
                regions,
                marker: Some(2),
                next,
                ..Default::default()
            })
        };
        assert_eq!(whereabouts(&marks, Some(&now)), Whereabouts::default());
        now.place = place(vec![0, 1], Some((2, "00:05".into())));
        let said = whereabouts(&marks, Some(&now));
        assert_eq!((&*said.now, &*said.next), ("Song · Chorus", "Bows"));
        assert_eq!((&*said.countdown, said.current), ("00:05", Some(1)));
        now.place = place(vec![], None);
        let said = whereabouts(&marks, Some(&now));
        assert_eq!((&*said.now, said.current), ("Bows", Some(2)));
    }

    fn state(statuses: &[CueStatus]) -> LiveState {
        LiveState {
            statuses: statuses.to_vec(),
            current: None,
            next: None,
            running: Vec::new(),
            notes: Vec::new(),
            place: None,
        }
    }

    #[test]
    fn a_cue_should_be_named_by_its_name_its_action_or_its_kind() {
        let mut c = cue(1, "Intro");
        assert_eq!(cue_name(&c, &say), "Intro");
        c.name = "  ".into();
        assert_eq!(cue_name(&c, &say), "<live.kind.audio>");
        c.action = Some(CueAction::NoteOn);
        assert_eq!(cue_name(&c, &say), "<live.action.noteOn>");
        c.detail = Some("C4 · ch 1".into());
        assert_eq!(cue_name(&c, &say), "<live.action.noteOn> · C4 · ch 1");
    }

    #[test]
    fn the_rows_should_carry_the_state_and_the_progress_of_each_cue() {
        let cues = [cue(1, "A"), cue(2, "B"), cue(3, "C")];
        let mut s = state(&[CueStatus::Done, CueStatus::Running, CueStatus::Next]);
        s.running.push(RunningCue {
            cue_id: "c2".into(),
            elapsed: "0".into(),
            remaining: "1".into(),
            progress: 0.5,
        });
        let rows = rows(&cues, Some(&s), &say);
        assert_eq!(rows[1].status, CueStatus::Running);
        assert_eq!(rows[1].progress, 0.5);
        assert_eq!(rows[0].progress, 0.0);
        assert_eq!(rows[2].state, "<live.status.next>");
        assert_eq!(rows[0].length, "—");
        // Before the engine says anything, everything is still to come.
        assert!(
            super::rows(&cues, None, &say)
                .iter()
                .all(|row| row.status == CueStatus::Pending)
        );
    }

    #[test]
    fn the_list_should_follow_the_standby_cue_or_the_last_one_done() {
        use CueStatus::*;
        assert_eq!(follow(Some(&state(&[Done, Next, Pending]))), Some(1));
        assert_eq!(follow(Some(&state(&[Done, Done, Muted]))), Some(1));
        assert_eq!(follow(Some(&state(&[Pending, Pending]))), None);
        assert_eq!(follow(None), None);
    }

    #[test]
    fn the_panels_should_say_the_standby_the_playing_and_the_notes() {
        let cues = [cue(1, "A"), cue(2, "B")];
        let mut s = state(&[CueStatus::Running, CueStatus::Next]);
        s.current = Some("c1".into());
        s.next = Some(Countdown {
            cue_id: "c2".into(),
            remaining: 100,
            text: "00:00:04:00".into(),
        });
        s.running.push(RunningCue {
            cue_id: "c1".into(),
            elapsed: "00:00:01:00".into(),
            remaining: "00:00:02:00".into(),
            progress: 0.25,
        });
        s.notes.push(NoteNow {
            cue_id: "c2".into(),
            text: "Smoke".into(),
            remaining: Some("00:00:03:00".into()),
        });
        let p = panels(&cues, Some(&s), &say);
        let standby = p.standby.unwrap();
        assert_eq!(
            (standby.number, standby.countdown.as_str()),
            (2, "00:00:04:00")
        );
        assert!(!p.ended);
        assert_eq!(p.playing[0].remaining, "00:00:02:00");
        assert_eq!(p.last, Some((1, "A".into())));
        assert_eq!(p.notes[0].number, 2);

        s.next = None;
        assert!(panels(&cues, Some(&s), &say).ended);
        assert!(panels(&[], Some(&s), &say).standby.is_none());
        assert_eq!(panels(&cues, None, &say), Panels::default());
    }

    #[test]
    fn the_search_should_list_the_hits_and_go_to_the_one_enter_picks() {
        let cues = [cue(1, "Intro"), cue(2, "Finale"), cue(3, "Finale reprise")];
        let mut search = Search::default();
        search.set(&cues, "finale");
        assert!(search.typed());
        assert_eq!(search.hits(&cues, &say).len(), 2);
        assert_eq!(search.key(&cues, SearchKey::Down), (true, None));
        assert_eq!(search.active(), 1);
        // Past the last hit it stays on it; past the first it stays too.
        search.key(&cues, SearchKey::Down);
        assert_eq!(search.active(), 1);
        search.key(&cues, SearchKey::Up);
        search.key(&cues, SearchKey::Up);
        assert_eq!(search.active(), 0);
        search.key(&cues, SearchKey::Down);
        // Enter goes to the cue and empties the search.
        assert_eq!(search.key(&cues, SearchKey::Enter), (true, Some(300)));
        assert!(!search.typed());
        // Escape is taken only while something is typed.
        assert_eq!(search.key(&cues, SearchKey::Escape), (false, None));
        search.set(&cues, "intro");
        assert_eq!(search.key(&cues, SearchKey::Escape), (true, None));
        assert!(!search.typed());
        // A number puts that cue first; a query that matches nothing has no hit to go to.
        search.set(&cues, "3");
        assert_eq!(search.hits(&cues, &say)[0].number, 3);
        search.set(&cues, "zzz");
        assert!(search.typed() && search.hits(&cues, &say).is_empty());
        assert_eq!(search.key(&cues, SearchKey::Enter), (true, None));
    }

    #[test]
    fn a_hit_the_pointer_is_over_should_become_the_active_one() {
        let cues = [cue(1, "Ab"), cue(2, "Ab")];
        let mut search = Search::default();
        search.set(&cues, "ab");
        search.point(1);
        assert_eq!(search.active(), 1);
        search.point(9);
        assert_eq!(search.active(), 1);
        assert_eq!(search.go(&cues, 1), Some(200));
    }
}
