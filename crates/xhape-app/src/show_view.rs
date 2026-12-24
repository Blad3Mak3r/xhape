//! The view model of the prepared show on the Live screen (plan item C5b): the head with GO, the notes of the
//! entry and the running order, worked out from the [`ShowState`] the engine reports. Nothing here knows Slint;
//! words are asked of a `say` that the window answers from `src/i18n`, so the screen only draws what it gets.

use std::collections::HashMap;

use xhape_engine::preflight::{Area, Issue, IssueCode, Report};
use xhape_engine::show::{GoAction, ShowStatus};
use xhape_engine::transport::TransportState;
use xhape_project::operator::VoiceStatus;
use xhape_project::show::{
    EntryOverview, EntryProgress, SetlistEntry, SetlistOverview, Transition,
};
use xhape_project::{Project, ShowEdit};

use crate::App;
use crate::show::ShowState;

/// A stopped setlist still owns the outputs until the operator leaves it.
pub fn view_lock_reason(locked: bool, prepared: bool, playing: bool) -> Option<&'static str> {
    if locked {
        Some("live.lock.blocked")
    } else if prepared {
        Some("show.leaveToEdit")
    } else if playing {
        Some("view.lockedPlaying")
    } else {
        None
    }
}

/// The words of a prepared show: a plain one, and one with a value.
pub struct Say<'a> {
    pub plain: &'a dyn Fn(&str) -> String,
    pub with: &'a dyn Fn(&str, &str) -> String,
}

/// The fixed head of the prepared show: the current entry, its state, GO and what follows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    pub name: String,
    pub status: String,
    /// "Turn 2" while a loop runs, else empty.
    pub turn: String,
    /// The word of a loop exit that waits for the end of the turn, else empty.
    pub devamp: String,
    pub next: String,
    pub duration: String,
    /// The label of GO.
    pub go: String,
    pub go_enabled: bool,
    pub cancel_devamp: bool,
    /// The show waits for GO: the status is drawn in the warning tone.
    pub waiting: bool,
    /// The show cannot go on until the outputs are checked: the status is drawn in the warning tone.
    pub blocked: bool,
    /// What went wrong without stopping the show, else empty.
    pub warning: String,
}

/// One entry of the running order.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderRow {
    pub id: String,
    pub number: usize,
    pub name: String,
    /// What follows the name: the status and the source timeline of an entry that matters now, else the source.
    pub detail: String,
    /// 0 current, 1 next, 2 done, 3 upcoming, 4 omitted.
    pub status: i32,
    /// A click prepares the entry: the transport is stopped and the entry is not omitted.
    pub enabled: bool,
}

/// Everything the prepared show draws besides the cues.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Panel {
    pub setlist: String,
    pub entry_id: String,
    pub timeline_id: String,
    pub header: Header,
    pub notes: String,
    pub order: Vec<OrderRow>,
    /// The caption over the running order: asks to stop the transport while it plays.
    pub caption: String,
    /// Leaving the show needs the transport stopped.
    pub stopped: bool,
    /// The show is under way (not ready, not completed): the setlists cannot be edited.
    pub running: bool,
}

fn status_key(status: ShowStatus) -> &'static str {
    match status {
        ShowStatus::Ready => "ready",
        ShowStatus::Playing => "playing",
        ShowStatus::Paused => "paused",
        ShowStatus::Waiting => "waiting",
        ShowStatus::Devamping => "devamping",
        ShowStatus::Delay => "delay",
        ShowStatus::Completed => "completed",
        ShowStatus::Blocked => "blocked",
    }
}

fn go_key(go: GoAction) -> &'static str {
    match go {
        GoAction::Start => "start",
        GoAction::Resume => "resume",
        GoAction::Devamp => "devamp",
        GoAction::None => "none",
    }
}

