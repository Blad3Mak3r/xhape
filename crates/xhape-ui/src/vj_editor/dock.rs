//! The dock of the VJ window (plan item V5c): the panels where the layout puts them, the splitters between them, the
//! tabs that can be dragged to another group or an edge, the monitors that panels hold, and the View menu's Panels,
//! New monitor and Layouts. Where everything goes, what a drop does and what a monitor shows is
//! `xhape_app::vj_view::layout`; the layout is kept by the backend, one file per machine, shared with the web UI. This
//! writes the plan into `DockData` and tells the backend what the user did.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::vj_view::inspector::Tab as Inspected;
use xhape_app::vj_view::layout::{self, Body, Following, Line, Op, Panel, Plan, Title};
use xhape_app::vj_view::library::Tab as Browsed;
use xhape_app::vj_view::presets::Ask;
use xhape_project::mapping;
use xhape_project::vj_layout::{MonitorKind, State};

use super::{Context, VjEditor};
use crate::editor::{self, Run};
use crate::live::Say;
use crate::{DockData, DockLeaf, DockSash, DockTabItem, MonitorView};

/// What a drag of a tab carries as text, before the id of its panel.
const PANEL: &str = "xhape-vj-panel:";

/// What the dock keeps besides the layout: where it is drawn, the splitter being dragged, and what is written.
#[derive(Default)]
pub struct Dock {
    /// The layout as the backend answered; `None` until it has.
    pub state: Option<State>,
    /// The size of the dock, in px.
    size: (f32, f32),
    /// The splitter held: its place in the plan and the shares of its split when it was taken.
    held: Option<(usize, Vec<f32>)>,
    /// The shares a dragged splitter gives its split until it is let go.
    live: Option<(String, Vec<f32>)>,
    plan: Plan,
    leaves: Rc<VecModel<DockLeaf>>,
    sashes: Rc<VecModel<DockSash>>,
    monitors: Rc<VecModel<MonitorView>>,
    /// What each row of `leaves` is, as the plan names it, and what was written there.
    groups: Vec<(String, Vec<String>)>,
    sigs: Vec<String>,
    /// The ids of the monitor panels of `monitors`, in order.
    monitor_ids: Vec<String>,
    /// The menu of the gear that is open: the monitor and its rows.
    gear: Option<(String, Vec<Line>)>,
}

/// What the dock shows now.
#[derive(Default)]
pub struct Shown {
    /// The tabs of the inspector, in the order of the leaves.
    pub inspectors: Vec<Inspected>,
    /// The tabs of the library that a leaf (or the larger copy over the dock) shows, and the width of each.
    library: Vec<(Browsed, f32)>,
    monitors: Vec<(String, MonitorKind)>,
}

/// What a leaf draws.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Deck,
    Inspector(Inspected),
    Library(Browsed),
    Monitor,
    Empty,
}

/// Where the rows of an inspector tab end, which is part of what is written of a leaf.
fn inspector_end(kind: Kind, inspector: &crate::vj_inspector::InspectorView) -> i32 {
    match kind {
        Kind::Inspector(tab) => inspector.range(tab).1,
        _ => 0,
    }
}

fn spoken(title: &Title, say: &Say<'_>) -> String {
    match title {
        Title::Key(key) => (say.plain)(key),
        Title::Monitor(word) => (say.with)("vj.monitor.title", &word.text(say.plain, say.with)),
    }
}

impl Dock {
    pub fn attach(&self, window: &crate::VjWindow) {
        let data = window.global::<DockData>();
        data.set_leaves(ModelRc::from(self.leaves.clone()));
        data.set_sashes(ModelRc::from(self.sashes.clone()));
        data.set_monitors(ModelRc::from(self.monitors.clone()));
    }

    fn plan(&mut self) {
        if let Some(state) = &self.state {
            let live = self
                .live
                .as_ref()
                .map(|(id, shares)| (id.as_str(), shares.as_slice()));
            self.plan = Plan::with(state, self.size.0, self.size.1, live);
        }
    }
}

