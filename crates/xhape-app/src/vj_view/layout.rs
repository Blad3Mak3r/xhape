//! The dock of the VJ screen (plan item V5c): where the layout the backend keeps (`xhape_project::vj_layout`, one
//! file per machine, shared with the web UI) puts every panel in a window of a given size, the splitters between them
//! and how far a drag may move one, where a dragged tab would land, what a monitor shows and the menus of the dock.
//! The rules of the layout (what may go where, the minimum sizes, what is normalised) stay the backend's; this only
//! turns its tree into rectangles and the user's gestures into one of its operations. Nothing here knows Slint.

use xhape_project::Project;
use xhape_project::mapping::{self, VideoScreen};
use xhape_project::vj::Vj;
use xhape_project::vj_layout::{
    DECK, Dir, Layout, MonitorKind, Node, State, Target, Zone, min_size,
};

use super::inspector::{Tab as Inspected, Word};
use super::library::Tab as Browsed;
use crate::App;

/// How close to an edge, as a share of the target, a drop takes that edge.
const EDGE: f32 = 0.25;

/// The panels that exist once each, in the order the View menu lists them.
pub const PANELS: [&str; 9] = [
    "clip",
    "layer",
    "group",
    "composition",
    "dashboard",
    "mappings",
    "files",
    "generators",
    "effects",
];

/// The kinds of monitor the View menu adds, and the gear offers.
pub const KINDS: [MonitorKind; 4] = [
    MonitorKind::Composition,
    MonitorKind::Preview,
    MonitorKind::Layer { layer: None },
    MonitorKind::Group { group: None },
];

// ---- What a panel is ----

/// What a panel id stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Panel {
    Inspector(Inspected),
    Library(Browsed),
    Monitor(MonitorKind),
}

impl Panel {
    /// The panel with id `id`: a fixed one by its name, a monitor by the layout's list of them.
    pub fn of(id: &str, layout: &Layout) -> Option<Self> {
        Some(match id {
            "clip" => Self::Inspector(Inspected::Clip),
            "layer" => Self::Inspector(Inspected::Layer),
            "group" => Self::Inspector(Inspected::Group),
            "composition" => Self::Inspector(Inspected::Composition),
            "dashboard" => Self::Inspector(Inspected::Dashboard),
            "mappings" => Self::Inspector(Inspected::Mappings),
            "files" => Self::Library(Browsed::Media),
            "generators" => Self::Library(Browsed::Generators),
            "effects" => Self::Library(Browsed::Effects),
            _ => Self::Monitor(
                layout
                    .monitors
                    .iter()
                    .find(|monitor| monitor.id == id)?
                    .kind
                    .clone(),
            ),
        })
    }
}

/// The id of the panel of an inspector tab.
pub fn inspector_id(tab: Inspected) -> &'static str {
    PANELS[tab.index() as usize]
}

/// The id of the panel of a library tab.
pub fn library_id(tab: Browsed) -> &'static str {
    PANELS[6 + tab.index() as usize]
}

/// The key of the name of a fixed panel.
pub fn title_key(id: &str) -> &'static str {
    match id {
        "clip" => "vj.inspector.clip",
        "layer" => "vj.inspector.layer",
        "group" => "vj.inspector.group",
        "composition" => "vj.inspector.composition",
        "dashboard" => "vj.dashboard.title",
        "mappings" => "vj.inspector.mappings",
        "files" => "vj.media",
        "generators" => "vj.browser.generators",
        _ => "vj.effects",
    }
}

/// The key of the name of a kind of monitor.
pub fn kind_key(kind: &MonitorKind) -> &'static str {
    match kind {
        MonitorKind::Composition => "vj.composition",
        MonitorKind::Preview => "vj.preview",
        MonitorKind::Layer { .. } => "vj.inspector.layer",
        MonitorKind::Group { .. } => "vj.inspector.group",
        MonitorKind::Screen { .. } => "vj.monitor.screen",
    }
}

/// The name of a kind of monitor; a screen takes the name of its screen when the project has it.
pub fn kind_word(kind: &MonitorKind, screens: &[VideoScreen]) -> Word {
    if let MonitorKind::Screen { screen } = kind
        && let Some(found) = screens.iter().find(|s| s.id == *screen)
    {
        return Word::raw(&found.name);
    }
    Word::key(kind_key(kind))
}

/// What the tab of a panel says: a fixed panel's key, or a monitor's title with the name of what it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Title {
    Key(&'static str),
    Monitor(Word),
}

pub fn title(id: &str, layout: &Layout, screens: &[VideoScreen]) -> Title {
    match Panel::of(id, layout) {
        Some(Panel::Monitor(kind)) => Title::Monitor(kind_word(&kind, screens)),
        Some(_) => Title::Key(title_key(id)),
        None => Title::Monitor(Word::raw(id)),
    }
}

// ---- Where the panels are ----

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// What a leaf of the dock holds: the deck, or a group of tabbed panels.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Deck,
    Group { panels: Vec<String>, active: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Leaf {
    /// The id of the tab group, or `"deck"`.
    pub id: String,
    pub rect: Rect,
    pub body: Body,
}

/// A splitter: between child `at` and the one after it, in split number `split` of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Sash {
    pub split: usize,
    pub at: usize,
    pub row: bool,
    pub rect: Rect,
}

/// A split of the tree, with what dragging one of its splitters needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    pub id: String,
    pub sizes: Vec<f32>,
    /// The least of each child along the split, in px.
    pub mins: Vec<f32>,
    /// The room the children share, in px: the split less its gaps.
    pub free: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub leaves: Vec<Leaf>,
    pub sashes: Vec<Sash>,
    pub splits: Vec<Split>,
}