fn progress_key(status: EntryProgress) -> &'static str {
    match status {
        EntryProgress::Current => "current",
        EntryProgress::Next => "next",
        EntryProgress::Done => "done",
        EntryProgress::Pending => "pending",
        EntryProgress::Omitted => "omitted",
    }
}

fn progress_number(status: EntryProgress) -> i32 {
    match status {
        EntryProgress::Current => 0,
        EntryProgress::Next => 1,
        EntryProgress::Done => 2,
        EntryProgress::Pending => 3,
        EntryProgress::Omitted => 4,
    }
}

/// What the prepared show draws, for the state the engine reported.
pub fn panel(state: &ShowState, say: &Say) -> Panel {
    let stopped = state.position.state == TransportState::Stopped;
    let tick = &state.tick;
    let header = Header {
        name: state.name.clone(),
        status: (say.plain)(&format!("show.status.{}", status_key(tick.status))),
        turn: if tick.turn > 0 {
            (say.with)("show.turn", &tick.turn.to_string())
        } else {
            String::new()
        },
        devamp: if tick.devamp_pending {
            (say.plain)("show.devampPending")
        } else {
            String::new()
        },
        next: state
            .next
            .clone()
            .unwrap_or_else(|| (say.plain)("show.endOfShow")),
        duration: state
            .duration_text
            .clone()
            .unwrap_or_else(|| (say.plain)("show.indeterminate")),
        go: (say.plain)(&format!("show.go.{}", go_key(tick.go))),
        go_enabled: tick.go != GoAction::None && !state.position.device_lost,
        cancel_devamp: tick.devamp_pending,
        waiting: tick.status == ShowStatus::Waiting,
        blocked: tick.status == ShowStatus::Blocked,
        warning: if state.sends_failed {
            (say.plain)("show.sendsFailed")
        } else {
            String::new()
        },
    };
    let order = state
        .running_order
        .iter()
        .map(|item| {
            let flagged = matches!(
                item.status,
                EntryProgress::Current | EntryProgress::Next | EntryProgress::Omitted
            );
            let detail = match (&item.entry.source, flagged) {
                (Some(source), true) => format!(
                    "{} · {source}",
                    (say.plain)(&format!("show.entryStatus.{}", progress_key(item.status)))
                ),
                (None, true) => {
                    (say.plain)(&format!("show.entryStatus.{}", progress_key(item.status)))
                }
                (Some(source), false) => source.clone(),
                (None, false) => String::new(),
            };
            OrderRow {
                id: item.entry.id.clone(),
                number: item.entry.number,
                name: item.entry.name.clone(),
                detail,
                status: progress_number(item.status),
                enabled: stopped && !item.entry.omitted,
            }
        })
        .collect();
    Panel {
        setlist: state.setlist_name.clone(),
        entry_id: state.entry_id.clone(),
        timeline_id: state.timeline_id.clone(),
        header,
        notes: state.notes.clone(),
        order,
        caption: if stopped {
            String::new()
        } else {
            (say.plain)("show.stopToPrepare")
        },
        stopped,
        running: !matches!(tick.status, ShowStatus::Ready | ShowStatus::Completed),
    }
}

/// The state of the voice orders of a show and whether the operator's output is set: what Live adds after the
/// name of a voice order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voices {
    /// By order id: its state and whether it would start before the origin of the timeline.
    pub orders: HashMap<String, (VoiceStatus, bool)>,
    pub route: bool,
}

impl App {
    /// The voices of the orders of `project`; empty when it has none.
    pub fn live_voices(&self, project: &Project) -> Voices {
        let has_orders = project.timelines.iter().any(|timeline| {
            timeline
                .tracks
                .iter()
                .any(|track| matches!(track.kind, xhape_project::TrackKind::Operator { .. }))
        });
        if !has_orders {
            return Voices::default();
        }
        Voices {
            orders: self
                .operator_views(project.clone())
                .unwrap_or_default()
                .into_iter()
                .map(|view| (view.id, (view.status, view.before_origin)))
                .collect(),
            route: self
                .preferences_get()
                .is_ok_and(|prefs| prefs.operator.is_some()),
        }
    }
}