impl VjEditor {
    fn on_dock<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&DockData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<DockData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    /// Hooks the callbacks of the dock to the methods below.
    pub(super) fn wire_dock(self: &Rc<Self>) {
        let data = self.window.global::<DockData>();
        data.on_panel_transfer(|panel| {
            let mut data = slint::DataTransfer::default();
            data.set_plain_text(format!("{PANEL}{panel}").into());
            data
        });
        data.on_panel_of(|data| {
            data.plain_text()
                .ok()
                .and_then(|text| text.strip_prefix(PANEL).map(str::to_owned))
                .unwrap_or_default()
                .into()
        });
        data.on_zone_of(|w, h, x, y, centre| {
            layout::zone_index(layout::zone_at(w, h, x, y, centre))
        });
        let weak = Rc::downgrade(self);
        data.on_drop_fits(move |leaf, zone, panel| {
            let Some(editor) = weak.upgrade() else {
                return true;
            };
            let target = editor.dock_group(leaf).map(|(group, _)| group);
            let zone = layout::zone_from_index(zone);
            let dock = editor.dock.borrow();
            match (target, zone, dock.state.as_ref()) {
                (Some(node), Some(zone), Some(state)) => layout::drop_fits(
                    &state.current,
                    &panel,
                    &node,
                    zone,
                    dock.size.0,
                    dock.size.1,
                ),
                _ => true,
            }
        });
        self.on_dock(
            |d, f| d.on_area(move |w, h| f((w, h))),
            |e, (w, h)| {
                {
                    let mut dock = e.dock.borrow_mut();
                    if dock.size == (w, h) {
                        return;
                    }
                    dock.size = (w, h);
                }
                e.refresh();
            },
        );
        self.on_dock(
            |d, f| d.on_tab_picked(move |leaf, tab| f((leaf, tab))),
            |e, (leaf, tab)| {
                let op = e.dock_group(leaf).and_then(|(_, panels)| {
                    let panel = panels.get(usize::try_from(tab).ok()?)?;
                    layout::show(&e.dock.borrow().state.as_ref()?.current, panel, false)
                });
                if let Some(op) = op {
                    e.dock_apply(op);
                }
            },
        );
        self.on_dock(
            |d, f| d.on_tab_closed(move |leaf, tab| f((leaf, tab))),
            |e, (leaf, tab)| {
                let panel = e
                    .dock_group(leaf)
                    .and_then(|(_, panels)| panels.get(usize::try_from(tab).ok()?).cloned());
                if let Some(panel) = panel {
                    e.dock_apply(Op::Close(panel));
                }
            },
        );
        self.on_dock(
            |d, f| d.on_tab_dropped(move |leaf, tab, panel| f((leaf, tab, panel.to_string()))),
            |e, (leaf, tab, panel)| {
                let op = e.dock_group(leaf).and_then(|(group, _)| {
                    let state = e.dock.borrow();
                    layout::drop_on_tab(
                        &state.state.as_ref()?.current,
                        &panel,
                        &group,
                        usize::try_from(tab).ok()?,
                    )
                });
                if let Some(op) = op {
                    e.dock_apply(op);
                }
            },
        );
        self.on_dock(
            |d, f| d.on_body_dropped(move |leaf, zone, panel| f((leaf, zone, panel.to_string()))),
            |e, (leaf, zone, panel)| {
                let target = e.dock_group(leaf).map(|(group, _)| group);
                let zone = layout::zone_from_index(zone);
                if let (Some(node), Some(zone)) = (target, zone)
                    && !panel.is_empty()
                {
                    e.dock_apply(layout::drop_on_body(&panel, &node, zone));
                }
            },
        );
        self.on_dock(
            |d, f| d.on_sash_taken(f),
            |e, at| {
                let mut dock = e.dock.borrow_mut();
                let from = usize::try_from(at)
                    .ok()
                    .and_then(|at| dock.plan.sashes.get(at))
                    .and_then(|sash| dock.plan.splits.get(sash.split))
                    .map(|split| split.sizes.clone());
                dock.held = usize::try_from(at).ok().zip(from);
            },
        );
        self.on_dock(
            |d, f| d.on_sash_moved(move |at, by, end| f((at, by, end))),
            |e, (at, by, end)| e.dock_drag(at, by, end),
        );
        self.on_dock(
            |d, f| d.on_sash_equalized(f),
            |e, at| {
                let split = {
                    let dock = e.dock.borrow();
                    usize::try_from(at)
                        .ok()
                        .and_then(|at| dock.plan.sashes.get(at))
                        .and_then(|sash| dock.plan.splits.get(sash.split))
                        .map(|split| split.id.clone())
                };
                if let Some(split) = split {
                    e.dock_apply(Op::Equalize(split));
                }
            },
        );
        self.on_dock(|d, f| d.on_gear(f), |e, at| e.open_gear(at));
    }