/// The widths (or heights) of children of the shares `shares` in `free` px: each at least its minimum, the others
/// keeping their proportions. When the minimums do not fit they are scaled down together.
pub fn distribute(free: f32, shares: &[f32], mins: &[f32]) -> Vec<f32> {
    let n = shares.len();
    let wanted: f32 = mins.iter().sum();
    if n == 0 {
        return Vec::new();
    }
    if wanted >= free {
        return mins
            .iter()
            .map(|min| {
                if wanted > 0.0 {
                    min * free / wanted
                } else {
                    free / n as f32
                }
            })
            .collect();
    }
    let mut held = vec![false; n];
    let mut out = vec![0.0; n];
    loop {
        let kept: f32 = (0..n).filter(|&i| held[i]).map(|i| mins[i]).sum();
        let total: f32 = (0..n).filter(|&i| !held[i]).map(|i| shares[i]).sum();
        let loose = held.iter().filter(|held| !**held).count();
        let mut again = false;
        for i in 0..n {
            if held[i] {
                continue;
            }
            let part = if total > 0.0 {
                shares[i] / total
            } else {
                1.0 / loose as f32
            };
            out[i] = (free - kept) * part;
            if out[i] < mins[i] {
                held[i] = true;
                again = true;
            }
        }
        if !again || loose == 0 {
            break;
        }
    }
    for i in (0..n).filter(|&i| held[i]) {
        out[i] = mins[i];
    }
    out
}

fn node_id(node: &Node) -> &str {
    match node {
        Node::Deck => DECK,
        Node::Tabs { id, .. } | Node::Split { id, .. } => id,
    }
}

impl Plan {
    /// Where everything goes in a dock of `w` by `h` px.
    pub fn of(state: &State, w: f32, h: f32) -> Self {
        Self::with(state, w, h, None)
    }

    /// As [`Self::of`], with the shares of the split `live.0` taken to be `live.1` (a splitter being dragged).
    pub fn with(state: &State, w: f32, h: f32, live: Option<(&str, &[f32])>) -> Self {
        let mut plan = Self::default();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
        place(&state.current.root, rect, state, live, &mut plan);
        plan
    }

    /// The least size of the whole dock, in px, below which the panels no longer have their own minimum.
    pub fn least(state: &State) -> (f32, f32) {
        let (w, h) = state
            .mins
            .get(node_id(&state.current.root))
            .copied()
            .unwrap_or_default();
        (w as f32, h as f32)
    }

    /// The shares of the split of sash `sash` after the sash is moved by `delta` px from where `from` (the shares
    /// when it was taken) had it, with neither neighbour left under its minimum.
    pub fn dragged(&self, sash: usize, from: &[f32], delta: f32) -> Option<(String, Vec<f32>)> {
        let sash = self.sashes.get(sash)?;
        let split = self.splits.get(sash.split)?;
        let i = sash.at;
        if from.len() != split.sizes.len() || i + 1 >= from.len() {
            return None;
        }
        let free = split.free.max(1.0);
        let low = split.mins[i] / free - from[i];
        let high = from[i + 1] - split.mins[i + 1] / free;
        let by = if low > high {
            0.0
        } else {
            (delta / free).clamp(low, high)
        };
        let sizes = from
            .iter()
            .enumerate()
            .map(|(k, share)| match k {
                _ if k == i => share + by,
                _ if k == i + 1 => share - by,
                _ => *share,
            })
            .collect();
        Some((split.id.clone(), sizes))
    }
}

fn place(node: &Node, rect: Rect, state: &State, live: Option<(&str, &[f32])>, plan: &mut Plan) {
    match node {
        Node::Deck => plan.leaves.push(Leaf {
            id: DECK.to_owned(),
            rect,
            body: Body::Deck,
        }),
        Node::Tabs { id, panels, active } => plan.leaves.push(Leaf {
            id: id.clone(),
            rect,
            body: Body::Group {
                panels: panels.clone(),
                active: *active,
            },
        }),
        Node::Split {
            id,
            dir,
            children,
            sizes,
        } => {
            let row = *dir == Dir::Row;
            let gap = state.gap as f32;
            let total = if row { rect.w } else { rect.h };
            let free = (total - gap * children.len().saturating_sub(1) as f32).max(1.0);
            let sizes = match live {
                Some((split, shares)) if split == id && shares.len() == children.len() => {
                    shares.to_vec()
                }
                _ => sizes.clone(),
            };
            let mins: Vec<f32> = children
                .iter()
                .map(|child| {
                    let (w, h) = state.mins.get(node_id(child)).copied().unwrap_or_default();
                    (if row { w } else { h }) as f32
                })
                .collect();
            let px = distribute(free, &sizes, &mins);
            let split = plan.splits.len();
            plan.splits.push(Split {
                id: id.clone(),
                sizes: sizes.clone(),
                mins,
                free,
            });
            let mut at = if row { rect.x } else { rect.y };
            for (i, (child, size)) in children.iter().zip(&px).enumerate() {
                if i > 0 {
                    let rect = if row {
                        Rect {
                            x: at,
                            y: rect.y,
                            w: gap,
                            h: rect.h,
                        }
                    } else {
                        Rect {
                            x: rect.x,
                            y: at,
                            w: rect.w,
                            h: gap,
                        }
                    };
                    plan.sashes.push(Sash {
                        split,
                        at: i - 1,
                        row,
                        rect,
                    });
                    at += gap;
                }
                let part = if row {
                    Rect {
                        x: at,
                        y: rect.y,
                        w: *size,
                        h: rect.h,
                    }
                } else {
                    Rect {
                        x: rect.x,
                        y: at,
                        w: rect.w,
                        h: *size,
                    }
                };
                place(child, part, state, live, plan);
                at += size;
            }
        }
    }
}

// ---- Dropping a tab ----

