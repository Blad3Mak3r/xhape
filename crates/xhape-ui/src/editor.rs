//! What the cue editor shows and what its keys mean: the lookup of a key press in the backend's keymap, the
//! menus of the bar, the readout and the output lamps of the faceplate. Slint draws the models built here and
//! says what was pressed; which action a key is and what a lamp says is decided here.

use std::collections::HashMap;

use slint::{ModelRc, VecModel};
use xhape_app::timeline_view::edit::{GridStep, NewTrack};
use xhape_app::timeline_view::rails;
use xhape_app::vj_view::{layout, output, presets};
use xhape_core::{FrameRate, Timecode};
use xhape_engine::output::{OutputInfo, Position};
use xhape_engine::transport::TransportState;
use xhape_project::keymap::ActionView;
use xhape_project::vj::Trigger;
use xhape_project::{OutputConfig, UNASSIGNED_DEVICE};

use crate::{
    EditorWindow, LampRow, LampState, MenuEntry, MenuKind, MenuLeaf, MenuTitle, TransportMode,
};

// ---- Keys ----

/// What a key press is, as the backend's keymap says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub action: String,
    /// Refused while the show is locked.
    pub locked: bool,
    /// Only in the editor: Live only follows the show.
    pub edit_only: bool,
}

/// The keys of the cue editor, as the preferences hold them (defaults and the user's changes).
#[derive(Debug, Default)]
pub struct Keys {
    lookup: HashMap<String, Binding>,
    first: HashMap<String, String>,
}

impl Keys {
    pub fn new(actions: &[ActionView]) -> Self {
        let mut keys = Self::default();
        for action in actions {
            if let Some(key) = action.keys.first() {
                keys.first.insert(action.id.to_owned(), key.clone());
            }
            for key in &action.keys {
                keys.lookup.insert(
                    key.clone(),
                    Binding {
                        action: action.id.to_owned(),
                        locked: action.locked,
                        edit_only: action.edit_only,
                    },
                );
            }
        }
        keys
    }

    /// The action of a key press.
    pub fn find(&self, combo: &str) -> Option<&Binding> {
        self.lookup.get(combo)
    }

    /// What a menu prints beside `action`: its first key, spelled; nothing when it has none.
    pub fn hint(&self, action: &str) -> String {
        self.first
            .get(action)
            .map(|combo| spell(combo, cfg!(target_os = "macos")))
            .unwrap_or_default()
    }
}