    /// The group of the leaf `leaf` of the model: its id (`"deck"` for the deck) and panels.
    fn dock_group(&self, leaf: i32) -> Option<(String, Vec<String>)> {
        let dock = self.dock.borrow();
        dock.groups.get(usize::try_from(leaf).ok()?).cloned()
    }

    /// Does `op` to the layout the backend keeps, and shows what it answers.
    pub(super) fn dock_apply(&self, op: Op) {
        if self.dock_run(&op) {
            self.refresh();
            self.refresh_menus();
        }
    }

    /// Does `op`; whether it worked. The window is drawn again by the caller.
    pub(super) fn dock_run(&self, op: &Op) -> bool {
        match op.run(&self.app) {
            Ok(state) => {
                self.dock_take(state);
                true
            }
            Err(err) => {
                log::warn!("the layout was not changed: {err}");
                self.data().set_message(self.told(&err.to_string()).into());
                false
            }
        }
    }

    /// Takes in the layout the backend answered. The View menu lists it, so its rows are made again.
    pub(super) fn dock_take(&self, state: State) {
        let mut dock = self.dock.borrow_mut();
        dock.state = Some(state);
        dock.live = None;
        dock.held = None;
        self.state.borrow_mut().menu_state = None;
    }

    /// Brings the panel `id` forward in its group, opening it when it is closed and `open` says to.
    pub(super) fn reveal_panel(&self, id: &str, open: bool) {
        let op = {
            let dock = self.dock.borrow();
            dock.state
                .as_ref()
                .and_then(|state| layout::show(&state.current, id, open))
        };
        if let Some(op) = op {
            self.dock_run(&op);
        }
    }

    /// Brings the tab of the inspector forward and makes it the one the inspector acts on.
    pub(super) fn show_inspector(&self, tab: Inspected, open: bool) {
        self.inspector.borrow_mut().show(tab);
        self.reveal_panel(layout::inspector_id(tab), open);
    }

    /// A splitter is being dragged `by` px from where it was taken: shown live, and kept when it is let go.
    fn dock_drag(&self, at: i32, by: f32, end: bool) {
        let result = {
            let dock = self.dock.borrow();
            dock.held.as_ref().and_then(|(held, from)| {
                (usize::try_from(at).ok() == Some(*held))
                    .then(|| dock.plan.dragged(*held, from, by))
                    .flatten()
            })
        };
        let Some((split, sizes)) = result else { return };
        if end {
            self.dock.borrow_mut().held = None;
            self.dock_apply(Op::Resize { split, sizes });
        } else {
            self.dock.borrow_mut().live = Some((split, sizes));
            self.refresh();
        }
    }