/// What follows the name of a voice order: its state, and what is wrong with its position or its output.
/// `route_lost` is the output of the operator that failed while the show ran.
pub fn voice_note(
    voices: &Voices,
    order: &str,
    route_lost: bool,
    say: &dyn Fn(&str) -> String,
) -> String {
    let (status, before) = voices
        .orders
        .get(order)
        .copied()
        .unwrap_or((VoiceStatus::Ungenerated, false));
    let key = match status {
        VoiceStatus::Ungenerated => "ungenerated",
        VoiceStatus::Synced => "synced",
        VoiceStatus::Stale => "stale",
    };
    let mut note = say(&format!("voice.status.{key}"));
    if before {
        note = format!("{note} · {}", say("voice.positionInvalid"));
    }
    if !voices.route || route_lost {
        note = format!("{note} · {}", say("voice.routeMissing"));
    }
    note
}

/// One entry of a setlist as the dialog lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryLine {
    pub id: String,
    pub number: usize,
    pub name: String,
    /// The facts of the entry, each a short phrase: its timeline, what happens at its end, its waits and loops.
    pub summary: String,
    pub omitted: bool,
    pub has_notes: bool,
    pub move_up: Option<usize>,
    pub move_down: Option<usize>,
}

/// The lines of the setlist `sheet`; `project` says which entries carry notes.
pub fn entry_lines(project: &Project, sheet: &SetlistOverview, say: &Say) -> Vec<EntryLine> {
    let setlist = project.setlists.iter().find(|s| s.id == sheet.id);
    sheet
        .entries
        .iter()
        .map(|entry| EntryLine {
            id: entry.id.clone(),
            number: entry.number,
            name: entry.name.clone(),
            summary: summary(entry, say),
            omitted: entry.omitted,
            has_notes: setlist
                .and_then(|s| s.entries.iter().find(|e| e.id == entry.id))
                .is_some_and(|e| !e.notes.is_empty()),
            move_up: entry.move_up,
            move_down: entry.move_down,
        })
        .collect()
}

fn summary(entry: &EntryOverview, say: &Say) -> String {
    let mut parts = Vec::new();
    if let Some(source) = &entry.source {
        parts.push((say.with)("show.sourceSummary", source));
    }
    parts.push(match entry.transition {
        Transition::After { milliseconds } => {
            (say.with)("show.summary.afterExact", &milliseconds.to_string())
        }
        Transition::Wait => (say.plain)("show.summary.wait"),
        Transition::Continue => (say.plain)("show.summary.continue"),
    });
    for (count, key) in [
        (entry.manual_waits, "show.summary.manualWaits"),
        (entry.indefinite_loops, "show.summary.indefiniteLoops"),
        (entry.finite_loops, "show.summary.finiteLoops"),
    ] {
        if count > 0 {
            parts.push((say.with)(key, &count.to_string()));
        }
    }
    if entry.omitted {
        parts.push((say.plain)("show.omitted"));
    }
    parts.join(" · ")
}

/// A change of one field of an entry, as the dialog makes it.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryPatch {
    Name(String),
    Notes(String),
    Omitted(bool),
    /// 0 waits for GO, 1 continues, 2 continues after a wait.
    Transition(i32),
    /// The wait in milliseconds, as typed.
    Delay(String),
}