/// The backend's text for a key press (`Mod+Shift+S`), or `None` for a modifier on its own. `text` is what Slint
/// reports for the key: a character, or a private-use one for the keys that have none.
pub fn combo_of(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<String> {
    use slint::platform::Key as K;
    let mut chars = text.chars();
    let first = chars.next()?;
    let named = if chars.next().is_some() {
        return None;
    } else if first == ' ' {
        Some("Space".to_owned())
    } else {
        let key = |k: K| char::from(k) == first;
        const NAMED: [(K, &str); 17] = [
            (K::LeftArrow, "ArrowLeft"),
            (K::RightArrow, "ArrowRight"),
            (K::UpArrow, "ArrowUp"),
            (K::DownArrow, "ArrowDown"),
            (K::Home, "Home"),
            (K::End, "End"),
            (K::PageUp, "PageUp"),
            (K::PageDown, "PageDown"),
            (K::Delete, "Delete"),
            (K::Backspace, "Backspace"),
            (K::Escape, "Escape"),
            (K::Return, "Enter"),
            (K::Tab, "Tab"),
            (K::Insert, "Insert"),
            (K::F1, "F1"),
            (K::F2, "F2"),
            (K::F3, "F3"),
        ];
        const MODIFIERS: [K; 8] = [
            K::Shift,
            K::ShiftR,
            K::Control,
            K::ControlR,
            K::Alt,
            K::AltGr,
            K::Meta,
            K::CapsLock,
        ];
        if MODIFIERS.into_iter().any(key) {
            return None;
        }
        NAMED
            .into_iter()
            .find(|(k, _)| key(*k))
            .map(|(_, name)| name.to_owned())
            .or_else(|| function_key(first))
    };
    let key = match named {
        Some(name) => name,
        // Anything else that is not printable is no key the keymap knows.
        None if first.is_control() => return None,
        None => first.to_uppercase().collect(),
    };
    // A character that is not a letter or a digit already says whether Shift is down.
    let shift = shift && (key.chars().count() > 1 || key.chars().all(char::is_alphanumeric));
    Some(
        [
            (ctrl || meta).then_some("Mod"),
            alt.then_some("Alt"),
            shift.then_some("Shift"),
            Some(key.as_str()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("+"),
    )
}

/// F4 to F12, which Slint numbers after F3.
fn function_key(c: char) -> Option<String> {
    use slint::platform::Key as K;
    [
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
    ]
    .into_iter()
    .position(|k| char::from(k) == c)
    .map(|at| format!("F{}", at + 4))
}

/// A combination as a menu prints it: `Ctrl+⇧+S`.
pub fn spell(combo: &str, mac: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = combo;
    while let Some((head, tail)) = rest.split_once('+') {
        if tail.is_empty() || !matches!(head, "Mod" | "Alt" | "Shift") {
            break;
        }
        parts.push(head);
        rest = tail;
    }
    parts.push(rest);
    parts
        .into_iter()
        .map(|part| match part {
            "Mod" if mac => "⌘",
            "Mod" => "Ctrl",
            "Shift" => "⇧",
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            "Delete" => "Del",
            "Escape" => "Esc",
            "PageUp" => "PgUp",
            "PageDown" => "PgDn",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

// ---- Menus ----

/// What a row of a menu does when it is chosen. Only what has a backend and a screen now is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    New,
    Open,
    Save,
    SaveAs,
    Close,
    Undo,
    Redo,
    PlayPause,
    Stop,
    FrameBack,
    FrameForward,
    SecondBack,
    SecondForward,
    ViewEdit,
    ViewLive,
    Panic,
    SelectAll,
    /// Makes every clip of the timeline equally loud.
    Normalise,
    /// The item before or after (true) the one selected, on its track.
    StepItem(bool),
    /// The track above or under (true) the one selected.
    StepTrack(bool),
    Delete,
    Deselect,
    Split,
    ToggleSnap,
    /// A source of the magnet: 0 grid, 1 items, 2 playhead, 3 markers.
    SnapSource(u8),
    /// A ripple mode: 0 off, 1 per track, 2 all tracks.
    Ripple(u8),
    CycleRipple,
    /// A step of the snap grid: the index in `GridStep::ALL`.
    GridStep(u8),
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Follow,
    /// A row of the menu of a rail: the index of its action.
    Rail(u8),
    /// A timeline chosen from the list beside the tabs: its index.
    GoToTimeline(u8),
    /// The timeline before or after (true) the active one.
    StepTimeline(bool),
    AddTimeline,
    /// What the Timeline menu does to the active timeline; it moves one place to the left or the right (true).
    RenameTimeline,
    DeleteTimeline,
    MoveTimeline(bool),
    AddTrack(NewTrack),
    AddNote,
    /// What the Track menu does to the track that is selected; it moves one place up or down (true).
    RenameTrack,
    MuteTrack,
    MoveTrack(bool),
    DeleteTrack,
    /// A marker at the playhead, a region over the items selected, and the marker before or after (true).
    AddMarker,
    AddRegion,
    StepMarker(bool),
    ToggleInspector,
    /// The dialogs of the setlists and of the check of the show.
    Setlists,
    CheckShow,
    /// The VJ screen: a new VJ show, and the rows of its menus.
    NewVj,
    /// A new cue show, which opens in the cue editor.
    NewCue,
    /// A new VJ show from the template of this place in the list.
    NewFromTemplate(u8),
    /// Map mode of the VJ screen on or off.
    MapMode,
    /// A file of mappings read into the VJ show, and the show's mappings written to one.
    MapImport,
    ControllerPreset(xhape_project::vj_mapfile::Controller),
    MapExport,
    /// Files picked to add to the show's media.
    ImportMedia,
    ImportSequence,
    /// The name asked for to keep this show's structure as a template, and the list of templates.
    SaveTemplate,
    ManageTemplates,
    /// The dock: a panel of the Panels menu shown or hidden, a monitor of the New monitor menu, and the layouts (a
    /// built-in one or a saved one by its place in the list, and a saved one to delete).
    Panel(u8),
    NewMonitor(u8),
    Layout(u8),
    LayoutDelete(u8),
    LayoutRename(u8),
    LayoutSave,
    LayoutReset,
    StopAll,
    ClockToggle,
    ClockStop,
    /// The crossfader to A (0), the middle (1) or B (2).
    Crossfader(u8),
    AddDeck,
    AddColumn,
    DeckStep(i8),
    GoToDeck(u8),
    AddLayer(bool),
    /// Bypass (0), solo (1) or fold (2) of the layer the menus act on.
    LayerKey(u8),
    /// The side of the layer: neither (0), A (1) or B (2).
    LayerSide(u8),
    LayerEject,
    /// A row of the Group submenu for the layer the menus act on: one of [`GROUP_NEW`] and those after it.
    LayerGroup(u8),
    LayerMove(i8),
    RemoveLayer,
    RemoveDeck,
    RemoveDeckAt(u8),
    OpenGraph,
    /// The Output menu: the presets of the video output, disable, the test card, a snapshot and the display the output
    /// covers (from 1, 0 for a window); and starting or stopping a recording.
    OutputPresetImport,
    OutputPresetExport,
    DisableOutput,
    TestCard,
    Snapshot,
    Fullscreen(u8),
    Windowed(u8),
    Record,
    /// The Composition tab of the inspector.
    Composition,
    /// The shared Advanced Output window.
    AdvancedOutput,
    /// A row of the context menu that is open: the index of what it does.
    Context(u8),
    /// The clip the grid has selected: launch, cut, copy, paste (into it or the selected slot), duplicate, remove.
    LaunchClip,
    CutClip,
    CopyClip,
    PasteClip,
    DuplicateClip,
    /// Locks editing of a VJ show, or unlocks it.
    LockEditing,
    ClearClip,
    About,
    Preferences,
    Media,
    ImportFiles(bool),
    Sheet(bool),
    LtcWav,
    OpenDocs,
    ReportIssue,
    OpenLogs,
    ExportDiagnostics,
}

impl Run {
    /// What the keymap's action `id` does, for the actions that are wired.
    pub fn of_action(id: &str) -> Option<Self> {
        Some(match id {
            "new" => Self::New,
            "setup" => Self::Preferences,
            "importAudio" => Self::ImportFiles(false),
            "open" => Self::Open,
            "save" => Self::Save,
            "saveAs" => Self::SaveAs,
            "close" => Self::Close,
            "undo" => Self::Undo,
            "redo" => Self::Redo,
            "playPause" => Self::PlayPause,
            "stop" => Self::Stop,
            "frameBack" => Self::FrameBack,
            "frameForward" => Self::FrameForward,
            "secondBack" => Self::SecondBack,
            "secondForward" => Self::SecondForward,
            "viewEdit" => Self::ViewEdit,
            "viewLive" => Self::ViewLive,
            "panic" => Self::Panic,
            "cut" => Self::CutClip,
            "copy" => Self::CopyClip,
            "paste" => Self::PasteClip,
            "selectAll" => Self::SelectAll,
            "previousItem" => Self::StepItem(false),
            "nextItem" => Self::StepItem(true),
            "previousTrack" => Self::StepTrack(false),
            "nextTrack" => Self::StepTrack(true),
            "delete" => Self::Delete,
            "deselect" => Self::Deselect,
            "split" => Self::Split,
            "addNote" => Self::AddNote,
            "renameTrack" => Self::RenameTrack,
            "addMarker" => Self::AddMarker,
            "addRegion" => Self::AddRegion,
            "previousMarker" => Self::StepMarker(false),
            "nextMarker" => Self::StepMarker(true),
            "previousTimeline" => Self::StepTimeline(false),
            "nextTimeline" => Self::StepTimeline(true),
            "toggleInspector" => Self::ToggleInspector,
            "toggleSnap" => Self::ToggleSnap,
            "cycleRipple" => Self::CycleRipple,
            "zoomIn" => Self::ZoomIn,
            "zoomOut" => Self::ZoomOut,
            "zoomFit" => Self::ZoomFit,
            "output" => Self::AdvancedOutput,
            _ => Self::Fullscreen(output::display_of_action(id)?.try_into().ok()?),
        })
    }
}

/// The words of a row: a key of `src/i18n`, or text that is not translated (a name of the show).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Key(&'static str),
    Raw(String),
}

#[derive(Debug, Clone)]
pub struct Row {
    pub kind: MenuKind,
    pub label: Label,
    /// The keymap action whose key is printed beside the row.
    pub action: Option<&'static str>,
    /// What choosing it does; a row with none is shown, disabled, until its screen lands.
    pub run: Option<Run>,
    pub checked: bool,
    pub disabled: bool,
    pub sub: Vec<Row>,
}

impl Row {
    fn new(kind: MenuKind, label: Label) -> Self {
        Self {
            kind,
            label,
            action: None,
            run: None,
            checked: false,
            disabled: false,
            sub: Vec::new(),
        }
    }

    fn item(label: &'static str, action: Option<&'static str>, run: Option<Run>) -> Self {
        Self {
            action,
            run,
            ..Self::new(MenuKind::Item, Label::Key(label))
        }
    }

    /// A timeline of the list beside the tabs: its own name, ticked when it is the active one.
    pub fn timeline(name: String, index: usize, active: bool) -> Self {
        Self {
            run: Some(Run::GoToTimeline(u8::try_from(index).unwrap_or(u8::MAX))),
            ..Self::new(MenuKind::Item, Label::Raw(name))
        }
        .ticked(active)
    }

    /// A row that cannot be chosen.
    fn later(label: &'static str, action: Option<&'static str>) -> Self {
        Self::item(label, action, None)
    }

    fn rule() -> Self {
        Self::new(MenuKind::Rule, Label::Key(""))
    }

    fn heading(label: Label) -> Self {
        Self::new(MenuKind::Heading, label)
    }

    fn submenu(label: &'static str, sub: Vec<Row>) -> Self {
        Self {
            // Open while any of its rows can be chosen.
            disabled: sub.iter().all(Row::is_off),
            sub,
            ..Self::new(MenuKind::Submenu, Label::Key(label))
        }
    }

    fn off(mut self, off: bool) -> Self {
        self.disabled |= off;
        self
    }

    fn ticked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }

    fn is_off(&self) -> bool {
        self.disabled || (self.kind == MenuKind::Item && self.run.is_none())
    }
}

#[derive(Debug, Clone)]
pub struct Menu {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// What the editing rows read of the timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditMenu {
    pub has_selection: bool,
    /// Whether something that was copied can go on this timeline.
    pub can_paste: bool,
    pub snap: bool,
    /// The magnet's sources: grid, items, playhead, markers.
    pub sources: [bool; 4],
    /// 0 off, 1 per track, 2 all tracks.
    pub ripple: u8,
    /// The snap grid step: the index in `GridStep::ALL`.
    pub step: u8,
    pub follow: bool,
}

/// The rows of the Snap options: the magnet, what it pulls onto and how fine its grid is. The menu of the View
/// menu and the popup of the toolbar are these.
pub fn snap_rows(edit: &EditMenu) -> Vec<Row> {
    let mut rows = vec![
        Row::item("context.snap", Some("toggleSnap"), Some(Run::ToggleSnap)).ticked(edit.snap),
        Row::rule(),
        Row::heading(Label::Key("snap.to")),
    ];
    for (i, key) in [
        "snap.source.grid",
        "snap.source.items",
        "snap.source.playhead",
        "snap.source.markers",
    ]
    .into_iter()
    .enumerate()
    {
        rows.push(Row::item(key, None, Some(Run::SnapSource(i as u8))).ticked(edit.sources[i]));
    }
    rows.push(Row::rule());
    rows.push(Row::heading(Label::Key("snap.grid")));
    for (i, step) in GridStep::ALL.into_iter().enumerate() {
        rows.push(
            Row::item(step.key(), None, Some(Run::GridStep(i as u8)))
                .ticked(edit.step as usize == i),
        );
    }
    rows
}

/// The rows of the menu of a rail, and the action of each row in order: a row is `Run::Rail(index)`.
pub fn rail_rows(items: &[rails::Item], actions: &mut Vec<rails::Action>) -> Vec<Row> {
    actions.clear();
    let mut leaf = |key: &'static str, action: &rails::Action, checked: bool| {
        // A keymap action runs as its key does, with the key's hint beside it.
        if let rails::Action::Key(id) = action {
            return Row::item(key, Some(id), Run::of_action(id)).ticked(checked);
        }
        actions.push(action.clone());
        let index = u8::try_from(actions.len() - 1).unwrap_or(u8::MAX);
        Row::item(key, None, Some(Run::Rail(index))).ticked(checked)
    };
    items
        .iter()
        .map(|item| match item {
            rails::Item::Row {
                key,
                action,
                checked,
            } => leaf(key, action, *checked),
            rails::Item::Rule => Row::rule(),
            rails::Item::Off { key } => Row::later(key, None),
            rails::Item::Sub { key, rows } => Row::submenu(
                key,
                rows.iter()
                    .map(|(key, action, checked)| leaf(key, action, *checked))
                    .collect(),
            ),
        })
        .collect()
}

/// The rows of the Ripple options: its three modes.
pub fn ripple_rows(edit: &EditMenu) -> Vec<Row> {
    [
        ("ripple.mode.off", Some("cycleRipple")),
        ("ripple.mode.track", None),
        ("ripple.mode.all", None),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (key, action))| {
        Row::item(key, action, Some(Run::Ripple(i as u8))).ticked(edit.ripple as usize == i)
    })
    .collect()
}

/// The state the rows read, from the document and the transport.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuState {
    pub edit: EditMenu,
    pub can_undo: bool,
    pub can_redo: bool,
    pub playing: bool,
    pub live: bool,
    pub show_locked: bool,
    pub prepared: bool,
    /// The names of the timelines and whether each is the active one.
    pub timelines: Vec<(String, bool)>,
    /// The track the Track menu acts on.
    pub track: Option<TrackMenu>,
    pub inspector: bool,
}

/// The track that is selected, or that of the item selected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackMenu {
    pub name: String,
    pub muted: bool,
    pub locked: bool,
    pub first: bool,
    pub last: bool,
}