    /// The menu of the gear of the monitor in row `at` of the model, where it was pressed.
    fn open_gear(&self, at: i32) {
        let Some(id) = usize::try_from(at)
            .ok()
            .and_then(|at| self.dock.borrow().monitor_ids.get(at).cloned())
        else {
            return;
        };
        let lines = {
            let dock = self.dock.borrow();
            let state = self.state.borrow();
            let Some(layout_state) = dock.state.as_ref() else {
                return;
            };
            let Some(Panel::Monitor(kind)) = Panel::of(&id, &layout_state.current) else {
                return;
            };
            layout::gear(&id, &kind, state.document.project(), layout_state)
        };
        let rows = self.gear_rows(&lines);
        self.dock.borrow_mut().gear = Some((id, lines));
        let mut state = self.state.borrow_mut();
        state.context = Context::Gear;
        self.show_context(&mut state, rows);
    }

    fn gear_rows(&self, lines: &[Line]) -> Vec<editor::Row> {
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        editor::vj_gear_rows(lines, &|word| word.text(&say, &with))
    }

    /// A row of the gear menu was chosen.
    pub(super) fn gear_row(&self, at: usize) {
        let op = {
            let dock = self.dock.borrow();
            dock.gear
                .as_ref()
                .and_then(|(id, lines)| lines.get(at)?.op(id))
        };
        if let Some(op) = op {
            self.dock_apply(op);
        }
    }

    /// A row of the Panels, New monitor or Layouts menu of the View menu.
    pub(super) fn dock_menu(self: &Rc<Self>, run: Run) {
        let ask = match run {
            Run::LayoutSave => Some(Ask::save_layout()),
            Run::LayoutRename(at) => {
                let dock = self.dock.borrow();
                let state = dock.state.as_ref();
                state
                    .and_then(|state| state.saved.get(usize::from(at)))
                    .map(Ask::rename_layout)
            }
            _ => None,
        };
        if ask.is_some() {
            self.presets.borrow_mut().ask = ask;
            self.sync_presets();
            return;
        }
        let op = {
            let dock = self.dock.borrow();
            let Some(state) = dock.state.as_ref() else {
                return;
            };
            let saved = |at: u8| state.saved.get(usize::from(at)).map(|s| s.id.clone());
            match run {
                Run::Panel(at) => {
                    let id = layout::PANELS[usize::from(at).min(layout::PANELS.len() - 1)];
                    let open = layout::open_panels(&state.current).iter().any(|p| p == id);
                    Some(if open {
                        Op::Close(id.to_owned())
                    } else {
                        Op::Open(id.to_owned(), None)
                    })
                }
                Run::NewMonitor(at) => layout::KINDS
                    .get(usize::from(at))
                    .map(|kind| Op::Open("monitor".to_owned(), Some(kind.clone()))),
                Run::Layout(at) => {
                    let factory = state.factory.len();
                    match usize::from(at).checked_sub(factory) {
                        None => state
                            .factory
                            .get(usize::from(at))
                            .map(|f| Op::Apply(f.id.to_owned())),
                        Some(saved_at) => saved(saved_at as u8).map(Op::Apply),
                    }
                }
                Run::LayoutDelete(at) => saved(at).map(Op::Delete),
                Run::LayoutReset => Some(Op::Reset),
                _ => None,
            }
        };
        if let Some(op) = op {
            self.dock_apply(op);
        }
    }