/// The entry with `patch` applied; `None` when it changes nothing (a delay that is no number, or the same value).
pub fn patched(entry: &SetlistEntry, patch: &EntryPatch) -> Option<SetlistEntry> {
    let mut next = entry.clone();
    match patch {
        EntryPatch::Name(name) => next.name = name.clone(),
        EntryPatch::Notes(notes) => next.notes = notes.clone(),
        EntryPatch::Omitted(omitted) => next.omitted = *omitted,
        EntryPatch::Transition(kind) => {
            next.transition = match kind {
                1 => Transition::Continue,
                2 => Transition::After { milliseconds: 1000 },
                _ => Transition::Wait,
            }
        }
        EntryPatch::Delay(text) => {
            let milliseconds = text.trim().parse().ok()?;
            next.transition = Transition::After { milliseconds };
        }
    }
    (next != *entry).then_some(next)
}

/// The number that stands for the transition of an entry in the dialog.
pub fn transition_number(transition: Transition) -> i32 {
    match transition {
        Transition::Wait => 0,
        Transition::Continue => 1,
        Transition::After { .. } => 2,
    }
}

/// What the operator did in the Manage setlists dialog.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// A new setlist with this name.
    NewList(String),
    RenameList(String),
    RemoveList,
    Patch(EntryPatch),
    /// Up (-1) or down (1) in the running order.
    Move(i32),
    RemoveEntry,
    /// An entry for the timeline with this id.
    AddEntry(String),
}

/// The edit that `call` makes of the setlist `setlist` and its entry `entry` (ids; an empty one is none).
pub fn plan(project: &Project, setlist: &str, entry: &str, call: Call) -> Option<ShowEdit> {
    let list = project.setlists.iter().find(|s| s.id == setlist);
    let current = list.and_then(|list| list.entries.iter().find(|e| e.id == entry));
    Some(match call {
        Call::NewList(name) => ShowEdit::AddSetlist { name },
        Call::RenameList(name) => ShowEdit::RenameSetlist {
            id: list?.id.clone(),
            name,
        },
        Call::RemoveList => ShowEdit::RemoveSetlist {
            id: list?.id.clone(),
        },
        Call::Patch(patch) => ShowEdit::SetEntry {
            setlist_id: list?.id.clone(),
            entry: patched(current?, &patch)?,
        },
        Call::Move(direction) => {
            let sheet = xhape_project::show::overview(project)
                .into_iter()
                .find(|s| s.id == setlist)?;
            let line = sheet.entries.iter().find(|e| e.id == entry)?;
            ShowEdit::MoveEntry {
                setlist_id: setlist.into(),
                id: entry.into(),
                to: if direction < 0 {
                    line.move_up
                } else {
                    line.move_down
                }?,
            }
        }
        Call::RemoveEntry => ShowEdit::RemoveEntry {
            setlist_id: list?.id.clone(),
            id: current?.id.clone(),
        },
        Call::AddEntry(timeline_id) => ShowEdit::AddEntry {
            setlist_id: list?.id.clone(),
            timeline_id,
        },
    })
}

/// The setlist and the entry the dialog shows after `call` was made: a new setlist or entry is the one chosen.
pub fn after(project: &Project, setlist: &str, entry: &str, call: &Call) -> (String, String) {
    let last_list = || {
        project
            .setlists
            .last()
            .map(|s| s.id.clone())
            .unwrap_or_default()
    };
    match call {
        Call::NewList(_) => (last_list(), String::new()),
        Call::RemoveList => (
            project
                .setlists
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_default(),
            String::new(),
        ),
        Call::RemoveEntry => (setlist.into(), String::new()),
        Call::AddEntry(_) => (
            setlist.into(),
            project
                .setlists
                .iter()
                .find(|s| s.id == setlist)
                .and_then(|s| s.entries.last())
                .map(|e| e.id.clone())
                .unwrap_or_default(),
        ),
        _ => (setlist.into(), entry.into()),
    }
}