/// The menus of the bar for a cue show.
pub fn menus(s: &MenuState) -> Vec<Menu> {
    let locked = s.show_locked;
    let one = s.timelines.len() < 2;
    let at = s.timelines.iter().position(|(_, active)| *active);
    let named = |name: &str| {
        if name.is_empty() {
            Label::Key("timeline.default")
        } else {
            Label::Raw(name.to_owned())
        }
    };
    let track = s.track.as_ref();
    // Live only follows the show, and the timelines wait until it stops.
    let fixed = locked || s.live;
    let held = locked || s.playing || s.prepared;
    vec![
        Menu {
            title: "menu.file",
            rows: vec![
                Row::item("menu.new", Some("new"), Some(Run::New)).off(locked),
                Row::item("menu.open", Some("open"), Some(Run::Open)).off(locked),
                Row::rule(),
                Row::item("menu.save", Some("save"), Some(Run::Save)),
                Row::item("menu.saveAs", Some("saveAs"), Some(Run::SaveAs)),
                Row::item("menu.close", Some("close"), Some(Run::Close)).off(locked),
                Row::rule(),
                // C3: importing audio and video onto the timeline.
                Row::submenu(
                    "menu.import",
                    vec![
                        Row::item(
                            "menu.audio",
                            Some("importAudio"),
                            Some(Run::ImportFiles(false)),
                        )
                        .off(locked || s.live || s.playing),
                        Row::item("menu.video", None, Some(Run::ImportFiles(true)))
                            .off(locked || s.live || s.playing),
                    ],
                ),
                Row::item("menu.media", None, Some(Run::Media)),
                Row::submenu(
                    "menu.export",
                    vec![
                        Row::item("menu.cueSheetActive", None, Some(Run::Sheet(false))),
                        Row::item("menu.cueSheetAll", None, Some(Run::Sheet(true))),
                        Row::item("menu.ltcWav", None, Some(Run::LtcWav)),
                    ],
                ),
                Row::rule(),
                Row::item("menu.setup", Some("setup"), Some(Run::Preferences)),
                Row::rule(),
                Row::item("menu.exit", None, Some(Run::Close)).off(locked),
            ],
        },
        Menu {
            title: "menu.edit",
            rows: vec![
                Row::item("menu.undo", Some("undo"), Some(Run::Undo)).off(locked || !s.can_undo),
                Row::item("menu.redo", Some("redo"), Some(Run::Redo)).off(locked || !s.can_redo),
                Row::rule(),
                Row::item("menu.split", Some("split"), Some(Run::Split))
                    .off(locked || !s.edit.has_selection),
                Row::item("menu.cut", Some("cut"), Some(Run::CutClip))
                    .off(locked || !s.edit.has_selection),
                Row::item("menu.copy", Some("copy"), Some(Run::CopyClip))
                    .off(!s.edit.has_selection),
                Row::item("menu.paste", Some("paste"), Some(Run::PasteClip))
                    .off(locked || !s.edit.can_paste),
                Row::item("menu.delete", Some("delete"), Some(Run::Delete))
                    .off(locked || !s.edit.has_selection),
                Row::item("menu.selectAll", Some("selectAll"), Some(Run::SelectAll)).off(locked),
                Row::item("menu.deselect", Some("deselect"), Some(Run::Deselect))
                    .off(!s.edit.has_selection),
                Row::rule(),
                Row::item("menu.normaliseAll", None, Some(Run::Normalise)).off(locked),
                Row::submenu("ripple.label", ripple_rows(&s.edit)),
            ],
        },
        Menu {
            title: "menu.track",
            rows: vec![
                Row::heading(Label::Key("menu.section.add")),
                Row::item(
                    "menu.addSong",
                    Some("importAudio"),
                    Some(Run::ImportFiles(false)),
                )
                .off(fixed || s.playing),
                Row::item("menu.addNote", Some("addNote"), Some(Run::AddNote)).off(fixed),
                Row::item("voice.addTrack", None, Some(Run::AddTrack(NewTrack::Voice))).off(fixed),
                Row::item(
                    "menu.addMidiTrack",
                    None,
                    Some(Run::AddTrack(NewTrack::Midi)),
                )
                .off(fixed),
                Row::item("menu.addOscTrack", None, Some(Run::AddTrack(NewTrack::Osc))).off(fixed),
                Row::item("menu.addDmxTrack", None, Some(Run::AddTrack(NewTrack::Dmx))).off(fixed),
                Row::rule(),
                Row::heading(
                    track.map_or(Label::Key("menu.noTrack"), |t| Label::Raw(t.name.clone())),
                ),
                Row::item(
                    "menu.renameTrack",
                    Some("renameTrack"),
                    Some(Run::RenameTrack),
                )
                .off(fixed || track.is_none()),
                Row::item(
                    if track.is_some_and(|t| t.muted) {
                        "menu.unmuteTrack"
                    } else {
                        "menu.muteTrack"
                    },
                    None,
                    Some(Run::MuteTrack),
                )
                .off(fixed || track.is_none()),
                Row::item("menu.moveTrackUp", None, Some(Run::MoveTrack(false)))
                    .off(fixed || track.is_none_or(|t| t.first)),
                Row::item("menu.moveTrackDown", None, Some(Run::MoveTrack(true)))
                    .off(fixed || track.is_none_or(|t| t.last)),
                Row::item("menu.deleteTrack", None, Some(Run::DeleteTrack))
                    .off(fixed || track.is_none_or(|t| t.locked)),
            ],
        },
        Menu {
            title: "menu.timeline",
            rows: vec![
                Row::item("menu.timeline.new", None, Some(Run::AddTimeline)).off(held || s.live),
                Row::rule(),
                Row::heading(named(at.map_or("", |at| &s.timelines[at].0))),
                Row::item("menu.timeline.rename", None, Some(Run::RenameTimeline))
                    .off(held || s.live),
                Row::item("menu.timeline.delete", None, Some(Run::DeleteTimeline))
                    .off(held || s.live || one),
                Row::rule(),
                Row::item("timeline.moveLeft", None, Some(Run::MoveTimeline(false)))
                    .off(held || s.live || at.is_none_or(|at| at == 0)),
                Row::item("timeline.moveRight", None, Some(Run::MoveTimeline(true)))
                    .off(held || s.live || at.is_none_or(|at| at + 1 == s.timelines.len())),
                Row::rule(),
                Row::item(
                    "menu.timeline.previous",
                    Some("previousTimeline"),
                    Some(Run::StepTimeline(false)),
                )
                .off(held || at.is_none_or(|at| at == 0)),
                Row::item(
                    "menu.timeline.next",
                    Some("nextTimeline"),
                    Some(Run::StepTimeline(true)),
                )
                .off(held || at.is_none_or(|at| at + 1 == s.timelines.len())),
                Row::submenu(
                    "menu.timeline.goTo",
                    s.timelines
                        .iter()
                        .enumerate()
                        .map(|(i, (name, active))| Row {
                            label: named(name),
                            ..Row::timeline(String::new(), i, *active)
                        })
                        .collect(),
                )
                .off(held || one),
            ],
        },
        Menu {
            title: "menu.view",
            rows: vec![
                Row::item("view.edit", Some("viewEdit"), Some(Run::ViewEdit))
                    .ticked(!s.live)
                    .off((s.playing && s.live) || locked || s.prepared),
                Row::item("view.live", Some("viewLive"), Some(Run::ViewLive))
                    .ticked(s.live)
                    .off(s.playing && !s.live),
                Row::rule(),
                Row::item("show.workspace", None, Some(Run::Setlists)).off(locked),
                Row::rule(),
                Row::item("timeline.zoomIn", Some("zoomIn"), Some(Run::ZoomIn)),
                Row::item("timeline.zoomOut", Some("zoomOut"), Some(Run::ZoomOut)),
                Row::item("menu.zoomFit", Some("zoomFit"), Some(Run::ZoomFit)),
                Row::rule(),
                Row::item(
                    "inspector.legend",
                    Some("toggleInspector"),
                    Some(Run::ToggleInspector),
                )
                .ticked(s.inspector)
                .off(s.live),
                Row::item("timeline.follow", None, Some(Run::Follow)).ticked(s.edit.follow),
                Row::submenu("context.snap", snap_rows(&s.edit)),
            ],
        },
        Menu {
            title: "menu.transport",
            rows: vec![
                Row::item("menu.playPause", Some("playPause"), Some(Run::PlayPause)),
                Row::item("menu.stop", Some("stop"), Some(Run::Stop)),
                Row::rule(),
                Row::item("menu.frameBack", Some("frameBack"), Some(Run::FrameBack)),
                Row::item(
                    "menu.frameForward",
                    Some("frameForward"),
                    Some(Run::FrameForward),
                ),
                Row::item("menu.secondBack", Some("secondBack"), Some(Run::SecondBack)),
                Row::item(
                    "menu.secondForward",
                    Some("secondForward"),
                    Some(Run::SecondForward),
                ),
                Row::rule(),
                Row::item(
                    "marks.menu.addMarkerAtPlayhead",
                    Some("addMarker"),
                    Some(Run::AddMarker),
                )
                .off(fixed),
                Row::item(
                    "marks.menu.previousMarker",
                    Some("previousMarker"),
                    Some(Run::StepMarker(false)),
                )
                .off(s.live),
                Row::item(
                    "marks.menu.nextMarker",
                    Some("nextMarker"),
                    Some(Run::StepMarker(true)),
                )
                .off(s.live),
                Row::item(
                    "marks.menu.regionFromSelection",
                    Some("addRegion"),
                    Some(Run::AddRegion),
                )
                .off(fixed || !s.edit.has_selection),
                Row::rule(),
                Row::item("check.title", None, Some(Run::CheckShow)).off(s.playing),
                Row::rule(),
                Row::item("panic.label", Some("panic"), Some(Run::Panic)),
            ],
        },
        Menu {
            title: "menu.help",
            rows: vec![
                Row::item("menu.docs", None, Some(Run::OpenDocs)),
                Row::item("menu.reportIssue", None, Some(Run::ReportIssue)),
                Row::rule(),
                Row::item("menu.openLogs", None, Some(Run::OpenLogs)),
                Row::item("menu.exportDiagnostics", None, Some(Run::ExportDiagnostics)),
                Row::rule(),
                Row::item("about.open", None, Some(Run::About)),
            ],
        },
    ]
}

