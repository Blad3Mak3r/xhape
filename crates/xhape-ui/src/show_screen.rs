//! The prepared show of the Live screen and its dialogs: the models of `ui/show.slint` and what is written into
//! them. What they say is `xhape_app::show_view`; this keeps what it last drew, so a state that did not change
//! costs nothing, and the selection of the Manage setlists dialog (by id, so an edit never moves it).

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};
use xhape_app::show::ShowState;
use xhape_app::show_view::{self, Call, CheckLine, EntryLine as Line, Panel, Say, Visit};
use xhape_engine::preflight::Report;
use xhape_project::show::SetlistOverview;
use xhape_project::{Project, ShowEdit, Transition};

use crate::{CheckItem, EditorWindow, EntryLine, MenuEntry, MenuKind, OrderRow, ShowData};

fn entry(label: String) -> MenuEntry {
    MenuEntry {
        kind: MenuKind::Item,
        label: label.into(),
        shortcut: Default::default(),
        checked: false,
        disabled: false,
        flag: Default::default(),
        sub: ModelRc::default(),
    }
}

#[derive(Default)]
pub struct ShowView {
    panel: Option<Panel>,
    order: Rc<VecModel<OrderRow>>,
    setlists: Rc<VecModel<MenuEntry>>,
    timelines: Rc<VecModel<MenuEntry>>,
    transitions: Rc<VecModel<MenuEntry>>,
    entries: Rc<VecModel<EntryLine>>,
    issues: Rc<VecModel<CheckItem>>,
    /// The setlist and the entry the dialog shows, and the timeline an entry would be added for.
    setlist: String,
    entry: String,
    timeline: usize,
    sheets: Vec<SetlistOverview>,
    lines: Vec<Line>,
    timeline_ids: Vec<String>,
    report: Vec<CheckLine>,
    /// What the dialog asked, until the project answers with the edit.
    pending: Option<Call>,
}

impl ShowView {
    pub fn attach(&self, window: &EditorWindow) {
        let data = window.global::<ShowData>();
        data.set_order(ModelRc::from(self.order.clone()));
        data.set_setlists(ModelRc::from(self.setlists.clone()));
        data.set_timelines(ModelRc::from(self.timelines.clone()));
        data.set_transitions(ModelRc::from(self.transitions.clone()));
        data.set_entries(ModelRc::from(self.entries.clone()));
        data.set_issues(ModelRc::from(self.issues.clone()));
    }

    /// Whether a show is prepared, as the last state said.
    pub fn prepared(&self) -> bool {
        self.panel.is_some()
    }

    /// The panel the last state made.
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    /// The id of the entry at `index` of the running order.
    pub fn order_id(&self, index: i32) -> Option<String> {
        let index = usize::try_from(index).ok()?;
        self.panel
            .as_ref()?
            .order
            .get(index)
            .map(|row| row.id.clone())
    }

    /// Draws the state of the show, or the plain Live when there is none.
    pub fn draw(&mut self, window: &EditorWindow, state: Option<&ShowState>, say: &Say) {
        let panel = state.map(|state| show_view::panel(state, say));
        if panel == self.panel {
            return;
        }
        let data = window.global::<ShowData>();
        data.set_prepared(panel.is_some());
        if let Some(panel) = &panel {
            let head = &panel.header;
            data.set_setlist_name(panel.setlist.as_str().into());
            data.set_name(head.name.as_str().into());
            data.set_status(head.status.as_str().into());
            data.set_turn(head.turn.as_str().into());
            data.set_devamp(head.devamp.as_str().into());
            data.set_next(head.next.as_str().into());
            data.set_duration(head.duration.as_str().into());
            data.set_go(head.go.as_str().into());
            data.set_go_enabled(head.go_enabled);
            data.set_cancel_devamp(head.cancel_devamp);
            data.set_blocked(head.blocked);
            data.set_warning(head.warning.as_str().into());
            data.set_waiting(head.waiting);
            data.set_notes(panel.notes.as_str().into());
            data.set_caption(panel.caption.as_str().into());
            data.set_stopped(panel.stopped);
            data.set_locked(panel.running);
            if self.panel.as_ref().map(|old| &old.order) != Some(&panel.order) {
                self.order.set_vec(
                    panel
                        .order
                        .iter()
                        .map(|row| OrderRow {
                            number: row.number as i32,
                            name: row.name.as_str().into(),
                            detail: row.detail.as_str().into(),
                            status: row.status,
                            enabled: row.enabled,
                        })
                        .collect::<Vec<_>>(),
                );
            }
            let current = panel.order.iter().position(|row| row.status == 0);
            if self.panel.as_ref().map(|old| &old.entry_id) != Some(&panel.entry_id) {
                data.set_order_current(current.map_or(-1, |index| index as i32));
            }
        } else {
            data.set_locked(false);
            data.set_stopped(true);
            self.order.set_vec(Vec::new());
        }
        self.panel = panel;
    }

    /// Whether the setlists cannot be edited because the show runs.
    pub fn locked(&self) -> bool {
        self.panel.as_ref().is_some_and(|panel| panel.running)
    }

    /// The setlist to prepare or edit.
    pub fn setlist(&self) -> &str {
        &self.setlist
    }