/// What the Check show dialog asks to be done about an issue.
#[derive(Debug, Clone, PartialEq)]
pub enum Visit {
    /// Open the timeline in Edit, at `frame` when the issue is a place in it.
    Timeline {
        id: String,
        frame: Option<u64>,
    },
    Audio,
    Timecode,
    None,
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckLine {
    /// The name of the part of the show, on the first issue of each part, else empty.
    pub heading: String,
    pub severity: String,
    pub blocking: bool,
    pub text: String,
    pub name: String,
    pub timeline: String,
    /// The label of the button that goes to the issue, or empty when there is none.
    pub action: String,
    pub visit: Visit,
}

fn area_key(area: Area) -> &'static str {
    match area {
        Area::Operator => "operator",
        Area::Midi => "midi",
        Area::Osc => "osc",
        Area::Dmx => "dmx",
        Area::Outputs => "outputs",
    }
}

fn code_key(code: IssueCode) -> &'static str {
    match code {
        IssueCode::Ungenerated => "ungenerated",
        IssueCode::Stale => "stale",
        IssueCode::BeforeOrigin => "beforeOrigin",
        IssueCode::MissingAudio => "missingAudio",
        IssueCode::Overlap => "overlap",
        IssueCode::MissingRoute => "missingRoute",
        IssueCode::LtcConflict => "ltcConflict",
        IssueCode::SilentOutput => "silentOutput",
        IssueCode::MidiPortMissing => "midiPortMissing",
        IssueCode::OscDestinationMissing => "oscDestinationMissing",
        IssueCode::OscDestinationInvalid => "oscDestinationInvalid",
        IssueCode::DmxDestinationMissing => "dmxDestinationMissing",
        IssueCode::DmxDestinationInvalid => "dmxDestinationInvalid",
        IssueCode::LtcUnavailable => "ltcUnavailable",
        IssueCode::MtcUnavailable => "mtcUnavailable",
        IssueCode::LtcCollision => "ltcCollision",
        IssueCode::MtcCollision => "mtcCollision",
        IssueCode::EmptyTrack => "emptyTrack",
        IssueCode::SoloTrack => "soloTrack",
        IssueCode::VideoDisplayMissing => "videoDisplayMissing",
        IssueCode::VideoOutputOff => "videoOutputOff",
    }
}

fn on_track(issue: &Issue) -> bool {
    issue.area == Area::Midi || issue.code == IssueCode::EmptyTrack
}