/// What the menus of a VJ show read of the grid and of the layer they act on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VjMenuState {
    pub can_undo: bool,
    pub can_redo: bool,
    /// The timecode comes in from LTC or MTC: it cannot be played or moved here.
    pub external: bool,
    pub crossfader: f32,
    /// The names of the decks and whether each is the one shown.
    pub decks: Vec<(String, bool)>,
    pub layers: usize,
    /// A clip of the grid is selected, and a clip is on the clipboard, and a slot to paste it in is selected.
    pub clip: bool,
    pub can_paste: bool,
    /// Editing is locked.
    pub locked: bool,
    /// The names of the templates a new show can start from.
    pub templates: Vec<String>,
    /// The layer the Layer menu acts on, by its place from the bottom.
    pub layer: Option<VjLayerMenu>,
    /// The panels that are open and the layouts the View menu lists.
    pub dock: layout::Menu,
    /// What the output and the recorder report, and the words of the Full screen rows, one for each display.
    pub output: output::Menu,
    pub display_words: Vec<String>,
    /// Map mode is on.
    pub map: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VjLayerMenu {
    pub name: String,
    pub at: usize,
    pub bypass: bool,
    pub solo: bool,
    pub collapsed: bool,
    /// 0 neither, 1 A, 2 B.
    pub side: u8,
    pub autopilot: u8,
    pub color: Option<xhape_project::vj::LayerColor>,
    pub group: GroupMenu,
}

/// What the Group submenu of a layer or of a group offers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupMenu {
    /// It is in a group.
    pub inside: bool,
    /// Another group can still be made around it.
    pub wraps: bool,
    /// The name of each group of the show, and whether it can go there.
    pub targets: Vec<(String, bool)>,
}

/// The rows of a Group submenu: a new group, out of the one it is in, ungroup, and to a group (its place from here on).
/// They follow the other rows of a layer's right-click menu.
pub const GROUP_NEW: u8 = 18;
pub const GROUP_OUT: u8 = 19;
pub const GROUP_UNDO: u8 = 20;
pub const GROUP_TO: u8 = 21;

impl GroupMenu {
    /// The submenu, whose rows run what `run` makes of their number.
    fn rows(&self, key: Option<&'static str>, run: fn(u8) -> Run) -> Vec<Row> {
        let mut rows = vec![
            Row::item("vj.group.new", key, Some(run(GROUP_NEW))).off(!self.wraps),
            Row::item("vj.group.remove", None, Some(run(GROUP_OUT))).off(!self.inside),
            Row::item("vj.group.ungroup", None, Some(run(GROUP_UNDO))).off(!self.inside),
        ];
        if !self.targets.is_empty() {
            rows.push(Row::rule());
            rows.extend(
                self.targets
                    .iter()
                    .zip(GROUP_TO..)
                    .map(|((name, fits), n)| Row {
                        label: Label::Raw(name.clone()),
                        ..Row::item("", None, Some(run(n))).off(!fits)
                    }),
            );
        }
        rows
    }
}

/// The menus of the bar for a VJ show, as `src/vj/menus.ts` lists them. The rows whose screens come later (the
/// clip grid V2, the inspectors V4, the media V5, the output V6, the mapping V7) are present and disabled.
pub fn vj_menus(s: &VjMenuState) -> Vec<Menu> {
    let layer = s.layer.as_ref();
    let none = layer.is_none();
    let at = s.decks.iter().position(|(_, shown)| *shown);
    let only = s.decks.len() < 2;
    let side = layer.map_or(0, |l| l.side);
    vec![
        Menu {
            title: "menu.file",
            rows: vec![
                Row::item("vj.menu.newVj", Some("new"), Some(Run::NewVj)),
                Row::item("vj.menu.newCue", None, Some(Run::NewCue)),
                Row::submenu(
                    "vj.menu.newFromTemplate",
                    s.templates
                        .iter()
                        .enumerate()
                        .map(|(i, name)| {
                            let mut row = Row::new(MenuKind::Item, Label::Raw(name.clone()));
                            row.run = Some(Run::NewFromTemplate(i.min(255) as u8));
                            row
                        })
                        .collect(),
                ),
                Row::item("menu.open", Some("open"), Some(Run::Open)),
                Row::rule(),
                Row::item("menu.save", Some("save"), Some(Run::Save)),
                Row::item("menu.saveAs", Some("saveAs"), Some(Run::SaveAs)),
                Row::item("menu.close", None, Some(Run::Close)),
                Row::rule(),
                Row::item("vj.menu.importMedia", None, Some(Run::ImportMedia)),
                Row::item("vj.menu.importSequence", None, Some(Run::ImportSequence)),
                Row::item("menu.media", None, Some(Run::Media)),
                Row::item("vj.menu.saveTemplate", None, Some(Run::SaveTemplate)),
                Row::item("vj.template.manage", None, Some(Run::ManageTemplates)),
                Row::rule(),
                Row::item("menu.setup", Some("setup"), Some(Run::Preferences)),
                Row::rule(),
                Row::item("menu.exit", None, Some(Run::Close)),
            ],
        },
        Menu {
            title: "menu.edit",
            rows: vec![
                Row::item("menu.undo", Some("undo"), Some(Run::Undo)).off(!s.can_undo),
                Row::item("menu.redo", Some("redo"), Some(Run::Redo)).off(!s.can_redo),
                Row::rule(),
                Row::item("vj.clip.cut", Some("cutClip"), Some(Run::CutClip)).off(!s.clip),
                Row::item("vj.clip.copy", Some("copyClip"), Some(Run::CopyClip)).off(!s.clip),
                Row::item("vj.clip.paste", Some("pasteClip"), Some(Run::PasteClip))
                    .off(!s.can_paste),
                Row::item("vj.clip.duplicate", None, Some(Run::DuplicateClip)).off(!s.clip),
                Row::item("vj.clip.remove", Some("clearClip"), Some(Run::ClearClip)).off(!s.clip),
                Row::item("menu.deselect", None, Some(Run::Deselect)).off(!s.clip),
                Row::rule(),
                Row::item("vj.lock.menu", None, Some(Run::LockEditing)).ticked(s.locked),
            ],
        },
        Menu {
            title: "vj.menu.composition",
            rows: vec![
                Row::item("vj.menu.stopAll", None, Some(Run::StopAll)),
                Row::rule(),
                match s.output.record() {
                    output::Record::Stop => {
                        Row::item("vj.menu.recordStop", None, Some(Run::Record))
                    }
                    output::Record::NoHap => Row::later("vj.menu.recordNoHap", None),
                    output::Record::Start => {
                        Row::item("vj.menu.recordStart", None, Some(Run::Record))
                    }
                },
                Row::rule(),
                Row::heading(Label::Key("vj.menu.timecode")),
                Row::item("vj.menu.playPause", None, Some(Run::ClockToggle)).off(s.external),
                Row::item("vj.menu.toStart", None, Some(Run::ClockStop)).off(s.external),
                Row::rule(),
                Row::heading(Label::Key("vj.menu.crossfader")),
                Row::item("vj.menu.crossA", None, Some(Run::Crossfader(0)))
                    .ticked(s.crossfader == 0.0),
                Row::item("vj.menu.crossMiddle", None, Some(Run::Crossfader(1)))
                    .ticked(s.crossfader == 0.5),
                Row::item("vj.menu.crossB", None, Some(Run::Crossfader(2)))
                    .ticked(s.crossfader == 1.0),
            ],
        },
        Menu {
            title: "vj.menu.deck",
            rows: vec![
                Row::item("vj.deck.add", Some("newDeck"), Some(Run::AddDeck)),
                Row::item("vj.menu.addColumn", Some("newColumn"), Some(Run::AddColumn)),
                Row::rule(),
                Row::item("vj.menu.previousDeck", None, Some(Run::DeckStep(-1)))
                    .off(at.is_none_or(|at| at < 1)),
                Row::item("vj.menu.nextDeck", None, Some(Run::DeckStep(1)))
                    .off(at.is_none_or(|at| at + 1 == s.decks.len())),
                Row::submenu(
                    "vj.menu.goToDeck",
                    s.decks
                        .iter()
                        .enumerate()
                        .map(|(i, (name, shown))| {
                            let mut row =
                                Row::new(MenuKind::Item, Label::Raw(name.clone())).ticked(*shown);
                            row.run = Some(Run::GoToDeck(i.min(255) as u8));
                            row
                        })
                        .collect(),
                )
                .off(only),
                Row::rule(),
                // V2: the clips of the column.
                Row::later("vj.menu.launchColumn", None),
                Row::rule(),
                Row::item("vj.deck.remove", None, Some(Run::RemoveDeck)).off(only),
            ],
        },
        Menu {
            title: "vj.menu.layer",
            rows: vec![
                Row::item(
                    "vj.menu.addLayer",
                    Some("newLayer"),
                    Some(Run::AddLayer(false)),
                ),
                Row::item("vj.menu.addGlobalLayer", None, Some(Run::AddLayer(true))),
                Row::submenu(
                    "vj.group.menu",
                    layer
                        .map(|l| l.group.rows(Some("newGroup"), Run::LayerGroup))
                        .unwrap_or_default(),
                ),
                Row::rule(),
                Row::heading(layer.map_or(Label::Key("vj.menu.noLayer"), |l| {
                    Label::Raw(l.name.clone())
                })),
                Row::item("vj.menu.bypass", None, Some(Run::LayerKey(0)))
                    .ticked(layer.is_some_and(|l| l.bypass))
                    .off(none),
                Row::item("vj.menu.solo", None, Some(Run::LayerKey(1)))
                    .ticked(layer.is_some_and(|l| l.solo))
                    .off(none),
                Row::item("vj.layer.eject", None, Some(Run::LayerEject)).off(none),
                Row::item(
                    if layer.is_some_and(|l| l.collapsed) {
                        "vj.layer.expand"
                    } else {
                        "vj.layer.collapse"
                    },
                    None,
                    Some(Run::LayerKey(2)),
                )
                .off(none),
                Row::submenu(
                    "vj.layer.side",
                    vec![
                        Row::item("vj.menu.sideA", None, Some(Run::LayerSide(1))).ticked(side == 1),
                        Row::item("vj.menu.sideNone", None, Some(Run::LayerSide(0)))
                            .ticked(side == 0),
                        Row::item("vj.menu.sideB", None, Some(Run::LayerSide(2))).ticked(side == 2),
                    ],
                )
                .off(none),
                Row::rule(),
                Row::item("vj.layer.up", None, Some(Run::LayerMove(1)))
                    .off(layer.is_none_or(|l| l.at + 1 == s.layers)),
                Row::item("vj.layer.down", None, Some(Run::LayerMove(-1)))
                    .off(layer.is_none_or(|l| l.at == 0)),
                Row::item("vj.layer.remove", None, Some(Run::RemoveLayer))
                    .off(none || s.layers == 1),
            ],
        },
        Menu {
            title: "vj.menu.clip",
            rows: vec![
                Row::item("vj.menu.launchClip", None, Some(Run::LaunchClip)).off(!s.clip),
                Row::item("vj.clip.duplicate", None, Some(Run::DuplicateClip)).off(!s.clip),
                Row::item("vj.clip.remove", Some("clearClip"), Some(Run::ClearClip)).off(!s.clip),
            ],
        },
        Menu {
            title: "vj.menu.output",
            rows: vec![
                Row::item(
                    "vj.menu.advancedOutput",
                    Some("output"),
                    Some(Run::AdvancedOutput),
                ),
                Row::item(
                    "setup.video.presetImport",
                    None,
                    Some(Run::OutputPresetImport),
                ),
                Row::item(
                    "setup.video.presetExport",
                    None,
                    Some(Run::OutputPresetExport),
                ),
                Row::rule(),
                Row::item(
                    "vj.menu.disableOutput",
                    Some("disableOutput"),
                    Some(Run::DisableOutput),
                )
                .ticked(s.output.disabled),
                Row::item("vj.menu.testCard", Some("testCard"), Some(Run::TestCard))
                    .ticked(s.output.test_card),
                Row::item("vj.menu.snapshot", Some("snapshot"), Some(Run::Snapshot)),
                Row::rule(),
                display_menu(&s.output, &s.display_words, true),
                display_menu(&s.output, &s.display_words, false),
            ],
        },
        Menu {
            title: "menu.view",
            rows: vec![
                Row::submenu(
                    "vj.menu.panels",
                    layout::PANELS
                        .iter()
                        .enumerate()
                        .map(|(i, id)| {
                            Row::item(layout::title_key(id), None, Some(Run::Panel(i as u8)))
                                .ticked(s.dock.open.get(i).copied().unwrap_or(false))
                        })
                        .collect(),
                ),
                Row::submenu(
                    "vj.menu.newMonitor",
                    layout::KINDS
                        .iter()
                        .enumerate()
                        .map(|(i, kind)| {
                            Row::item(layout::kind_key(kind), None, Some(Run::NewMonitor(i as u8)))
                        })
                        .collect(),
                )
                .off(s.dock.full),
                Row::submenu("vj.menu.layouts", layout_rows(&s.dock)),
                Row::rule(),
                Row::item("graph.title", None, Some(Run::OpenGraph)),
                Row::later("vj.stats.show", None),
                Row::rule(),
                Row::heading(Label::Key("vj.menu.control")),
                Row::item("vj.map.mode", Some("mapMidi"), Some(Run::MapMode)).ticked(s.map),
                Row::submenu(
                    "vj.controllers",
                    xhape_project::vj_mapfile::Controller::ALL
                        .iter()
                        .map(|controller| Row {
                            label: Label::Raw(controller.name().into()),
                            ..Row::item(
                                "vj.controllers",
                                None,
                                Some(Run::ControllerPreset(*controller)),
                            )
                        })
                        .collect(),
                ),
                Row::item("vj.mapfile.import", None, Some(Run::MapImport)),
                Row::item("vj.mapfile.export", None, Some(Run::MapExport)),
            ],
        },
        Menu {
            title: "menu.help",
            rows: vec![
                Row::item("menu.docs", None, Some(Run::OpenDocs)),
                Row::item("menu.reportIssue", None, Some(Run::ReportIssue)),
                Row::rule(),
                Row::item("menu.openLogs", None, Some(Run::OpenLogs)),
                Row::item("menu.exportDiagnostics", None, Some(Run::ExportDiagnostics)),
                Row::rule(),
                Row::item("about.open", None, Some(Run::About)),
            ],
        },
    ]
}