    /// What the dock shows: from the layout and the size of the window, the tabs of the inspector, the tab of the
    /// library and the monitors that are in sight. It also keeps the inspector on a tab that is shown.
    pub(super) fn dock_shown(&self) -> Shown {
        let mut dock = self.dock.borrow_mut();
        dock.plan();
        let mut shown = Shown::default();
        if let Some(state) = &dock.state {
            for leaf in &dock.plan.leaves {
                let Body::Group { panels, active } = &leaf.body else {
                    continue;
                };
                match panels
                    .get(*active)
                    .and_then(|id| Some((id, Panel::of(id, &state.current)?)))
                {
                    Some((_, Panel::Inspector(tab))) => shown.inspectors.push(tab),
                    Some((_, Panel::Library(tab))) => shown.library.push((tab, leaf.rect.w)),
                    Some((id, Panel::Monitor(kind))) => shown.monitors.push((id.clone(), kind)),
                    None => {}
                }
            }
        }
        drop(dock);
        let mut inspector = self.inspector.borrow_mut();
        if !shown.inspectors.contains(&inspector.state.tab)
            && let Some(first) = shown.inspectors.first()
        {
            inspector.state.tab = *first;
        }
        inspector.set_visible(&shown.inspectors);
        drop(inspector);
        let expanded = self.window.global::<crate::LibraryData>().get_expanded();
        let mut library = self.library.borrow_mut();
        // A tab is laid out once: for the larger copy while that is open.
        if let Some(tab) = Browsed::from_index(expanded) {
            shown.library.retain(|(docked, _)| *docked != tab);
            shown.library.push((tab, library.larger));
        }
        library.show(&shown.library);
        shown
    }

    /// Writes the leaves, the splitters and the monitors, and sets the streams of the monitors in sight.
    pub(super) fn dock_draw(&self, shown: &Shown, say: &Say<'_>, on_air: bool) {
        self.dock_leaves(shown, say);
        self.dock_monitors(shown, say, on_air);
    }

    fn dock_leaves(&self, shown: &Shown, say: &Say<'_>) {
        let mut dock = self.dock.borrow_mut();
        let Some(state) = dock.state.clone() else {
            return;
        };
        let screens = mapping::screens(&self.state.borrow().document.project().output.screens);
        let inspector = self.inspector.borrow();
        let mut monitor_at = 0;
        let mut rows = Vec::new();
        let mut groups = Vec::new();
        let mut sigs = Vec::new();
        for leaf in &dock.plan.leaves {
            let (tabs, kind, id, panels) = match &leaf.body {
                Body::Deck => (Vec::new(), Kind::Deck, leaf.id.clone(), Vec::new()),
                Body::Group { panels, active } => {
                    let kind = match panels
                        .get(*active)
                        .and_then(|id| Panel::of(id, &state.current))
                    {
                        Some(Panel::Inspector(tab)) => Kind::Inspector(tab),
                        Some(Panel::Library(tab)) => Kind::Library(tab),
                        Some(Panel::Monitor(_)) => Kind::Monitor,
                        None => Kind::Empty,
                    };
                    let tabs = panels
                        .iter()
                        .enumerate()
                        .map(|(at, panel)| DockTabItem {
                            panel: panel.as_str().into(),
                            title: spoken(&layout::title(panel, &state.current, &screens), say)
                                .into(),
                            on: at == *active,
                        })
                        .collect();
                    (tabs, kind, leaf.id.clone(), panels.clone())
                }
            };
            let (tab, inspected, first) = match kind {
                Kind::Inspector(tab) => (tab.index(), inspector.model(tab), inspector.range(tab).0),
                Kind::Library(tab) => (tab.index(), ModelRc::default(), 0),
                _ => (0, ModelRc::default(), 0),
            };
            let last = inspector_end(kind, &inspector);
            let monitor = if kind == Kind::Monitor {
                monitor_at += 1;
                monitor_at - 1
            } else {
                0
            };
            let kind_number = match kind {
                Kind::Deck => 0,
                Kind::Inspector(_) => 1,
                Kind::Library(_) => 2,
                Kind::Monitor => 3,
                Kind::Empty => 5,
            };
            let row = DockLeaf {
                x: leaf.rect.x,
                y: leaf.rect.y,
                width: leaf.rect.w,
                height: leaf.rect.h,
                tabs: ModelRc::from(Rc::new(VecModel::from(tabs.clone()))),
                kind: kind_number,
                tab,
                rows: inspected,
                first,
                monitor,
            };
            sigs.push(format!(
                "{:.0}|{:.0}|{:.0}|{:.0}|{kind_number}|{tab}|{first}|{last}|{monitor}|{}",
                leaf.rect.x,
                leaf.rect.y,
                leaf.rect.w,
                leaf.rect.h,
                tabs.iter()
                    .map(|t| format!("{}:{}:{}", t.panel, t.title, t.on))
                    .collect::<Vec<_>>()
                    .join(","),
            ));
            groups.push((id, panels));
            rows.push(row);
        }
        drop(inspector);
        let same = groups == dock.groups;
        if same {
            for (at, row) in rows.into_iter().enumerate() {
                if dock.sigs[at] != sigs[at] {
                    dock.leaves.set_row_data(at, row);
                }
            }
        } else {
            dock.leaves.set_vec(rows);
        }
        dock.sigs = sigs;
        dock.groups = groups;
        let sashes: Vec<DockSash> = dock
            .plan
            .sashes
            .iter()
            .map(|sash| DockSash {
                x: sash.rect.x,
                y: sash.rect.y,
                width: sash.rect.w,
                height: sash.rect.h,
                row: sash.row,
            })
            .collect();
        if dock.sashes.row_count() == sashes.len() {
            for (at, sash) in sashes.into_iter().enumerate() {
                if dock.sashes.row_data(at).as_ref() != Some(&sash) {
                    dock.sashes.set_row_data(at, sash);
                }
            }
        } else {
            dock.sashes.set_vec(sashes);
        }
        let _ = shown;
    }