/// Where a pointer at `(x, y)` in a target of `w` by `h` px would drop a tab: the nearest edge, or the centre when it
/// is not within a quarter of one and the target takes tabs (the deck does not).
pub fn zone_at(w: f32, h: f32, x: f32, y: f32, centre: bool) -> Zone {
    let edges = [
        (Zone::Left, x / w.max(1.0)),
        (Zone::Right, (w - x) / w.max(1.0)),
        (Zone::Top, y / h.max(1.0)),
        (Zone::Bottom, (h - y) / h.max(1.0)),
    ];
    let (zone, near) = edges
        .into_iter()
        .reduce(|best, edge| if edge.1 < best.1 { edge } else { best })
        .unwrap_or((Zone::Center, 0.0));
    if centre && near >= EDGE {
        Zone::Center
    } else {
        zone
    }
}

/// The part of a target of `w` by `h` px a drop in `zone` takes: all of it for the centre, else its half.
pub fn zone_rect(zone: Zone, w: f32, h: f32) -> Rect {
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        w,
        h,
    };
    match zone {
        Zone::Center => whole,
        Zone::Left => Rect {
            w: w / 2.0,
            ..whole
        },
        Zone::Right => Rect {
            x: w / 2.0,
            w: w / 2.0,
            ..whole
        },
        Zone::Top => Rect {
            h: h / 2.0,
            ..whole
        },
        Zone::Bottom => Rect {
            y: h / 2.0,
            h: h / 2.0,
            ..whole
        },
    }
}

/// The number of a zone, for the screen.
pub fn zone_index(zone: Zone) -> i32 {
    match zone {
        Zone::Center => 0,
        Zone::Left => 1,
        Zone::Right => 2,
        Zone::Top => 3,
        Zone::Bottom => 4,
    }
}

pub fn zone_from_index(index: i32) -> Option<Zone> {
    Some(match index {
        0 => Zone::Center,
        1 => Zone::Left,
        2 => Zone::Right,
        3 => Zone::Top,
        4 => Zone::Bottom,
        _ => return None,
    })
}

// ---- What the user asks of the layout ----

/// One operation of the layout (`App::vj_layout_*`), each answering with the whole state.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Activate {
        group: String,
        index: usize,
    },
    Close(String),
    Open(String, Option<MonitorKind>),
    Move {
        panel: String,
        target: Target,
    },
    Reorder {
        group: String,
        from: usize,
        to: usize,
    },
    Resize {
        split: String,
        sizes: Vec<f32>,
    },
    Equalize(String),
    SetMonitor {
        id: String,
        kind: MonitorKind,
    },
    Apply(String),
    Save(String),
    Delete(String),
    Reset,
}

impl Op {
    pub fn run(&self, app: &App) -> xhape_project::Result<State> {
        match self {
            Self::Activate { group, index } => app.vj_layout_activate(group, *index),
            Self::Close(panel) => app.vj_layout_close(panel),
            Self::Open(panel, kind) => app.vj_layout_open(panel, kind.clone()),
            Self::Move { panel, target } => app.vj_layout_move(panel, target),
            Self::Reorder { group, from, to } => app.vj_layout_reorder(group, *from, *to),
            Self::Resize { split, sizes } => app.vj_layout_resize(split, sizes.clone()),
            Self::Equalize(split) => app.vj_layout_equalize(split),
            Self::SetMonitor { id, kind } => app.vj_layout_set_monitor(id, kind.clone()),
            Self::Apply(id) => app.vj_layout_apply(id),
            Self::Save(name) => app.vj_layout_save(name),
            Self::Delete(id) => app.vj_layout_delete(id),
            Self::Reset => app.vj_layout_reset(),
        }
    }
}

fn groups(node: &Node, out: &mut Vec<(String, Vec<String>, usize)>) {
    match node {
        Node::Tabs { id, panels, active } => out.push((id.clone(), panels.clone(), *active)),
        Node::Split { children, .. } => children.iter().for_each(|child| groups(child, out)),
        Node::Deck => {}
    }
}

/// The tab groups of the layout, in the order they are drawn: id, panels and the place of the active one.
pub fn tab_groups(layout: &Layout) -> Vec<(String, Vec<String>, usize)> {
    let mut out = Vec::new();
    groups(&layout.root, &mut out);
    out
}

/// The ids of the panels that are open.
pub fn open_panels(layout: &Layout) -> Vec<String> {
    tab_groups(layout)
        .into_iter()
        .flat_map(|(_, panels, _)| panels)
        .collect()
}

/// What dropping the tab of `panel` on the tab at `index` of the group `group` does: it takes that place when it
/// is already of the group, else it joins the group.
pub fn drop_on_tab(layout: &Layout, panel: &str, group: &str, index: usize) -> Option<Op> {
    let (_, panels, _) = tab_groups(layout)
        .into_iter()
        .find(|(id, ..)| id == group)?;
    match panels.iter().position(|p| p == panel) {
        Some(from) if from == index => None,
        Some(from) => Some(Op::Reorder {
            group: group.to_owned(),
            from,
            to: index.min(panels.len() - 1),
        }),
        None => Some(Op::Move {
            panel: panel.to_owned(),
            target: Target {
                node: group.to_owned(),
                zone: Zone::Center,
            },
        }),
    }
}

/// Whether dropping the tab of `panel` on the body of `node` in `zone` is allowed in a dock of `w` by `h` px: the
/// layout takes it, and every panel keeps its minimum size afterwards.
pub fn drop_fits(layout: &Layout, panel: &str, node: &str, zone: Zone, w: f32, h: f32) -> bool {
    let mut after = layout.clone();
    let target = Target {
        node: node.to_owned(),
        zone,
    };
    if after.move_panel(panel, &target).is_err() {
        return false;
    }
    let (least_w, least_h) = min_size(&after.root);
    // Rearranging a layout that is already too tight for the dock is not made worse by it.
    let (now_w, now_h) = min_size(&layout.root);
    (least_w as f32 <= w || least_w <= now_w) && (least_h as f32 <= h || least_h <= now_h)
}