fn display_menu(output: &output::Menu, words: &[String], full: bool) -> Row {
    let checked = if full {
        output.fullscreen
    } else {
        output.windowed
    };
    let rows = output
        .display_rows()
        .zip(words)
        .map(|(n, words)| {
            let mut row =
                Row::new(MenuKind::Item, Label::Raw(words.clone())).ticked(checked == Some(n));
            if full {
                row.action = output::fullscreen_action(n);
            }
            row.run = u8::try_from(n)
                .ok()
                .map(if full { Run::Fullscreen } else { Run::Windowed });
            row
        })
        .collect();
    Row::submenu(
        if full {
            "vj.menu.fullscreen"
        } else {
            "vj.menu.windowed"
        },
        rows,
    )
}

pub fn cue_output(output: &output::Menu, words: &[String]) -> Menu {
    Menu {
        title: "vj.menu.output",
        rows: vec![
            Row::item(
                "vj.menu.advancedOutput",
                Some("output"),
                Some(Run::AdvancedOutput),
            ),
            Row::rule(),
            display_menu(output, words, true),
            display_menu(output, words, false),
        ],
    }
}

/// The rows of the Layouts menu: the built-in layouts, the saved ones, saving the current one, renaming and
/// deleting a saved one, and putting the default back.
fn layout_rows(dock: &layout::Menu) -> Vec<Row> {
    let mut rows: Vec<Row> = dock
        .factory
        .iter()
        .enumerate()
        .map(|(i, id)| Row::item(layout::factory_key(id), None, Some(Run::Layout(i as u8))))
        .collect();
    let named = |at: usize, name: &str, run: fn(u8) -> Run| {
        let mut row = Row::new(MenuKind::Item, Label::Raw(name.to_owned()));
        row.run = Some(run(at.min(255) as u8));
        row
    };
    if !dock.saved.is_empty() {
        rows.push(Row::rule());
        for (at, (_, name)) in dock.saved.iter().enumerate() {
            rows.push(named(dock.factory.len() + at, name, Run::Layout));
        }
    }
    rows.extend([
        Row::rule(),
        Row::item("vj.layout.save", None, Some(Run::LayoutSave)),
    ]);
    if !dock.saved.is_empty() {
        rows.push(Row::heading(Label::Key("vj.layout.rename")));
        for (at, (_, name)) in dock.saved.iter().enumerate() {
            rows.push(named(at, name, Run::LayoutRename));
        }
        rows.push(Row::heading(Label::Key("vj.layout.delete")));
        for (at, (_, name)) in dock.saved.iter().enumerate() {
            rows.push(named(at, name, Run::LayoutDelete));
        }
    }
    rows.extend([
        Row::rule(),
        Row::item("vj.layout.reset", None, Some(Run::LayoutReset)),
    ]);
    rows
}

/// The right-click menu of a deck tab: Rename (`Context(0)`) and Remove (`Context(1)`).
pub fn vj_deck_rows(only: bool) -> Vec<Row> {
    vec![
        Row::item("vj.deck.rename", None, Some(Run::Context(0))),
        Row::item("vj.deck.remove", None, Some(Run::Context(1))).off(only),
    ]
}

/// The menu of the preset key of an effect or a stack: the rows of `lines`, each worded by `text`. A row that is
/// chosen is `Context(its place)`.
pub fn vj_preset_rows(
    lines: &[presets::Line],
    text: &dyn Fn(&presets::Line) -> String,
) -> Vec<Row> {
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            let label = Label::Raw(text(line));
            match line {
                presets::Line::Heading(_) => Row::heading(label),
                presets::Line::Rule => Row::rule(),
                presets::Line::Empty(_) => Row::new(MenuKind::Item, label).off(true),
                presets::Line::Preset { .. } | presets::Line::Manage => Row {
                    run: Some(Run::Context(u8::try_from(at).unwrap_or(u8::MAX))),
                    ..Row::new(MenuKind::Item, label)
                },
                presets::Line::Save { enabled } => Row {
                    run: Some(Run::Context(u8::try_from(at).unwrap_or(u8::MAX))),
                    ..Row::new(MenuKind::Item, label)
                }
                .off(!enabled),
            }
        })
        .collect()
}

/// The menu of the gear of a monitor: the rows of `lines`, each worded by `text`. A row that is chosen is
/// `Context(its place)`.
pub fn vj_gear_rows(
    lines: &[layout::Line],
    text: &dyn Fn(&xhape_app::vj_view::inspector::Word) -> String,
) -> Vec<Row> {
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            let run = Some(Run::Context(u8::try_from(at).unwrap_or(u8::MAX)));
            match line {
                layout::Line::Heading(word) => Row::heading(Label::Raw(text(word))),
                layout::Line::Rule => Row::rule(),
                layout::Line::Show(word, _, on) => Row {
                    run,
                    ..Row::new(MenuKind::Item, Label::Raw(text(word)))
                }
                .ticked(*on),
                layout::Line::Equalize(_) => Row::item("vj.monitor.equalWidths", None, run),
            }
        })
        .collect()
}