    /// The monitors in sight: their rows, in the order of the leaves, and their streams.
    fn dock_monitors(&self, shown: &Shown, say: &Say<'_>, on_air: bool) {
        let state = self.state.borrow();
        let project = state.document.project();
        let inspector = self.inspector.borrow();
        let follow = Following {
            clip: state.selection.clip.as_deref(),
            layer: state.selected.as_deref(),
            group: inspector.state.group.as_deref(),
        };
        let mut dock = self.dock.borrow_mut();
        let ids: Vec<String> = shown.monitors.iter().map(|(id, _)| id.clone()).collect();
        let mut wanted = Vec::new();
        let mut rows = Vec::new();
        for (id, kind) in &shown.monitors {
            let feed = layout::feed(kind, project, &follow);
            let old = dock
                .monitors
                .iter()
                .find(|view| view.id.as_str() == id.as_str());
            let (picture, fps) = old.map(|view| (view.picture, view.fps)).unwrap_or_default();
            let pill = if *kind == MonitorKind::Composition && on_air {
                (say.plain)("vj.onAir")
            } else {
                String::new()
            };
            rows.push(MonitorView {
                id: id.as_str().into(),
                picture,
                fps,
                pill: pill.into(),
                caption: feed.caption.text(say.plain, say.with).into(),
                empty: feed.empty.text(say.plain, say.with).into(),
            });
            wanted.push((id.clone(), feed.source));
        }
        if ids != dock.monitor_ids {
            dock.monitor_ids = ids;
            dock.monitors.set_vec(rows);
        } else {
            for (at, row) in rows.into_iter().enumerate() {
                let now = dock.monitors.row_data(at);
                if now.is_some_and(|now| {
                    now.pill != row.pill || now.caption != row.caption || now.empty != row.empty
                }) {
                    // Only what it says: the picture and the rate are the stream's, written as frames arrive.
                    if let Some(mut now) = dock.monitors.row_data(at) {
                        now.pill = row.pill;
                        now.caption = row.caption;
                        now.empty = row.empty;
                        dock.monitors.set_row_data(at, now);
                    }
                }
            }
        }
        drop(dock);
        drop(inspector);
        drop(state);
        self.monitors.borrow_mut().sync(&wanted);
    }

    /// The panels that are open, in the order of the layout.
    pub fn open_panel_ids(&self) -> Vec<String> {
        self.dock
            .borrow()
            .state
            .as_ref()
            .map(|state| layout::open_panels(&state.current))
            .unwrap_or_default()
    }
}