/// What dropping the tab of `panel` on the body of `node` (a group or the deck) in `zone` does.
pub fn drop_on_body(panel: &str, node: &str, zone: Zone) -> Op {
    Op::Move {
        panel: panel.to_owned(),
        target: Target {
            node: node.to_owned(),
            zone,
        },
    }
}

/// What asking for the panel `panel` to be shown does: bring its tab forward, or (with `open`) open it again.
pub fn show(layout: &Layout, panel: &str, open: bool) -> Option<Op> {
    match tab_groups(layout)
        .into_iter()
        .find_map(|(group, panels, active)| {
            let index = panels.iter().position(|p| p == panel)?;
            Some((group, index, index == active))
        }) {
        Some((_, _, true)) => None,
        Some((group, index, false)) => Some(Op::Activate { group, index }),
        None => open.then(|| Op::Open(panel.to_owned(), None)),
    }
}

// ---- The View menu ----

/// What the View menu lists of the dock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Menu {
    /// Whether each of [`PANELS`] is open.
    pub open: Vec<bool>,
    /// No monitor can be added.
    pub full: bool,
    /// The ids of the built-in layouts, and the ids and names of the saved ones.
    pub factory: Vec<&'static str>,
    pub saved: Vec<(String, String)>,
}

pub fn menu(state: &State) -> Menu {
    let open = open_panels(&state.current);
    Menu {
        open: PANELS
            .iter()
            .map(|panel| open.iter().any(|id| id == panel))
            .collect(),
        full: state.current.monitors.len() >= xhape_project::vj_layout::MAX_MONITORS,
        factory: state.factory.iter().map(|f| f.id).collect(),
        saved: state
            .saved
            .iter()
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect(),
    }
}

/// The key of the name of a built-in layout.
pub fn factory_key(id: &str) -> &'static str {
    match id {
        "performance" => "vj.layout.performance",
        "monitors" => "vj.layout.monitors",
        _ => "vj.layout.default",
    }
}

// ---- What a monitor shows ----

/// What a monitor draws now.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Composition,
    Preview(String),
    Layer(String),
    Group(String),
    Screen(String),
}

/// What the screen follows: the clip, layer and group the inspector is on.
#[derive(Debug, Clone, Copy, Default)]
pub struct Following<'a> {
    pub clip: Option<&'a str>,
    pub layer: Option<&'a str>,
    pub group: Option<&'a str>,
}

/// A monitor made of what it is set to show and what is selected.
#[derive(Debug, Clone, PartialEq)]
pub struct Feed {
    /// What it draws; `None` while there is nothing to draw (what it says then is `empty`).
    pub source: Option<Source>,
    pub caption: Word,
    pub empty: Word,
}

pub fn feed(kind: &MonitorKind, project: &Project, follow: &Following<'_>) -> Feed {
    let vj = &project.vj;
    let screens = mapping::screens(&project.output.screens);
    let made = |source: Option<Source>, caption: Word, empty: &str| Feed {
        source,
        caption,
        empty: Word::key(empty),
    };
    match kind {
        MonitorKind::Composition => made(
            Some(Source::Composition),
            Word::key("vj.composition"),
            "vj.previewEmpty",
        ),
        MonitorKind::Preview => made(
            follow.clip.map(|clip| Source::Preview(clip.to_owned())),
            Word::key("vj.preview"),
            "vj.previewEmpty",
        ),
        MonitorKind::Layer { layer } => {
            let id = layer.as_deref().or(follow.layer);
            let found = id.and_then(|id| vj.layers.iter().position(|l| l.id == id));
            made(
                found.map(|at| Source::Layer(vj.layers[at].id.clone())),
                found.map_or(Word::key("vj.inspector.layer"), |at| layer_word(vj, at)),
                "vj.inspector.noLayer",
            )
        }
        MonitorKind::Group { group } => {
            let id = group.as_deref().or(follow.group);
            let found = id.and_then(|id| vj.groups.iter().position(|g| g.id == id));
            made(
                found.map(|at| Source::Group(vj.groups[at].id.clone())),
                found.map_or(Word::key("vj.inspector.group"), |at| group_word(vj, at)),
                "vj.inspector.noGroup",
            )
        }
        MonitorKind::Screen { screen } => {
            let found = screens.iter().find(|s| s.id == *screen);
            made(
                found.map(|s| Source::Screen(s.id.clone())),
                found.map_or(Word::key("vj.monitor.screen"), |s| Word::raw(&s.name)),
                "vj.monitor.screenMissing",
            )
        }
    }
}

fn layer_word(vj: &Vj, at: usize) -> Word {
    vj.layers[at]
        .name
        .as_ref()
        .map_or(Word::with("vj.layer.default", at + 1), Word::raw)
}

fn group_word(vj: &Vj, at: usize) -> Word {
    vj.groups[at]
        .name
        .as_ref()
        .map_or(Word::with("vj.group.default", at + 1), Word::raw)
}

/// A row of the gear menu of a monitor.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Heading(Word),
    Rule,
    /// Shows `0`; ticked when it is what the monitor shows now.
    Show(Word, MonitorKind, bool),
    /// Gives the monitors of the row equal widths.
    Equalize(String),
}