/// The right-click menu of a column head: Rename (`Context(0)`) and Remove (`Context(1)`).
pub fn vj_column_rows() -> Vec<Row> {
    vec![
        Row::item("vj.column.rename", None, Some(Run::Context(0))),
        Row::item("vj.column.remove", None, Some(Run::Context(1))),
    ]
}

/// The right-click menu of an empty cell: Paste (`Context(0)`).
pub fn vj_slot_rows(can_paste: bool) -> Vec<Row> {
    vec![Row::item("vj.clip.paste", Some("pasteClip"), Some(Run::Context(0))).off(!can_paste)]
}

/// The right-click menu of a clip: cut (`Context(0)`), copy (1), paste (2), duplicate (3), rename (4), clear (5), the
/// trigger style (6 normal, 7 piano, 15 toggle) and how it is resized (14 to inherit the layer's fit, 8 to 11 for the
/// fits in order). `fit` is 0 for the layer's fit and 1 to 4 for the fits in order.
///
/// A clip of a video also offers to show it in the media list (`Context(12)`) and, when its file is on the disk, to
/// show that in its folder (`Context(13)`), to take its picture on the grid from the frame it is at (`Context(16)`) and
/// to go back to the automatic one (`Context(17)`) when `thumbnail` says it has one of its own. A clip that is only
/// `sound` has no picture to resize or to take.
pub fn vj_clip_rows(
    trigger: Trigger,
    fit: u8,
    can_paste: bool,
    video: Option<bool>,
    thumbnail: bool,
    sound: bool,
) -> Vec<Row> {
    let mut rows = vec![
        Row::item("vj.clip.cut", Some("cutClip"), Some(Run::Context(0))),
        Row::item("vj.clip.copy", Some("copyClip"), Some(Run::Context(1))),
        Row::item("vj.clip.paste", Some("pasteClip"), Some(Run::Context(2))).off(!can_paste),
        Row::item("vj.clip.duplicate", None, Some(Run::Context(3))),
        Row::item("vj.clip.rename", None, Some(Run::Context(4))),
        Row::item("vj.clip.clear", Some("clearClip"), Some(Run::Context(5))),
        Row::rule(),
        Row::heading(Label::Key("vj.clip.triggerStyle")),
        Row::item("vj.trigger.normal", None, Some(Run::Context(6)))
            .ticked(trigger == Trigger::Normal),
        Row::item("vj.trigger.piano", None, Some(Run::Context(7)))
            .ticked(trigger == Trigger::Piano),
        Row::item("vj.trigger.toggle", None, Some(Run::Context(15)))
            .ticked(trigger == Trigger::Toggle),
    ];
    if !sound {
        rows.push(Row::rule());
        rows.push(Row::heading(Label::Key("vj.clip.resize")));
        rows.push(Row::item("vj.fit.inherit", None, Some(Run::Context(14))).ticked(fit == 0));
        for (at, key) in [
            "videoClip.fit.fit",
            "videoClip.fit.fill",
            "videoClip.fit.stretch",
            "videoClip.fit.none",
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(
                Row::item(key, None, Some(Run::Context(8 + at as u8)))
                    .ticked(usize::from(fit) == at + 1),
            );
        }
    }
    if let Some(on_disk) = video {
        rows.push(Row::rule());
        if !sound {
            rows.push(
                Row::item("vj.clip.thumbnail.update", None, Some(Run::Context(16))).off(!on_disk),
            );
            rows.push(
                Row::item("vj.clip.thumbnail.reset", None, Some(Run::Context(17))).off(!thumbnail),
            );
            rows.push(Row::rule());
        }
        rows.push(Row::item(
            "vj.clip.showInMedia",
            None,
            Some(Run::Context(12)),
        ));
        if on_disk {
            rows.push(Row::item("media.reveal", None, Some(Run::Context(13))));
        }
    }
    rows
}

/// The right-click menu of a group header: Rename (`Context(0)`), fold (1), up (2), down (3), Ungroup (4) and the group
/// it is in ([`GROUP_NEW`] and those after it). Up and down are off where the group is already at the top or the bottom of
/// the grid or of that group.
pub fn vj_group_rows(collapsed: bool, top: bool, bottom: bool, group: &GroupMenu) -> Vec<Row> {
    let mut nested = group.rows(None, Run::Context);
    // What ungroups is the row below, on the group itself.
    nested.retain(|row| row.run != Some(Run::Context(GROUP_UNDO)));
    vec![
        Row::item("vj.group.rename", None, Some(Run::Context(0))),
        Row::item(
            if collapsed {
                "vj.group.expand"
            } else {
                "vj.group.collapse"
            },
            None,
            Some(Run::Context(1)),
        ),
        Row::item("vj.layer.up", None, Some(Run::Context(2))).off(top),
        Row::item("vj.layer.down", None, Some(Run::Context(3))).off(bottom),
        Row::rule(),
        Row::submenu("vj.group.menu", nested),
        Row::item("vj.group.ungroup", None, Some(Run::Context(4))),
    ]
}

/// The right-click menu of a layer header: Rename (`Context(0)`), fold (1), up (2), down (3), the autopilot modes
/// (4 to 7), Remove (8), the colours (9 to 17) and the Group submenu ([`GROUP_NEW`] and those after it).
pub fn vj_layer_rows(layer: &VjLayerMenu, count: usize) -> Vec<Row> {
    let mode = |key: &'static str, n: u8| {
        Row::item(key, None, Some(Run::Context(4 + n))).ticked(layer.autopilot == n)
    };
    vec![
        Row::item("vj.layer.rename", None, Some(Run::Context(0))),
        Row::item(
            if layer.collapsed {
                "vj.layer.expand"
            } else {
                "vj.layer.collapse"
            },
            None,
            Some(Run::Context(1)),
        ),
        Row::item("vj.layer.up", None, Some(Run::Context(2))).off(layer.at + 1 == count),
        Row::item("vj.layer.down", None, Some(Run::Context(3))).off(layer.at == 0),
        Row::submenu("vj.group.menu", layer.group.rows(None, Run::Context)),
        Row::submenu("vj.layer.color", {
            let mut leaves = vec![
                Row::item("vj.color.none", None, Some(Run::Context(9)))
                    .ticked(layer.color.is_none()),
            ];
            leaves.extend(
                [
                    "vj.color.red",
                    "vj.color.orange",
                    "vj.color.yellow",
                    "vj.color.green",
                    "vj.color.teal",
                    "vj.color.blue",
                    "vj.color.purple",
                    "vj.color.pink",
                ]
                .into_iter()
                .zip(xhape_project::vj::LayerColor::ALL)
                .zip(10u8..)
                .map(|((key, color), n)| {
                    Row::item(key, None, Some(Run::Context(n))).ticked(layer.color == Some(color))
                }),
            );
            leaves
        }),
        Row::rule(),
        Row::heading(Label::Key("vj.layer.autopilot")),
        mode("vj.autopilot.off", 0),
        mode("vj.autopilot.next", 1),
        mode("vj.autopilot.previous", 2),
        mode("vj.autopilot.random", 3),
        Row::rule(),
        Row::item("vj.layer.remove", None, Some(Run::Context(8))).off(count == 1),
    ]
}