/// The issues of the report as lines, the heading of a part over its first issue.
pub fn check_lines(report: &Report, say: &dyn Fn(&str) -> String) -> Vec<CheckLine> {
    let mut before = None;
    report
        .issues
        .iter()
        .map(|issue| {
            let heading = if before == Some(issue.area) {
                String::new()
            } else {
                say(&format!("check.area.{}", area_key(issue.area)))
            };
            before = Some(issue.area);
            let (action, visit) = match &issue.timeline_id {
                Some(id) if issue.order_id.is_some() || on_track(issue) => (
                    say(if issue.order_id.is_some() {
                        "check.goToOrder"
                    } else {
                        "check.goToTrack"
                    }),
                    Visit::Timeline {
                        id: id.clone(),
                        frame: issue.order_id.is_some().then_some(issue.frame).flatten(),
                    },
                ),
                _ if matches!(
                    issue.code,
                    IssueCode::LtcConflict
                        | IssueCode::LtcCollision
                        | IssueCode::MtcCollision
                        | IssueCode::LtcUnavailable
                        | IssueCode::MtcUnavailable
                ) =>
                {
                    (say("menu.setup"), Visit::Timecode)
                }
                _ if matches!(
                    issue.code,
                    IssueCode::SilentOutput | IssueCode::MissingRoute
                ) =>
                {
                    (say("menu.setup"), Visit::Audio)
                }
                _ => (String::new(), Visit::None),
            };
            CheckLine {
                heading,
                severity: say(if issue.blocking {
                    "check.error"
                } else {
                    "check.warning"
                }),
                blocking: issue.blocking,
                text: say(&format!("check.issue.{}", code_key(issue.code))),
                name: issue.name.clone(),
                timeline: issue.timeline_name.clone().unwrap_or_default(),
                action,
                visit,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_engine::cues::LiveState;
    use xhape_engine::output::Position;
    use xhape_engine::show::ShowTick;
    use xhape_project::FrameRate;
    use xhape_project::show::{EntryOverview, RunningEntry, Transition};

    fn entry(id: &str, number: usize, source: Option<&str>, omitted: bool) -> EntryOverview {
        EntryOverview {
            id: id.into(),
            number,
            position: number - 1,
            name: format!("Entry {number}"),
            source: source.map(Into::into),
            omitted,
            transition: Transition::Wait,
            manual_waits: 0,
            indefinite_loops: 0,
            finite_loops: 0,
            move_up: None,
            move_down: None,
        }
    }

    fn state(position: TransportState) -> ShowState {
        let order = [
            (entry("a", 1, None, false), EntryProgress::Done),
            (entry("b", 2, Some("Anthem"), false), EntryProgress::Current),
            (entry("c", 3, None, false), EntryProgress::Next),
            (entry("d", 4, Some("Encore"), true), EntryProgress::Omitted),
            (entry("e", 5, Some("Late"), false), EntryProgress::Pending),
        ];
        ShowState {
            setlist_name: "Tour".into(),
            running_order: order
                .into_iter()
                .map(|(entry, status)| RunningEntry { entry, status })
                .collect(),
            live: LiveState {
                statuses: Vec::new(),
                current: None,
                next: None,
                running: Vec::new(),
                notes: Vec::new(),
                place: None,
            },
            start: 0,
            setlist_id: "s".into(),
            entry_id: "b".into(),
            timeline_id: "tl".into(),
            name: "Entry 2".into(),
            notes: "Wait for the lights".into(),
            next: None,
            tick: ShowTick {
                turn: 2,
                devamp_pending: true,
                ..ShowTick::default()
            },
            position: Position {
                state: position,
                frame: 0,
                position_samples: 0,
                device_lost: false,
                ltc_lost: 0,
                mtc_lost: 0,
                metronome_lost: false,
                operator_lost: false,
                clock_unpaced: false,
            },
            frame_rate: FrameRate::Fps25,
            cues: Vec::new(),
            marks: Vec::new(),
            duration_frames: None,
            duration_text: None,
            sends_failed: false,
        }
    }

    fn words(key: &str) -> String {
        key.into()
    }

    fn say() -> Say<'static> {
        Say {
            plain: &words,
            with: &|key, value| format!("{key}={value}"),
        }
    }

    #[test]
    fn stopping_a_setlist_should_not_unlock_edit_until_leave() {
        assert_eq!(
            view_lock_reason(false, true, false),
            Some("show.leaveToEdit")
        );
        assert_eq!(view_lock_reason(false, false, false), None);
    }

    #[test]
    fn a_message_that_could_not_be_sent_should_warn_without_blocking_the_show() {
        let mut state = state(TransportState::Playing);
        assert_eq!(panel(&state, &say()).header.warning, "");
        state.sends_failed = true;
        let header = panel(&state, &say()).header;
        assert_eq!(header.warning, "show.sendsFailed");
        assert!(!header.blocked);
    }

    #[test]
    fn the_head_should_say_where_the_show_stands_and_what_follows() {
        let panel = panel(&state(TransportState::Stopped), &say());
        assert_eq!(panel.header.status, "show.status.ready");
        assert_eq!(panel.header.turn, "show.turn=2");
        assert_eq!(panel.header.devamp, "show.devampPending");
        assert_eq!(panel.header.next, "show.endOfShow");
        assert_eq!(panel.header.duration, "show.indeterminate");
        assert_eq!(panel.header.go, "show.go.start");
        assert!(panel.header.go_enabled);
        assert!(panel.header.cancel_devamp);
    }

    #[test]
    fn go_should_be_off_with_nothing_to_go_to_or_a_lost_device() {
        let mut shown = state(TransportState::Stopped);
        shown.tick.go = GoAction::None;
        assert!(!panel(&shown, &say()).header.go_enabled);
        let mut lost = state(TransportState::Stopped);
        lost.position.device_lost = true;
        assert!(!panel(&lost, &say()).header.go_enabled);
    }

    #[test]
    fn only_the_entries_that_matter_should_name_their_state() {
        let panel = panel(&state(TransportState::Stopped), &say());
        let details: Vec<_> = panel.order.iter().map(|row| row.detail.as_str()).collect();
        assert_eq!(
            details,
            [
                "",
                "show.entryStatus.current · Anthem",
                "show.entryStatus.next",
                "show.entryStatus.omitted · Encore",
                "Late"
            ]
        );
        let status: Vec<_> = panel.order.iter().map(|row| row.status).collect();
        assert_eq!(status, [2, 0, 1, 4, 3]);
    }

    #[test]
    fn an_entry_should_be_prepared_only_while_stopped_and_not_omitted() {
        let stopped = panel(&state(TransportState::Stopped), &say());
        let open: Vec<_> = stopped.order.iter().map(|row| row.enabled).collect();
        assert_eq!(open, [true, true, true, false, true]);
        assert!(stopped.caption.is_empty());
        let playing = panel(&state(TransportState::Playing), &say());
        assert!(playing.order.iter().all(|row| !row.enabled));
        assert_eq!(playing.caption, "show.stopToPrepare");
        assert!(!playing.stopped);
    }

    fn setlist_entry() -> SetlistEntry {
        SetlistEntry {
            id: "e".into(),
            timeline_id: "t".into(),
            name: "Opening".into(),
            notes: String::new(),
            omitted: false,
            transition: Transition::Wait,
        }
    }

    #[test]
    fn an_entry_should_change_only_the_field_that_was_edited() {
        let entry = setlist_entry();
        assert_eq!(patched(&entry, &EntryPatch::Name("Opening".into())), None);
        let renamed = patched(&entry, &EntryPatch::Name("Intro".into())).unwrap();
        assert_eq!((renamed.name.as_str(), renamed.omitted), ("Intro", false));
        let after = patched(&entry, &EntryPatch::Transition(2)).unwrap();
        assert_eq!(after.transition, Transition::After { milliseconds: 1000 });
        let delayed = patched(&after, &EntryPatch::Delay(" 250 ".into())).unwrap();
        assert_eq!(delayed.transition, Transition::After { milliseconds: 250 });
        assert_eq!(patched(&after, &EntryPatch::Delay("soon".into())), None);
        assert_eq!(transition_number(delayed.transition), 2);
    }

    #[test]
    fn an_entry_should_summarise_its_source_and_what_happens_at_its_end() {
        let mut overview = entry("a", 1, Some("Anthem"), true);
        overview.transition = Transition::After { milliseconds: 500 };
        overview.manual_waits = 2;
        assert_eq!(
            summary(&overview, &say()),
            "show.sourceSummary=Anthem · show.summary.afterExact=500 · show.summary.manualWaits=2 · show.omitted"
        );
    }

    #[test]
    fn a_voice_order_should_name_its_state_and_what_keeps_it_from_playing() {
        let mut voices = Voices::default();
        voices.orders.insert("o".into(), (VoiceStatus::Stale, true));
        assert_eq!(
            voice_note(&voices, "o", false, &words),
            "voice.status.stale · voice.positionInvalid · voice.routeMissing"
        );
        voices.route = true;
        assert_eq!(
            voice_note(&voices, "o", false, &words),
            "voice.status.stale · voice.positionInvalid"
        );
        assert_eq!(
            voice_note(&voices, "other", true, &words),
            "voice.status.ungenerated · voice.routeMissing"
        );
    }

    #[test]
    fn the_report_should_head_each_part_once_and_say_where_to_go() {
        let issue = |area, code, order: Option<&str>| Issue {
            code,
            area,
            blocking: true,
            timeline_id: Some("t".into()),
            timeline_name: Some("Song".into()),
            order_id: order.map(Into::into),
            name: "Line".into(),
            frame: Some(30),
        };
        let report = Report {
            orders: 2,
            ready: 1,
            errors: 3,
            warnings: 0,
            issues: vec![
                issue(Area::Operator, IssueCode::Stale, Some("o")),
                issue(Area::Operator, IssueCode::Overlap, Some("o")),
                issue(Area::Midi, IssueCode::MidiPortMissing, None),
                issue(Area::Outputs, IssueCode::LtcCollision, None),
            ],
        };
        let lines = check_lines(&report, &words);
        let headings: Vec<_> = lines.iter().map(|l| l.heading.as_str()).collect();
        assert_eq!(
            headings,
            [
                "check.area.operator",
                "",
                "check.area.midi",
                "check.area.outputs"
            ]
        );
        assert_eq!(lines[0].action, "check.goToOrder");
        assert_eq!(
            lines[0].visit,
            Visit::Timeline {
                id: "t".into(),
                frame: Some(30)
            }
        );
        assert_eq!(lines[2].action, "check.goToTrack");
        assert_eq!(
            lines[2].visit,
            Visit::Timeline {
                id: "t".into(),
                frame: None
            }
        );
        assert_eq!(lines[3].visit, Visit::Timecode);
        assert_eq!(lines[3].text, "check.issue.ltcCollision");
    }

    fn setlist_project() -> Project {
        let mut project = Project::new("Show", xhape_project::FrameRate::Fps25);
        let timeline = project.timelines[0].id.clone();
        let entry = |id: &str| SetlistEntry {
            id: id.into(),
            timeline_id: timeline.clone(),
            ..setlist_entry()
        };
        project.setlists.push(xhape_project::Setlist {
            id: "s".into(),
            name: "Tour".into(),
            entries: vec![entry("a"), entry("b"), entry("c")],
        });
        project
    }

    #[test]
    fn the_dialog_should_turn_what_was_done_into_an_edit_of_the_show() {
        let project = setlist_project();
        let moved = plan(&project, "s", "b", Call::Move(-1));
        assert_eq!(
            moved,
            Some(ShowEdit::MoveEntry {
                setlist_id: "s".into(),
                id: "b".into(),
                to: 0
            })
        );
        // The first entry cannot go up, and an entry that is not there cannot be moved.
        assert_eq!(plan(&project, "s", "a", Call::Move(-1)), None);
        assert_eq!(plan(&project, "s", "zz", Call::Move(1)), None);
        let renamed = plan(
            &project,
            "s",
            "b",
            Call::Patch(EntryPatch::Name("Intro".into())),
        );
        assert!(matches!(renamed, Some(ShowEdit::SetEntry { entry, .. }) if entry.name == "Intro"));
        assert_eq!(plan(&project, "x", "b", Call::RemoveList), None);
        assert_eq!(
            plan(&project, "s", "", Call::RenameList("Gig".into())),
            Some(ShowEdit::RenameSetlist {
                id: "s".into(),
                name: "Gig".into()
            })
        );
    }

    #[test]
    fn a_new_setlist_or_entry_should_be_the_one_the_dialog_shows() {
        let project = setlist_project();
        assert_eq!(
            after(&project, "s", "a", &Call::NewList("x".into())),
            ("s".into(), String::new())
        );
        assert_eq!(
            after(&project, "s", "a", &Call::AddEntry("t".into())),
            ("s".into(), "c".into())
        );
        assert_eq!(
            after(&project, "s", "a", &Call::RemoveEntry),
            ("s".into(), String::new())
        );
        assert_eq!(
            after(&project, "s", "a", &Call::Move(1)),
            ("s".into(), "a".into())
        );
    }
}