/// The gear menu of the monitor `id` showing `kind`: what to show, the screens, and for a layer or a group which
/// one (or the selection), and equal widths when it shares a row with another monitor.
pub fn gear(id: &str, kind: &MonitorKind, project: &Project, state: &State) -> Vec<Line> {
    let vj = &project.vj;
    let same =
        |a: &MonitorKind, b: &MonitorKind| std::mem::discriminant(a) == std::mem::discriminant(b);
    let mut lines = vec![Line::Heading(Word::key("vj.monitor.show"))];
    lines.extend(
        KINDS
            .iter()
            .map(|next| Line::Show(Word::key(kind_key(next)), next.clone(), same(next, kind))),
    );
    lines.extend([Line::Rule, Line::Heading(Word::key("vj.monitor.screens"))]);
    for screen in mapping::screens(&project.output.screens) {
        let on = *kind
            == MonitorKind::Screen {
                screen: screen.id.clone(),
            };
        lines.push(Line::Show(
            Word::raw(&screen.name),
            MonitorKind::Screen { screen: screen.id },
            on,
        ));
    }
    match kind {
        MonitorKind::Layer { layer } => {
            lines.extend([
                Line::Rule,
                Line::Show(
                    Word::key("vj.monitor.follow"),
                    MonitorKind::Layer { layer: None },
                    layer.is_none(),
                ),
            ]);
            for at in (0..vj.layers.len()).rev() {
                let own = Some(vj.layers[at].id.clone());
                lines.push(Line::Show(
                    layer_word(vj, at),
                    MonitorKind::Layer { layer: own.clone() },
                    *layer == own,
                ));
            }
        }
        MonitorKind::Group { group } => {
            lines.extend([
                Line::Rule,
                Line::Show(
                    Word::key("vj.monitor.follow"),
                    MonitorKind::Group { group: None },
                    group.is_none(),
                ),
            ]);
            for at in 0..vj.groups.len() {
                let own = Some(vj.groups[at].id.clone());
                lines.push(Line::Show(
                    group_word(vj, at),
                    MonitorKind::Group { group: own.clone() },
                    *group == own,
                ));
            }
        }
        _ => {}
    }
    if let Some(row) = state.row_of.get(id) {
        lines.extend([Line::Rule, Line::Equalize(row.clone())]);
    }
    lines
}

impl Line {
    /// What choosing the row does, for the monitor `id`.
    pub fn op(&self, id: &str) -> Option<Op> {
        match self {
            Self::Show(_, kind, _) => Some(Op::SetMonitor {
                id: id.to_owned(),
                kind: kind.clone(),
            }),
            Self::Equalize(split) => Some(Op::Equalize(split.clone())),
            Self::Heading(_) | Self::Rule => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vj_view::presets::Ask;
    use xhape_core::FrameRate;
    use xhape_project::ProjectMode;
    use xhape_project::vj_layout::{Store, factory};

    fn state_of(id: &str) -> State {
        Store {
            current: factory(id).unwrap(),
            ..Store::default()
        }
        .state()
    }

    fn leaf<'a>(plan: &'a Plan, panel: &str) -> &'a Leaf {
        plan.leaves
            .iter()
            .find(|leaf| matches!(&leaf.body, Body::Group { panels, .. } if panels.iter().any(|p| p == panel)))
            .unwrap()
    }

    fn overlap(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w - 0.01
            && b.x < a.x + a.w - 0.01
            && a.y < b.y + b.h - 0.01
            && b.y < a.y + a.h - 0.01
    }

    #[test]
    fn the_default_layout_should_fill_the_dock_without_overlap() {
        let state = state_of("default");
        let plan = Plan::of(&state, 1600.0, 900.0);
        // The deck, two monitors, the inspectors and the browsers.
        assert_eq!(plan.leaves.len(), 5);
        let total: f32 = plan.leaves.iter().map(|l| l.rect.w * l.rect.h).sum();
        let gaps: f32 = plan.sashes.iter().map(|s| s.rect.w * s.rect.h).sum();
        // What the leaves and the splitters take is the dock, less the corners the gaps cross.
        assert!((total + gaps - 1600.0 * 900.0).abs() < 1600.0 * 900.0 * 0.01);
        for (i, a) in plan.leaves.iter().enumerate() {
            for b in &plan.leaves[i + 1..] {
                assert!(!overlap(&a.rect, &b.rect), "{} over {}", a.id, b.id);
            }
        }
        let deck = plan.leaves.iter().find(|l| l.body == Body::Deck).unwrap();
        let inspectors = leaf(&plan, "clip");
        assert!(
            deck.rect.y < inspectors.rect.y,
            "the deck is over the inspectors"
        );
        assert!(leaf(&plan, "files").rect.x > inspectors.rect.x);
    }

    #[test]
    fn a_drop_that_would_squeeze_a_panel_under_its_minimum_should_be_refused() {
        let state = state_of("monitors");
        let layout = &state.current;
        let panel = open_panels(layout).into_iter().next().unwrap();
        let (group, ..) = tab_groups(layout)
            .into_iter()
            .find(|(_, panels, _)| !panels.contains(&panel))
            .unwrap();
        let (least_w, least_h) = Plan::least(&state);
        let (w, h) = (least_w + 2000.0, least_h + 2000.0);
        assert!(drop_fits(layout, &panel, &group, Zone::Right, w, h));
        let tight = tab_groups(layout).into_iter().any(|(node, ..)| {
            [Zone::Left, Zone::Right, Zone::Top, Zone::Bottom]
                .into_iter()
                .any(|zone| !drop_fits(layout, &panel, &node, zone, least_w, least_h))
        });
        assert!(tight, "a dock with no room left refuses some split");
        assert!(!drop_fits(layout, &panel, DECK, Zone::Center, w, h));
    }

    #[test]
    fn a_panel_should_never_be_given_less_than_its_minimum() {
        let state = state_of("monitors");
        for (w, h) in [(1600.0, 900.0), (1100.0, 700.0)] {
            let plan = Plan::of(&state, w, h);
            for leaf in &plan.leaves {
                let (min_w, min_h) = state.mins[&leaf.id];
                assert!(leaf.rect.w + 0.5 >= min_w as f32 || w < Plan::least(&state).0);
                assert!(leaf.rect.h + 0.5 >= min_h as f32 || h < Plan::least(&state).1);
            }
        }
    }