    /// Reads the setlists of the project into the models: the choice of the plain Live and the dialog.
    pub fn read(&mut self, window: &EditorWindow, project: &Project, say: &Say) {
        let data = window.global::<ShowData>();
        self.sheets = xhape_project::show::overview(project);
        if !self.sheets.iter().any(|sheet| sheet.id == self.setlist) {
            self.setlist = self
                .sheets
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_default();
            self.entry.clear();
        }
        self.setlists.set_vec(
            self.sheets
                .iter()
                .map(|sheet| entry(sheet.name.clone()))
                .collect::<Vec<_>>(),
        );
        let position = self
            .sheets
            .iter()
            .position(|sheet| sheet.id == self.setlist);
        data.set_setlist_index(position.map_or(-1, |i| i as i32));
        data.set_list_name(
            position
                .map_or(String::new(), |i| self.sheets[i].name.clone())
                .into(),
        );
        self.timeline_ids = project.timelines.iter().map(|t| t.id.clone()).collect();
        self.timeline = self.timeline.min(self.timeline_ids.len().saturating_sub(1));
        self.timelines.set_vec(
            project
                .timelines
                .iter()
                .map(|t| entry(t.name.clone()))
                .collect::<Vec<_>>(),
        );
        data.set_timeline_index(if self.timeline_ids.is_empty() {
            -1
        } else {
            self.timeline as i32
        });
        self.transitions.set_vec(
            [
                "show.transition.wait",
                "show.transition.continue",
                "show.transition.after",
            ]
            .map(|key| entry((say.plain)(key)))
            .to_vec(),
        );
        self.lines = position.map_or_else(Vec::new, |i| {
            show_view::entry_lines(project, &self.sheets[i], say)
        });
        self.entries.set_vec(
            self.lines
                .iter()
                .map(|line| EntryLine {
                    number: line.number as i32,
                    name: line.name.as_str().into(),
                    summary: line.summary.as_str().into(),
                    omitted: line.omitted,
                    has_notes: line.has_notes,
                })
                .collect::<Vec<_>>(),
        );
        let index = self
            .lines
            .iter()
            .position(|line| line.id == self.entry)
            .or(if self.lines.is_empty() { None } else { Some(0) });
        self.entry = index.map(|i| self.lines[i].id.clone()).unwrap_or_default();
        data.set_entry_index(index.map_or(-1, |i| i as i32));
        let current = project
            .setlists
            .iter()
            .find(|s| s.id == self.setlist)
            .and_then(|s| s.entries.iter().find(|e| e.id == self.entry));
        if let (Some(entry), Some(index)) = (current, index) {
            let timeline = project
                .timeline(&entry.timeline_id)
                .map(|t| t.name.clone())
                .unwrap_or_default();
            data.set_entry_timeline(timeline.into());
            data.set_entry_name(entry.name.as_str().into());
            data.set_entry_notes(entry.notes.as_str().into());
            data.set_entry_omitted(entry.omitted);
            data.set_entry_transition(show_view::transition_number(entry.transition));
            data.set_entry_delay(
                match entry.transition {
                    Transition::After { milliseconds } => milliseconds.to_string(),
                    _ => String::new(),
                }
                .into(),
            );
            data.set_can_up(self.lines[index].move_up.is_some());
            data.set_can_down(self.lines[index].move_down.is_some());
        }
    }

    pub fn pick_setlist(&mut self, index: i32) {
        if let Some(sheet) = usize::try_from(index).ok().and_then(|i| self.sheets.get(i)) {
            self.setlist = sheet.id.clone();
            self.entry.clear();
        }
    }

    pub fn pick_entry(&mut self, index: i32) {
        if let Some(line) = usize::try_from(index).ok().and_then(|i| self.lines.get(i)) {
            self.entry = line.id.clone();
        }
    }

    pub fn pick_timeline(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.timeline = index;
        }
    }

    /// The edit a call of the dialog makes, with the selection it leaves; `None` when it changes nothing.
    pub fn plan(&mut self, project: &Project, call: Call) -> Option<ShowEdit> {
        let call = match call {
            Call::AddEntry(_) => Call::AddEntry(self.timeline_ids.get(self.timeline)?.clone()),
            other => other,
        };
        let edit = show_view::plan(project, &self.setlist, &self.entry, call.clone())?;
        self.pending = Some(call);
        Some(edit)
    }

    /// The edit was made: the setlist and entry the dialog shows are the ones the call left.
    pub fn settle(&mut self, project: &Project) {
        if let Some(call) = self.pending.take() {
            (self.setlist, self.entry) =
                show_view::after(project, &self.setlist, &self.entry, &call);
        }
    }

    /// Shows the report of a check of the show.
    pub fn report(&mut self, window: &EditorWindow, report: &Report, say: &Say) {
        let data = window.global::<ShowData>();
        self.report = show_view::check_lines(report, say.plain);
        self.issues.set_vec(
            self.report
                .iter()
                .map(|line| CheckItem {
                    heading: line.heading.as_str().into(),
                    severity: line.severity.as_str().into(),
                    blocking: line.blocking,
                    text: line.text.as_str().into(),
                    name: line.name.as_str().into(),
                    timeline: line.timeline.as_str().into(),
                    action: line.action.as_str().into(),
                })
                .collect::<Vec<_>>(),
        );
        data.set_check_ready(report.ready as i32);
        data.set_check_orders(report.orders as i32);
        data.set_check_errors(report.errors as i32);
        data.set_check_warnings(report.warnings as i32);
        data.set_check_done(true);
    }

    /// Forgets the report: the check starts over.
    pub fn clear_report(&mut self, window: &EditorWindow) {
        self.report.clear();
        self.issues.set_vec(Vec::new());
        window.global::<ShowData>().set_check_done(false);
    }

    /// Where the issue `index` of the report is fixed.
    pub fn visit(&self, index: i32) -> Option<Visit> {
        let line = self.report.get(usize::try_from(index).ok()?)?;
        Some(line.visit.clone())
    }
}