/// The rows of a menu as the widgets draw them: words from `say`, the keys of `keys` beside the rows.
pub fn entries(rows: &[Row], keys: &Keys, say: &dyn Fn(&str) -> String) -> ModelRc<MenuEntry> {
    let words = |label: &Label| match label {
        Label::Key("") => String::new(),
        Label::Key(key) => say(key),
        Label::Raw(text) => text.clone(),
    };
    let shortcut = |row: &Row| row.action.map(|a| keys.hint(a)).unwrap_or_default();
    ModelRc::new(VecModel::from(
        rows.iter()
            .map(|row| MenuEntry {
                kind: row.kind,
                label: words(&row.label).into(),
                shortcut: shortcut(row).into(),
                checked: row.checked,
                disabled: row.is_off(),
                flag: Default::default(),
                sub: ModelRc::new(VecModel::from(
                    row.sub
                        .iter()
                        .map(|leaf| MenuLeaf {
                            kind: leaf.kind,
                            label: words(&leaf.label).into(),
                            shortcut: shortcut(leaf).into(),
                            checked: leaf.checked,
                            disabled: leaf.is_off(),
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect::<Vec<_>>(),
    ))
}

/// The rows the bar draws: words from `say`, the keys of `keys` beside the rows.
pub fn titles(menus: &[Menu], keys: &Keys, say: &dyn Fn(&str) -> String) -> ModelRc<MenuTitle> {
    let titles: Vec<MenuTitle> = menus
        .iter()
        .map(|menu| MenuTitle {
            title: say(menu.title).into(),
            entries: entries(&menu.rows, keys, say),
        })
        .collect();
    ModelRc::new(VecModel::from(titles))
}

/// What a row does, from the place the bar reports; `None` for a row that is disabled or has nothing yet.
pub fn run_of(menus: &[Menu], menu: i32, row: i32, sub: i32) -> Option<Run> {
    let row = menus
        .get(usize::try_from(menu).ok()?)?
        .rows
        .get(usize::try_from(row).ok()?)?;
    let row = match usize::try_from(sub) {
        Ok(sub) => row.sub.get(sub)?,
        Err(_) => row,
    };
    if row.is_off() { None } else { row.run }
}

// ---- Faceplate ----

/// `HH:MM:SS:FF` of a frame count, the way the readout prints it.
pub fn readout(frame: u64, rate: FrameRate) -> String {
    Timecode::from_frames(frame, rate).display(rate)
}

/// The dot-matrix glyphs of a timecode: the digits, 10 for the colon and 11 for the semicolon of drop-frame.
pub fn glyphs(text: &str) -> Vec<i32> {
    text.chars()
        .filter_map(|c| match c {
            ':' => Some(10),
            ';' => Some(11),
            c => c.to_digit(10).and_then(|d| i32::try_from(d).ok()),
        })
        .collect()
}

pub fn mode_of(state: TransportState) -> TransportMode {
    match state {
        TransportState::Stopped => TransportMode::Stopped,
        TransportState::Playing => TransportMode::Playing,
        TransportState::Paused => TransportMode::Paused,
    }
}

/// The key of the words of a transport state, and of a frame rate.
pub fn state_key(state: TransportState) -> &'static str {
    match state {
        TransportState::Stopped => "transport.state.stopped",
        TransportState::Playing => "transport.state.playing",
        TransportState::Paused => "transport.state.paused",
    }
}

pub fn rate_key(rate: FrameRate) -> &'static str {
    match rate {
        FrameRate::Fps24 => "frameRate.fps24",
        FrameRate::Fps25 => "frameRate.fps25",
        FrameRate::Fps2997Drop => "frameRate.fps2997Drop",
        FrameRate::Fps30 => "frameRate.fps30",
    }
}

/// Whether a device the project names is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Presence {
    #[default]
    Unset,
    Found,
    Missing,
    Unknown,
}

impl Presence {
    /// Several outputs read as one: a single missing device is what the user needs to hear about.
    pub fn worst(all: &[Presence]) -> Presence {
        if all.is_empty() {
            Presence::Unset
        } else if all.contains(&Presence::Missing) {
            Presence::Missing
        } else if all.contains(&Presence::Unknown) {
            Presence::Unknown
        } else {
            Presence::Found
        }
    }
}

/// The presence of the devices an output configuration names.
#[derive(Debug, Clone, Copy, Default)]
pub struct Presences {
    pub audio: Presence,
    pub ltc: Presence,
    pub mtc: Presence,
}

/// What the lamps read.
pub struct LampInput<'a> {
    pub output: &'a OutputConfig,
    pub presence: Presences,
    /// What the running output reported; `None` while none runs.
    pub info: Option<&'a OutputInfo>,
    pub position: Option<&'a Position>,
}

fn lost(mask: u32, index: usize) -> bool {
    index < 32 && (mask >> index) & 1 == 1
}

struct State {
    lamp: LampState,
    status: &'static str,
}

fn row_state(
    configured: bool,
    presence: Presence,
    running: bool,
    lost: bool,
    failed: bool,
) -> State {
    let (lamp, status) = if !configured {
        (LampState::Off, "output.state.off")
    } else if presence == Presence::Missing || failed {
        (LampState::Fault, "output.state.missing")
    } else if lost {
        (LampState::Fault, "output.state.lost")
    } else if running {
        (LampState::On, "output.state.running")
    } else if presence == Presence::Unknown {
        (LampState::Off, "output.state.unknown")
    } else {
        (LampState::Off, "output.state.off")
    };
    State { lamp, status }
}

/// The rows of the Clock, LTC and MTC lamps, as `Lamps` of `Faceplate.tsx` words them.
pub fn lamps(
    input: &LampInput,
    say: &dyn Fn(&str) -> String,
    say1: &dyn Fn(&str, &str) -> String,
) -> Vec<LampRow> {
    let LampInput {
        output,
        presence,
        info,
        position,
    } = input;
    let device_lost = position.is_some_and(|p| p.device_lost);
    let ltc_lost = position.map_or(0, |p| p.ltc_lost);
    let mtc_lost = position.map_or(0, |p| p.mtc_lost);
    let unpaced = position.is_some_and(|p| p.clock_unpaced);
    let running = info.is_some();
    // An empty name is the system's default output, which is what plays when nothing was chosen.
    let device = output
        .audio
        .as_ref()
        .map(|a| a.device_name.as_str())
        .or_else(|| output.ltc.first().map(|l| l.device_name.as_str()))
        .unwrap_or("");
    let clock = if unpaced {
        State {
            lamp: LampState::Fault,
            status: "output.state.fast",
        }
    } else {
        let presence = if presence.audio == Presence::Unset {
            Presence::Found
        } else {
            presence.audio
        };
        row_state(true, presence, running, device_lost, false)
    };

    // What the output reported belongs to the outputs only while it has an entry for each.
    let ltc_info = info.map(|i| &i.ltc).filter(|l| l.len() == output.ltc.len());
    let ltc_details: Vec<String> = output
        .ltc
        .iter()
        .enumerate()
        .map(|(index, one)| {
            if one.device_name == UNASSIGNED_DEVICE {
                return say("setup.unassigned");
            }
            [
                Some(say1("output.channel", &one.channel.to_string())),
                (one.device_name != device).then(|| {
                    if one.device_name.is_empty() {
                        say("output.default")
                    } else {
                        one.device_name.clone()
                    }
                }),
                (device_lost || lost(ltc_lost, index)).then(|| say("output.state.lost")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        })
        .collect();
    // A row with no port chosen is not an output yet.
    let mtc_info = info.map(|i| &i.mtc).filter(|m| m.len() == output.mtc.len());
    let ports: Vec<Option<bool>> = output
        .mtc
        .iter()
        .enumerate()
        .filter(|(_, mtc)| !mtc.port_name.is_empty())
        .map(|(index, _)| mtc_info.map(|m| m[index].ok))
        .collect();
    // The bits of the mask count every row of the project, including those with no port yet.
    let mtc_details: Vec<String> = output
        .mtc
        .iter()
        .enumerate()
        .filter(|(_, mtc)| !mtc.port_name.is_empty())
        .map(|(index, mtc)| {
            if lost(mtc_lost, index) {
                format!("{} · {}", mtc.port_name, say("output.state.lost"))
            } else {
                mtc.port_name.clone()
            }
        })
        .collect();
    let summary = |details: &[String]| match details {
        [] => say("output.notSet"),
        [one] => one.clone(),
        many => say1("output.count", &many.len().to_string()),
    };

    let ltc = row_state(
        !output.ltc.is_empty(),
        presence.ltc,
        ltc_info.is_some_and(|l| l.iter().all(|one| one.ok)),
        device_lost || ltc_lost != 0,
        ltc_info.is_some_and(|l| l.iter().any(|one| !one.ok)),
    );
    let mtc = row_state(
        !ports.is_empty(),
        presence.mtc,
        ports.iter().all(|reported| *reported == Some(true)),
        mtc_lost != 0,
        ports.contains(&Some(false)),
    );
    let row = |state: State, legend: &str, detail: String, tip: String| LampRow {
        state: state.lamp,
        legend: say(legend).into(),
        status: say(state.status).into(),
        detail: detail.into(),
        tip: tip.into(),
    };
    vec![
        row(
            clock,
            "output.clock",
            if device.is_empty() {
                say("output.default")
            } else {
                device.to_owned()
            },
            String::new(),
        ),
        row(
            ltc,
            "output.ltc",
            summary(&ltc_details),
            if ltc_details.len() > 1 || ltc_lost != 0 || device_lost {
                ltc_details.join("\n")
            } else {
                String::new()
            },
        ),
        row(
            mtc,
            "output.mtc",
            summary(&mtc_details),
            if mtc_details.len() > 1 || mtc_lost != 0 {
                mtc_details.join("\n")
            } else {
                String::new()
            },
        ),
    ]
}

/// Where the transport stands, for the readout of the faceplate.
pub struct Readout {
    pub frame: u64,
    pub start: u64,
    pub rate: FrameRate,
    pub mode: TransportState,
}

/// Puts the readout (dot-matrix timecode, state, rate and start) and the output lamps into the faceplate. The app
/// calls it on open and on every change; the screenshot tests call it too, so they draw what the app draws.
pub fn set_faceplate(
    w: &EditorWindow,
    at: &Readout,
    lamps_in: &LampInput,
    say: &dyn Fn(&str) -> String,
    say1: &dyn Fn(&str, &str) -> String,
) {
    let text = readout(at.frame, at.rate);
    w.set_glyphs(ModelRc::new(VecModel::from(glyphs(&text))));
    w.set_timecode(text.into());
    w.set_mode(mode_of(at.mode));
    w.set_state_word(say(state_key(at.mode)).into());
    w.set_rate(say(rate_key(at.rate)).into());
    w.set_start_text(say1("readout.start", &readout(at.start, at.rate)).into());
    w.set_lamps(ModelRc::new(VecModel::from(lamps(lamps_in, say, say1))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::Key;

    fn key(k: Key) -> String {
        char::from(k).to_string()
    }

    fn view(id: &'static str, keys: &[&str]) -> ActionView {
        ActionView {
            id,
            group: "transport",
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            defaults: Vec::new(),
            locked: id == "new",
            edit_only: false,
        }
    }

    #[test]
    fn a_key_press_should_be_written_as_the_keymap_writes_it() {
        assert_eq!(
            combo_of("s", true, false, true, false).as_deref(),
            Some("Mod+Shift+S")
        );
        assert_eq!(
            combo_of(" ", false, false, false, false).as_deref(),
            Some("Space")
        );
        assert_eq!(
            combo_of(&key(Key::LeftArrow), false, true, false, false).as_deref(),
            Some("Alt+ArrowLeft")
        );
        assert_eq!(
            combo_of(&key(Key::LeftArrow), false, false, true, false).as_deref(),
            Some("Shift+ArrowLeft")
        );
        // The character carries its Shift; the command key counts as Mod.
        assert_eq!(
            combo_of("+", false, false, true, true).as_deref(),
            Some("Mod++")
        );
        assert_eq!(
            combo_of("1", true, false, false, false).as_deref(),
            Some("Mod+1")
        );
        assert_eq!(
            combo_of(&key(Key::F2), false, false, false, false).as_deref(),
            Some("F2")
        );
        assert_eq!(
            combo_of(&key(Key::F5), false, false, false, false).as_deref(),
            Some("F5")
        );
    }

    #[test]
    fn a_modifier_alone_should_be_no_key() {
        for k in [Key::Shift, Key::Control, Key::Alt, Key::Meta, Key::CapsLock] {
            assert_eq!(combo_of(&key(k), false, false, true, false), None);
        }
        assert_eq!(combo_of("", false, false, false, false), None);
    }

    #[test]
    fn keys_should_find_the_action_and_print_the_first_key() {
        let keys = Keys::new(&[
            view("new", &["Mod+N"]),
            view("redo", &["Mod+Shift+Z", "Mod+Y"]),
            view("split", &[]),
        ]);
        assert_eq!(keys.find("Mod+Y").map(|b| b.action.as_str()), Some("redo"));
        assert!(keys.find("Mod+N").is_some_and(|b| b.locked));
        assert_eq!(keys.find("Mod+Q"), None);
        assert_eq!(
            keys.hint("redo"),
            spell("Mod+Shift+Z", cfg!(target_os = "macos"))
        );
        assert_eq!(keys.hint("split"), "");
    }

    #[test]
    fn spell_should_print_a_combination_for_a_menu() {
        assert_eq!(spell("Mod+Shift+S", false), "Ctrl+⇧+S");
        assert_eq!(spell("Mod+Shift+S", true), "⌘+⇧+S");
        assert_eq!(spell("Mod++", false), "Ctrl++");
        assert_eq!(spell("Alt+ArrowLeft", false), "Alt+←");
        assert_eq!(spell("Space", false), "Space");
    }

    fn state() -> MenuState {
        MenuState {
            timelines: vec![("Main".into(), true)],
            ..MenuState::default()
        }
    }

    #[test]
    fn the_menus_should_wire_what_has_a_backend_and_disable_the_rest() {
        let m = menus(&state());
        let file = &m[0].rows;
        assert_eq!(run_of(&m, 0, 0, -1), Some(Run::New));
        assert_eq!(file[3].run, Some(Run::Save));
        assert_eq!(run_of(&m, 0, 7, 0), Some(Run::ImportFiles(false)));
        assert_eq!(run_of(&m, 0, 8, -1), Some(Run::Media));
        assert_eq!(run_of(&m, 0, 9, 2), Some(Run::LtcWav));
        assert_eq!(run_of(&m, 0, 11, -1), Some(Run::Preferences));
        // Nothing to undo yet.
        assert_eq!(run_of(&m, 1, 0, -1), None);
        let m = menus(&MenuState {
            can_undo: true,
            ..state()
        });
        assert_eq!(run_of(&m, 1, 0, -1), Some(Run::Undo));
        assert_eq!(run_of(&m, 1, 1, -1), None);
        assert_eq!(run_of(&m, 99, 0, -1), None);
    }

    #[test]
    fn every_action_of_the_keymap_should_do_something() {
        for action in xhape_project::keymap::ACTIONS {
            assert!(Run::of_action(action.id).is_some(), "{}", action.id);
        }
    }

    #[test]
    fn every_row_of_the_menus_should_do_something() {
        let rows = |row: &Row| std::iter::once(row.clone()).chain(row.sub.clone());
        let idle = MenuState {
            timelines: vec![("One".into(), false), (String::new(), true)],
            track: Some(TrackMenu::default()),
            ..MenuState::default()
        };
        for row in menus(&idle)
            .iter()
            .flat_map(|m| m.rows.iter().flat_map(rows))
        {
            assert!(
                row.kind != MenuKind::Item || row.run.is_some(),
                "{:?} has no function",
                row.label
            );
        }
    }

    #[test]
    fn the_track_and_timeline_menus_should_wait_for_what_they_act_on() {
        let on = |s: &MenuState, menu: usize, run: Run| {
            let menus = menus(s);
            let mut rows = menus[menu]
                .rows
                .iter()
                .flat_map(|r| [r].into_iter().chain(&r.sub));
            !rows.find(|r| r.run == Some(run)).unwrap().is_off()
        };
        let one = state();
        assert!(on(&one, 2, Run::AddTrack(NewTrack::Osc)));
        assert!(!on(&one, 2, Run::RenameTrack), "no track is selected");
        assert!(!on(&one, 3, Run::DeleteTimeline), "it is the only one");
        let mut two = MenuState {
            timelines: vec![("A".into(), true), ("B".into(), false)],
            track: Some(TrackMenu {
                first: true,
                ..TrackMenu::default()
            }),
            ..state()
        };
        assert!(on(&two, 2, Run::RenameTrack));
        assert!(!on(&two, 2, Run::MoveTrack(false)), "it is the first one");
        assert!(on(&two, 2, Run::MoveTrack(true)));
        assert!(on(&two, 3, Run::StepTimeline(true)));
        assert!(!on(&two, 3, Run::StepTimeline(false)));
        assert!(on(&two, 3, Run::GoToTimeline(1)));
        two.playing = true;
        assert!(!on(&two, 3, Run::StepTimeline(true)), "the show plays");
        assert!(on(&two, 5, Run::Panic));
    }

    #[test]
    fn a_locked_show_should_keep_to_the_show() {
        let m = menus(&MenuState {
            show_locked: true,
            can_undo: true,
            ..state()
        });
        assert_eq!(run_of(&m, 0, 0, -1), None, "New");
        assert_eq!(run_of(&m, 1, 0, -1), None, "Undo");
        assert_eq!(run_of(&m, 0, 3, -1), Some(Run::Save), "Save stays");
    }

    #[test]
    fn a_prepared_setlist_should_disable_edit_even_when_stopped() {
        let mut s = MenuState {
            live: true,
            prepared: true,
            ..state()
        };
        assert_eq!(run_of(&menus(&s), 4, 0, -1), None);
        s.prepared = false;
        assert_eq!(run_of(&menus(&s), 4, 0, -1), Some(Run::ViewEdit));
    }

    #[test]
    fn the_view_cannot_leave_the_one_that_plays() {
        let m = menus(&MenuState {
            playing: true,
            ..state()
        });
        assert_eq!(run_of(&m, 4, 1, -1), None, "Live while Edit plays");
        let m = menus(&MenuState {
            playing: true,
            live: true,
            ..state()
        });
        assert_eq!(run_of(&m, 4, 0, -1), None, "Edit while Live plays");
        assert!(m[4].rows[1].checked);
    }

    #[test]
    fn the_readout_should_print_drop_frame_with_a_semicolon() {
        assert_eq!(readout(0, FrameRate::Fps25), "00:00:00:00");
        assert_eq!(readout(25 * 3661 + 3, FrameRate::Fps25), "01:01:01:03");
        let df = readout(1800, FrameRate::Fps2997Drop);
        assert!(df.contains(';'), "{df}");
        assert_eq!(glyphs("01:02;03"), vec![0, 1, 10, 0, 2, 11, 0, 3]);
    }

    fn say(key: &str) -> String {
        key.to_owned()
    }
    fn say1(key: &str, value: &str) -> String {
        format!("{key}:{value}")
    }

    fn ltc_output() -> OutputConfig {
        OutputConfig {
            ltc: vec![xhape_project::LtcOutput {
                device_name: "Card".into(),
                channel: 2,
                level: None,
                offset_ms: None,
            }],
            ..OutputConfig::default()
        }
    }

    #[test]
    fn the_lamps_should_say_which_output_is_not_set_and_which_is_missing() {
        let output = ltc_output();
        let rows = lamps(
            &LampInput {
                output: &output,
                presence: Presences {
                    audio: Presence::Unset,
                    ltc: Presence::Missing,
                    mtc: Presence::Unset,
                },
                info: None,
                position: None,
            },
            &say,
            &say1,
        );
        let status: Vec<_> = rows.iter().map(|r| r.status.to_string()).collect();
        assert_eq!(
            status,
            [
                "output.state.off",
                "output.state.missing",
                "output.state.off"
            ]
        );
        assert_eq!(rows[1].state, LampState::Fault);
        assert_eq!(rows[2].detail, "output.notSet");
        assert_eq!(rows[1].detail, "output.channel:2");
    }

    #[test]
    fn a_lamp_should_fault_when_its_output_is_lost_or_the_clock_runs_fast() {
        let output = ltc_output();
        let position = Position {
            state: TransportState::Playing,
            frame: 0,
            position_samples: 0,
            device_lost: false,
            ltc_lost: 1,
            mtc_lost: 0,
            metronome_lost: false,
            operator_lost: false,
            clock_unpaced: true,
        };
        let rows = lamps(
            &LampInput {
                output: &output,
                presence: Presences::default(),
                info: None,
                position: Some(&position),
            },
            &say,
            &say1,
        );
        assert_eq!(rows[0].status, "output.state.fast");
        assert_eq!(rows[1].state, LampState::Fault);
        assert_eq!(rows[1].status, "output.state.lost");
        assert!(rows[1].tip.contains("output.state.lost"));
    }
}