    #[test]
    fn a_dock_too_small_for_its_minimums_should_squeeze_them_together() {
        let state = state_of("monitors");
        let plan = Plan::of(&state, 500.0, 400.0);
        for leaf in &plan.leaves {
            assert!(leaf.rect.x >= 0.0 && leaf.rect.x + leaf.rect.w <= 500.5);
            assert!(leaf.rect.y >= 0.0 && leaf.rect.y + leaf.rect.h <= 400.5);
            assert!(leaf.rect.w > 0.0 && leaf.rect.h > 0.0);
        }
    }

    #[test]
    fn shares_should_be_kept_unless_a_minimum_says_otherwise() {
        assert_eq!(
            distribute(100.0, &[0.5, 0.5], &[10.0, 10.0]),
            vec![50.0, 50.0]
        );
        let out = distribute(100.0, &[0.9, 0.1], &[10.0, 30.0]);
        assert_eq!(out, vec![70.0, 30.0]);
        let out = distribute(100.0, &[0.1, 0.1, 0.8], &[30.0, 30.0, 10.0]);
        assert!((out.iter().sum::<f32>() - 100.0).abs() < 0.01);
        assert!(out[0] >= 30.0 && out[1] >= 30.0);
        assert_eq!(
            distribute(50.0, &[0.5, 0.5], &[40.0, 40.0]),
            vec![25.0, 25.0]
        );
        assert!(distribute(10.0, &[], &[]).is_empty());
    }

    #[test]
    fn a_splitter_should_move_by_what_the_pointer_did_and_stop_at_a_minimum() {
        let state = state_of("default");
        let plan = Plan::of(&state, 1600.0, 900.0);
        // The first sash is the root's: the column of the deck row over the inspectors.
        let sash = root_sash(&state, &plan);
        let split = &plan.splits[plan.sashes[sash].split];
        let from = split.sizes.clone();
        let (id, moved) = plan.dragged(sash, &from, 90.0).unwrap();
        assert_eq!(id, split.id);
        assert!((moved[0] - from[0] - 90.0 / split.free).abs() < 1e-4);
        assert!((moved.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        // Far down: the inspectors keep their minimum.
        let (_, far) = plan.dragged(sash, &from, 10_000.0).unwrap();
        let least = state.mins[node_id_of(&state, 1)].1 as f32;
        assert!((far[1] * split.free - least).abs() < 0.5, "{far:?}");
        let (_, far) = plan.dragged(sash, &from, -10_000.0).unwrap();
        assert!(far[0] * split.free + 0.5 >= split.mins[0]);
        assert!(plan.dragged(99, &from, 1.0).is_none());
    }

    fn root_sash(state: &State, plan: &Plan) -> usize {
        let root = node_id(&state.current.root);
        plan.sashes
            .iter()
            .position(|s| plan.splits[s.split].id == root)
            .unwrap()
    }

    fn node_id_of(state: &State, child: usize) -> &str {
        match &state.current.root {
            Node::Split { children, .. } => node_id(&children[child]),
            node => node_id(node),
        }
    }

    #[test]
    fn a_live_drag_should_show_in_the_plan_without_touching_the_state() {
        let state = state_of("default");
        let plan = Plan::of(&state, 1600.0, 900.0);
        let sash = root_sash(&state, &plan);
        let split = plan.splits[plan.sashes[sash].split].clone();
        let (id, moved) = plan.dragged(sash, &split.sizes, 100.0).unwrap();
        let live = Plan::with(&state, 1600.0, 900.0, Some((&id, &moved)));
        let inspectors = |plan: &Plan| leaf(plan, "clip").rect.y;
        assert!((inspectors(&live) - inspectors(&plan) - 100.0).abs() < 1.0);
    }

    #[test]
    fn the_edge_nearest_the_pointer_should_take_the_drop_unless_the_middle_does() {
        assert_eq!(zone_at(400.0, 200.0, 10.0, 100.0, true), Zone::Left);
        assert_eq!(zone_at(400.0, 200.0, 390.0, 100.0, true), Zone::Right);
        assert_eq!(zone_at(400.0, 200.0, 200.0, 5.0, true), Zone::Top);
        assert_eq!(zone_at(400.0, 200.0, 200.0, 195.0, true), Zone::Bottom);
        assert_eq!(zone_at(400.0, 200.0, 200.0, 100.0, true), Zone::Center);
        // The deck takes no tabs: its middle goes to the nearest edge.
        assert_ne!(zone_at(400.0, 200.0, 200.0, 100.0, false), Zone::Center);
        assert_eq!(
            zone_rect(Zone::Right, 400.0, 200.0),
            Rect {
                x: 200.0,
                y: 0.0,
                w: 200.0,
                h: 200.0
            }
        );
        assert_eq!(zone_rect(Zone::Center, 400.0, 200.0).w, 400.0);
        for zone in [
            Zone::Center,
            Zone::Left,
            Zone::Right,
            Zone::Top,
            Zone::Bottom,
        ] {
            assert_eq!(zone_from_index(zone_index(zone)), Some(zone));
        }
        assert_eq!(zone_from_index(9), None);
    }

    #[test]
    fn a_tab_dropped_in_its_own_strip_should_reorder_and_in_another_should_join() {
        let layout = state_of("default").current;
        let group = tab_groups(&layout)
            .into_iter()
            .find(|(_, panels, _)| panels[0] == "clip")
            .unwrap()
            .0;
        assert_eq!(
            drop_on_tab(&layout, "clip", &group, 3),
            Some(Op::Reorder {
                group: group.clone(),
                from: 0,
                to: 3
            })
        );
        assert_eq!(drop_on_tab(&layout, "clip", &group, 0), None);
        let other = tab_groups(&layout)
            .into_iter()
            .find(|(_, panels, _)| panels[0] == "files")
            .unwrap()
            .0;
        assert_eq!(
            drop_on_tab(&layout, "clip", &other, 1),
            Some(Op::Move {
                panel: "clip".into(),
                target: Target {
                    node: other,
                    zone: Zone::Center
                }
            })
        );
        assert_eq!(drop_on_tab(&layout, "clip", "nowhere", 0), None);
    }

    #[test]
    fn showing_a_panel_should_bring_its_tab_forward_or_open_it() {
        let mut layout = state_of("default").current;
        assert_eq!(show(&layout, "clip", true), None, "the first tab is up");
        let Some(Op::Activate { index, .. }) = show(&layout, "layer", false) else {
            panic!("the Layer tab is behind the Clip one");
        };
        assert_eq!(index, 1);
        layout.close_panel("dashboard").unwrap();
        assert_eq!(show(&layout, "dashboard", false), None);
        assert_eq!(
            show(&layout, "dashboard", true),
            Some(Op::Open("dashboard".into(), None))
        );
    }

    #[test]
    fn the_menu_should_say_which_panels_are_open() {
        let mut state = state_of("default");
        let all = menu(&state);
        assert!(all.open.iter().all(|open| *open));
        assert_eq!(all.factory, ["default", "performance", "monitors"]);
        assert!(!all.full);
        state.current.close_panel("effects").unwrap();
        let menu = menu(&state);
        assert!(!menu.open[8] && menu.open[7]);
        assert_eq!(PANELS[inspector_id_index()], "dashboard");
        assert_eq!(inspector_id(Inspected::Mappings), "mappings");
        assert_eq!(library_id(Browsed::Effects), "effects");
        assert_eq!(factory_key("monitors"), "vj.layout.monitors");
    }

    fn inspector_id_index() -> usize {
        Inspected::Dashboard.index() as usize
    }

    #[test]
    fn a_panel_should_be_known_by_its_id_and_a_monitor_by_the_layout() {
        let layout = state_of("default").current;
        assert_eq!(
            Panel::of("clip", &layout),
            Some(Panel::Inspector(Inspected::Clip))
        );
        assert_eq!(
            Panel::of("effects", &layout),
            Some(Panel::Library(Browsed::Effects))
        );
        let id = &layout.monitors[0].id;
        assert_eq!(
            Panel::of(id, &layout),
            Some(Panel::Monitor(MonitorKind::Composition))
        );
        assert_eq!(Panel::of("monitor:nope", &layout), None);
        assert_eq!(title("clip", &layout, &[]), Title::Key("vj.inspector.clip"));
        assert_eq!(
            title(id, &layout, &[]),
            Title::Monitor(Word::key("vj.composition"))
        );
    }

    fn vj_project() -> Project {
        let (_scratch, app) = scratch_app();
        app.project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap()
            .project
    }

    #[test]
    fn a_monitor_should_draw_what_it_is_set_to_or_what_is_selected() {
        let project = vj_project();
        let layer = project.vj.layers[0].id.clone();
        let none = Following::default();
        assert_eq!(
            feed(&MonitorKind::Composition, &project, &none).source,
            Some(Source::Composition)
        );
        assert_eq!(feed(&MonitorKind::Preview, &project, &none).source, None);
        let clip = Following {
            clip: Some("c1"),
            ..none
        };
        assert_eq!(
            feed(&MonitorKind::Preview, &project, &clip).source,
            Some(Source::Preview("c1".into()))
        );
        // A layer monitor follows the selection, or stays on the layer it was set to.
        let any = MonitorKind::Layer { layer: None };
        assert_eq!(feed(&any, &project, &none).source, None);
        assert_eq!(
            feed(&any, &project, &none).empty,
            Word::key("vj.inspector.noLayer")
        );
        let selected = Following {
            layer: Some(&layer),
            ..none
        };
        assert_eq!(
            feed(&any, &project, &selected).source,
            Some(Source::Layer(layer.clone()))
        );
        let own = MonitorKind::Layer {
            layer: Some(layer.clone()),
        };
        assert_eq!(
            feed(&own, &project, &none).source,
            Some(Source::Layer(layer))
        );
        // A screen that is not in the project shows nothing and says so.
        let gone = MonitorKind::Screen {
            screen: "gone".into(),
        };
        let missing = feed(&gone, &project, &none);
        assert_eq!(
            (missing.source, missing.empty),
            (None, Word::key("vj.monitor.screenMissing"))
        );
        let main = MonitorKind::Screen {
            screen: mapping::MAIN_SCREEN.into(),
        };
        assert_eq!(
            feed(&main, &project, &none).source,
            Some(Source::Screen(mapping::MAIN_SCREEN.into()))
        );
        assert_eq!(feed(&main, &project, &none).caption, Word::raw("Screen 1"));
    }

    #[test]
    fn the_gear_should_offer_what_to_show_and_equal_widths_for_a_row() {
        let project = vj_project();
        let state = state_of("monitors");
        let monitor = state.current.monitors[0].clone();
        let lines = gear(&monitor.id, &monitor.kind, &project, &state);
        assert_eq!(lines[0], Line::Heading(Word::key("vj.monitor.show")));
        let shown: Vec<_> = lines
            .iter()
            .filter_map(|line| match line {
                Line::Show(_, kind, true) => Some(kind.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(shown, [MonitorKind::Composition]);
        assert!(
            lines.iter().any(|l| matches!(l, Line::Equalize(_))),
            "the four monitors share a row"
        );
        let mut solo = state_of("default");
        solo.row_of.clear();
        let monitor = solo.current.monitors[0].clone();
        let lines = gear(&monitor.id, &monitor.kind, &project, &solo);
        assert!(!lines.iter().any(|l| matches!(l, Line::Equalize(_))));
        // A layer monitor lists the layers and a way to follow the selection.
        let layer = MonitorKind::Layer { layer: None };
        let lines = gear("m", &layer, &project, &solo);
        assert!(
            lines.iter().any(
                |l| matches!(l, Line::Show(w, _, true) if *w == Word::key("vj.monitor.follow"))
            )
        );
        let op = Line::Show(Word::raw("x"), MonitorKind::Preview, false).op("m");
        assert_eq!(
            op,
            Some(Op::SetMonitor {
                id: "m".into(),
                kind: MonitorKind::Preview
            })
        );
        assert_eq!(Line::Rule.op("m"), None);
    }

    fn scratch_app() -> (tempfile::TempDir, App) {
        let scratch = tempfile::tempdir().unwrap();
        let app = App::new(crate::Paths {
            data: scratch.path().join("data"),
            logs: scratch.path().join("logs"),
            cache: scratch.path().join("cache"),
        });
        (scratch, app)
    }

    #[test]
    fn the_operations_should_reach_the_file_and_come_back_the_same() {
        let (_scratch, app) = scratch_app();
        let state = app.vj_layout_get().unwrap();
        assert_eq!(state.current.monitors.len(), 2);
        // Close, tab, split, resize, open a monitor, save and apply.
        let closed = Op::Close("dashboard".into()).run(&app).unwrap();
        assert!(!open_panels(&closed.current).contains(&"dashboard".to_owned()));
        let group = tab_groups(&closed.current)
            .into_iter()
            .find(|(_, panels, _)| panels[0] == "files")
            .unwrap()
            .0;
        let moved = Op::Move {
            panel: "clip".into(),
            target: Target {
                node: group.clone(),
                zone: Zone::Center,
            },
        }
        .run(&app)
        .unwrap();
        assert!(
            tab_groups(&moved.current)
                .iter()
                .any(|(id, p, _)| *id == group && p.contains(&"clip".to_owned()))
        );
        let split = Op::Move {
            panel: "layer".into(),
            target: Target {
                node: DECK.into(),
                zone: Zone::Right,
            },
        }
        .run(&app)
        .unwrap();
        let Node::Split { id, children, .. } = &split.current.root else {
            panic!("a split")
        };
        let sizes = vec![1.0 / children.len() as f32; children.len()];
        let resized = Op::Resize {
            split: id.clone(),
            sizes: sizes.clone(),
        }
        .run(&app)
        .unwrap();
        let Node::Split { sizes: now, .. } = &resized.current.root else {
            panic!("a split")
        };
        assert_eq!(*now, sizes);
        let opened = Op::Open("monitor".into(), Some(MonitorKind::Group { group: None }))
            .run(&app)
            .unwrap();
        assert_eq!(opened.current.monitors.len(), 3);
        let saved = Op::Save("Mine".into()).run(&app).unwrap();
        assert_eq!(saved.saved.len(), 1);
        // Another run of the app reads the same layout from the file.
        assert_eq!(app.vj_layout_get().unwrap().current, opened.current);
        let reset = Op::Reset.run(&app).unwrap();
        assert_eq!(reset.current.monitors.len(), 2);
        let applied = Op::Apply(saved.saved[0].id.clone()).run(&app).unwrap();
        assert_eq!(applied.current.monitors.len(), 3);
        let factory = Op::Apply("performance".into()).run(&app).unwrap();
        assert_eq!(factory.current.monitors.len(), 3);
        let deleted = Op::Delete(saved.saved[0].id.clone()).run(&app).unwrap();
        assert!(deleted.saved.is_empty());
        // The backend refuses what it cannot do, and the file stays as it was.
        assert!(
            Op::Move {
                panel: "nope".into(),
                target: Target {
                    node: DECK.into(),
                    zone: Zone::Left
                }
            }
            .run(&app)
            .is_err()
        );
        assert_eq!(app.vj_layout_get().unwrap().current, deleted.current);
    }

    #[test]
    fn the_question_for_a_layout_name_should_save_it_through_the_backend() {
        let (_scratch, app) = scratch_app();
        let project = vj_project();
        let ask = Ask::save_layout();
        assert_eq!(
            (ask.title, ask.confirm),
            ("vj.layout.saveTitle", "dialog.save")
        );
        let outcome = ask.run(&app, &project, "  Stage left ").unwrap();
        assert_eq!(
            outcome.saved,
            Some(("vj.layout.saved", "Stage left".to_owned()))
        );
        let saved = outcome.layout.unwrap().saved;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Stage left");
        assert!(ask.run(&app, &project, "   ").is_err());

        let rename = Ask::rename_layout(&saved[0]);
        assert_eq!(rename.value, "Stage left");
        let renamed = rename.run(&app, &project, "Stage right").unwrap();
        let now = renamed.layout.unwrap().saved;
        assert_eq!(
            (now[0].id.as_str(), now[0].name.as_str()),
            (saved[0].id.as_str(), "Stage right")
        );
    }

    #[test]
    fn at_most_the_limit_of_monitors_should_open() {
        let (_scratch, app) = scratch_app();
        let mut last = app.vj_layout_get().unwrap();
        for _ in 0..xhape_project::vj_layout::MAX_MONITORS {
            match Op::Open("monitor".into(), Some(MonitorKind::Preview)).run(&app) {
                Ok(state) => last = state,
                Err(_) => break,
            }
        }
        assert_eq!(
            last.current.monitors.len(),
            xhape_project::vj_layout::MAX_MONITORS
        );
        assert!(menu(&last).full);
        assert!(
            Op::Open("monitor".into(), Some(MonitorKind::Preview))
                .run(&app)
                .is_err()
        );
    }
}
