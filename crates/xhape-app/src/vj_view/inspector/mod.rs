//! The inspectors of the VJ screen (plan item V4): what the Clip, Layer, Group, Composition and Dashboard panels
//! show of the selection, as rows of controls, and the edit each control comes to. Every row is drawn from what
//! the backend describes (the effect catalogue, the numbers of a generator, the ranges of a modulation), so a new
//! effect or generator needs no code here. Nothing in this module knows Slint: the screen draws the rows and says
//! what the user did (a position along a slider, a typed text, a pick); the answer is the edit to make.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use crate::luts::LutFile;
use xhape_project::mapping::VideoScreen;
use xhape_project::vj::{MasterColour, Scope, VjOp, followed, reference};
use xhape_project::vj_mapping::Target;
use xhape_project::vj_modulation::Curve;

mod build;
mod colour;
mod dashboard;
mod effects;
mod graph;
mod live;
mod mappings;
mod modulation;
mod params;
#[cfg(test)]
mod tests;

pub use build::rows;
pub use live::{commit, drag};
pub use mappings::{Filter, dmx_uses, target_word};
pub(crate) use modulation::beat_label;

/// A text of the screen: its own, or the words of a key of `src/i18n` (the first of a list that has words).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    Raw(String),
    Key(String),
    /// The first key that has words, and else the text it is given.
    First(Vec<String>, String),
    /// A key whose words take one value.
    With(String, String),
    /// Words one after the other, set apart by the text (a place and what of it: `Layer 1 · Video`).
    Join(Vec<Word>, &'static str),
}

impl Word {
    pub fn key(key: impl Into<String>) -> Self {
        Self::Key(key.into())
    }

    pub fn raw(text: impl Into<String>) -> Self {
        Self::Raw(text.into())
    }

    pub fn with(key: impl Into<String>, value: impl ToString) -> Self {
        Self::With(key.into(), value.to_string())
    }

    /// Words that follow one another, set apart by `apart`.
    pub fn join(parts: Vec<Self>, apart: &'static str) -> Self {
        Self::Join(parts, apart)
    }

    /// The first of `keys` that has words, and else `fallback`.
    pub fn first(keys: &[String], fallback: &str) -> Self {
        Self::First(keys.to_vec(), fallback.to_owned())
    }

    /// The keys it asks the words of.
    pub fn keys(&self) -> Vec<&str> {
        match self {
            Self::Raw(_) => Vec::new(),
            Self::Key(key) | Self::With(key, _) => vec![key],
            Self::First(keys, _) => keys.iter().map(String::as_str).collect(),
            Self::Join(parts, _) => parts.iter().flat_map(Self::keys).collect(),
        }
    }

    /// The text, asking `say` for the words of a key and `with` for those of a key with a value. A key that has no
    /// words answers itself.
    pub fn text(
        &self,
        say: &dyn Fn(&str) -> String,
        with: &dyn Fn(&str, &str) -> String,
    ) -> String {
        match self {
            Self::Raw(text) => text.clone(),
            Self::Key(key) => say(key),
            Self::With(key, value) => with(key, value),
            Self::First(keys, fallback) => {
                for key in keys {
                    let text = say(key);
                    if text != *key {
                        return text;
                    }
                }
                fallback.clone()
            }
            Self::Join(parts, apart) => parts
                .iter()
                .map(|part| part.text(say, with))
                .collect::<Vec<_>>()
                .join(apart),
        }
    }
}

/// The panels of the inspector, in the order of its tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Clip,
    Layer,
    Group,
    Composition,
    Dashboard,
    Mappings,
}

impl Tab {
    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::Clip,
            1 => Self::Layer,
            2 => Self::Group,
            3 => Self::Composition,
            4 => Self::Dashboard,
            5 => Self::Mappings,
            _ => return None,
        })
    }
}

/// What the screen keeps of the inspector besides the selection: the tab, and what is folded or open.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub tab: Tab,
    /// The group the Group tab shows.
    pub group: Option<String>,
    /// The sections, effects and mappings folded shut, by their stable ids.
    pub folded: HashSet<String>,
    /// The settings whose modulation is open, by [`modulation::key`].
    pub open: HashSet<String>,
    /// The knob of the dashboard whose name, modulation and links are shown.
    pub knob: usize,
    /// The kind of source the Mappings panel lists.
    pub filter: Filter,
    /// Whether map mode is on, which the panel's switch shows (the screen keeps the mode, not this).
    pub map_on: bool,
    /// The dashboard knob being linked, which its key shows (the screen keeps this too).
    pub linking: Option<(Scope, usize)>,
    /// The videos whose codec decodes forward only, so that playing them backwards or fast is heavy.
    pub heavy: HashSet<String>,
    /// The file of the selected clip has sound.
    pub heard: bool,
    /// The cameras a Live input can show, as `(name, label)`, listed when one is selected.
    pub cameras: Vec<(String, String)>,
    /// The screens of the output, whose slices an outline or a chaser can choose.
    pub screens: Vec<VideoScreen>,
    /// The files of the LUT library, listed while a LUT effect is shown.
    pub luts: Vec<LutFile>,
}

impl State {
    /// Takes in what a control asked of the screen itself; whether the rows are to be made again.
    pub fn apply(&mut self, act: &Do) -> bool {
        match act {
            Do::Fold(id) => {
                if !self.folded.remove(id) {
                    self.folded.insert(id.clone());
                }
                true
            }
            Do::Open(key) => {
                if !self.open.remove(key) {
                    self.open.insert(key.clone());
                }
                true
            }
            Do::Start(key, _) => {
                self.open.insert(key.clone());
                true
            }
            Do::Knob(_, knob) => {
                self.knob = *knob;
                true
            }
            Do::Filter(filter) => {
                self.filter = *filter;
                true
            }
            _ => false,
        }
    }
}

/// What is selected on the grid, for the Clip and Layer tabs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Focus<'a> {
    pub clip: Option<&'a str>,
    pub layer: Option<&'a str>,
}

/// What a control asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Nothing,
    /// An edit of the project.
    Edit(VjOp),
    /// Folds an inspector section or an effect shut, or opens it (by id).
    Fold(String),
    /// Opens the modulation of a setting, or closes it (by [`modulation::key`]).
    Open(String),
    /// A modulation starts on a setting: the edit, and its rows open.
    Start(String, VjOp),
    /// Sets the cue of a clip where the playhead is.
    SetCue {
        clip: String,
        index: usize,
    },
    /// Jumps to the cue of a clip.
    Jump {
        clip: String,
        index: usize,
    },
    /// Picks a knob of the dashboard of a scope.
    Knob(Scope, usize),
    /// Starts linking a knob of the dashboard of a scope to the numbers picked, or stops it.
    Link(Scope, usize),
    /// Opens the menu of presets of an effect or a stack, under the key that was pressed.
    Presets(super::presets::Menu),
    /// Turns map mode on or off.
    MapMode,
    /// Picks a `.xhapemap` file to read the mappings of, and the one to write them to.
    ImportMappings,
    ExportMappings,
    /// Reads the preset of a controller into the mappings.
    ControllerPreset(xhape_project::vj_mapfile::Controller),
    /// Opens the window that converts the video of the clip to HAP.
    ConvertHap(String),
    /// Finds the tempo of the sound of a video (by asset id) and records it as its source BPM.
    DetectBpm(String),
    /// Picks a `.cube` file for a LUT effect (by its id).
    LoadLut(String),
    /// Gives a LUT effect (by its id) the file of the LUT library at a path.
    UseLut {
        effect: String,
        path: PathBuf,
    },
    /// Picks an image file and shows it in a Media node of the graph of a clip.
    ImportGraphImage {
        clip: String,
        node: String,
    },
    /// Shows the folder of the LUT library.
    OpenLutFolder,
    /// Lists only the mappings of this kind of source.
    Filter(Filter),
    /// Opens a page in the browser, by the name of its link.
    Web(&'static str),
}

/// What a setting is modulated by, and whether its rows are open.
#[derive(Clone)]
pub struct Mod {
    pub on: bool,
    pub open: bool,
    key: String,
    /// The edit that starts a modulation on it.
    start: Option<VjOp>,
}

impl Mod {
    /// What pressing the button of the modulation does: it starts one, or opens and closes its rows.
    pub fn press(&self) -> Do {
        match (&self.start, self.on) {
            (Some(op), false) => Do::Start(self.key.clone(), op.clone()),
            _ => Do::Open(self.key.clone()),
        }
    }
}

type Setter<T> = Rc<dyn Fn(T) -> Option<VjOp>>;

/// A number, as the screen draws it: a slider, a handle to scrub it by and a box to type it in.
#[derive(Clone)]
pub struct Number {
    /// The tag on the handle, and what the number is called for a screen reader.
    pub tag: Word,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// What the shown number is the value times: 100 for a percent.
    pub shown: f64,
    pub unit: String,
    pub decimals: usize,
    /// How much a pixel of dragging moves it, in its own units.
    pub per_pixel: f64,
    /// How much an arrow key moves it.
    pub step: f64,
    pub whole: bool,
    /// The slider goes by ratios, for a range whose short values matter as much as its long ones.
    pub ratio: bool,
    pub modulation: Option<Mod>,
    /// What a mapping of it drives, in map mode.
    pub map: Option<Target>,
    set: Setter<f64>,
}

impl Number {
    pub(crate) fn new(
        tag: Word,
        value: f64,
        (min, max): (f64, f64),
        default: f64,
        set: impl Fn(f64) -> Option<VjOp> + 'static,
    ) -> Self {
        Self {
            tag,
            value,
            min,
            max,
            default,
            shown: 1.0,
            unit: String::new(),
            decimals: 2,
            per_pixel: (max - min) / 160.0,
            step: (max - min) / 100.0,
            whole: false,
            ratio: false,
            modulation: None,
            map: None,
            set: Rc::new(set),
        }
    }

    /// Counted in percent: a hundred times the value, no decimals.
    pub(crate) fn percent(mut self) -> Self {
        self.shown = 100.0;
        self.unit = "%".into();
        self.decimals = 0;
        self
    }

    pub(crate) fn unit(mut self, unit: &str, decimals: usize) -> Self {
        self.unit = unit.into();
        self.decimals = decimals;
        self
    }

    /// Written as the value times `shown`.
    pub(crate) fn scaled(mut self, shown: f64) -> Self {
        self.shown = shown;
        self
    }

    #[allow(dead_code)]
    pub(crate) fn whole(mut self) -> Self {
        self.whole = true;
        self.decimals = 0;
        self.step = 1.0;
        self.per_pixel = ((self.max - self.min) / 160.0).max(0.05);
        self
    }

    /// The slider goes by ratios; the range starts above zero.
    pub(crate) fn by_ratio(mut self) -> Self {
        self.ratio = true;
        self
    }

    pub(crate) fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    pub(crate) fn mapped(mut self, target: Target) -> Self {
        self.map = Some(target);
        self
    }

    pub(crate) fn modulated(mut self, modulation: Option<Mod>) -> Self {
        self.modulation = modulation;
        self
    }

    /// The number as it is written.
    pub fn text(&self) -> String {
        format!("{:.*}", self.decimals, self.value * self.shown)
    }

    /// How far along the slider the value is, 0 to 1.
    pub fn fraction(&self) -> f64 {
        if self.ratio {
            ((self.value / self.min).ln() / (self.max / self.min).ln()).clamp(0.0, 1.0)
        } else if self.max > self.min {
            ((self.value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The edit of setting the number to `value`, brought into its range.
    pub fn at(&self, value: f64) -> Option<VjOp> {
        if !value.is_finite() {
            return None;
        }
        let value = value.clamp(self.min, self.max);
        (self.set)(if self.whole { value.round() } else { value })
    }

    /// The number a position along the slider says.
    pub fn along(&self, fraction: f64) -> f64 {
        let fraction = fraction.clamp(0.0, 1.0);
        if self.ratio {
            self.min * (self.max / self.min).powf(fraction)
        } else {
            self.min + (self.max - self.min) * fraction
        }
    }

    /// The number a drag of `pixels` from `from` comes to; `fine` is a tenth of it.
    pub fn dragged(&self, from: f64, pixels: f64, fine: bool) -> f64 {
        from + pixels * self.per_pixel * if fine { 0.1 } else { 1.0 }
    }

    /// A text typed in the box, in the shown units; `None` when it is not a number.
    pub fn typed(&self, text: &str) -> Option<f64> {
        let number: f64 = text.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
        Some(number / self.shown)
    }

    /// The number an arrow key makes of the one shown: one step, ten with `fine`.
    pub fn stepped(&self, direction: i32, fine: bool) -> f64 {
        self.value + f64::from(direction) * self.step * if fine { 10.0 } else { 1.0 }
    }
}

/// A button of a row: an icon or a few letters, lit while it is on.
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub icon: &'static str,
    pub text: String,
    pub label: Word,
    pub on: bool,
    pub disabled: bool,
    pub act: Do,
    /// What an Alt-click does instead.
    pub alt: Option<Do>,
    /// What a mapping of it drives, in map mode.
    pub map: Option<Target>,
}

impl Button {
    pub(crate) fn icon(icon: &'static str, label: &str, act: Do) -> Self {
        Self {
            icon,
            text: String::new(),
            label: Word::key(label),
            on: false,
            disabled: false,
            act,
            alt: None,
            map: None,
        }
    }

    pub(crate) fn text(text: &str, label: Word, act: Do) -> Self {
        Self {
            icon: "",
            text: text.into(),
            label,
            on: false,
            disabled: false,
            act,
            alt: None,
            map: None,
        }
    }

    pub(crate) fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn mapped(mut self, target: Target) -> Self {
        self.map = Some(target);
        self
    }
}

/// An option of a select: an item, or a heading over the items after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub word: Word,
    pub heading: bool,
}

/// The head of a section, or of an effect with its buttons.
#[derive(Clone, Default)]
pub struct Head {
    pub buttons: Vec<Button>,
    /// For an effect: whether it is folded shut, which its name toggles.
    pub fold: Option<(String, bool)>,
    /// Drawn dim: the effect is bypassed.
    pub dim: bool,
    /// A second line of small text under the name.
    pub count: Option<Word>,
}

/// What a row holds.
#[derive(Clone)]
pub enum Control {
    Head(Head),
    /// The clip transport strip, with live data supplied separately by the native view.
    Transport,
    /// Words, as the label.
    Note,
    /// A fact the row states beside its label, which cannot be changed here.
    Value(Word),
    /// One number, or two that belong together (X and Y).
    Numbers(Vec<Number>),
    Segments {
        options: Vec<Word>,
        current: usize,
        pick: Setter<usize>,
    },
    Select {
        options: Vec<Choice>,
        current: Option<usize>,
        pick: Setter<usize>,
    },
    Colour {
        value: String,
        set: Setter<String>,
        /// The master colours of the grid, to follow one.
        masters: Rc<Vec<MasterColour>>,
        /// Whether the field can follow a master (the colour of a master itself cannot).
        can_link: bool,
        /// Whether its palette is open under the row.
        open: bool,
    },
    Flag {
        on: bool,
        set: Setter<bool>,
    },
    /// The curve of an envelope, drawn, with keyframes to drag.
    Curve {
        curve: Curve,
        smooth: bool,
        set: Setter<Curve>,
    },
    Text {
        value: String,
        placeholder: Word,
        set: Setter<String>,
    },
    Buttons(Vec<Button>),
    /// A switch whose flip is not an edit of the project: what it asks for.
    Switch {
        on: bool,
        act: Do,
    },
    /// A dropdown of actions, under a title that says what is chosen; each item asks for something.
    Menu {
        title: Word,
        items: Vec<MenuItem>,
        /// Whether the items are ticks, several at once: the list stays open while they are pressed.
        ticks: bool,
    },
}

/// An item of a menu: its words, whether it is the one chosen and what it asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub word: Word,
    pub on: bool,
    pub act: Do,
}

/// One row of an inspector.
#[derive(Clone)]
pub struct Row {
    /// What the row is, the same from one drawing to the next while it is the same row.
    pub id: String,
    pub label: Word,
    pub hint: Option<Word>,
    /// 1 for the rows of a modulation, under their setting.
    pub depth: u8,
    pub control: Control,
    /// What a mapping of the whole row drives, in map mode.
    pub map: Option<Target>,
    /// The icons that stand for the options of a segmented control, whose words are then tooltips; empty for words.
    pub icons: &'static [&'static str],
    /// The options of a segmented control, by their place, that this row shows but cannot choose.
    pub off: &'static [usize],
    /// The options of a select, by their place, that ask for something instead of being an edit.
    pub asks: Vec<(usize, Do)>,
}

impl Row {
    pub(crate) fn icons(mut self, icons: &'static [&'static str]) -> Self {
        self.icons = icons;
        self
    }

    pub(crate) fn off(mut self, off: &'static [usize]) -> Self {
        self.off = off;
        self
    }

    pub(crate) fn new(id: impl Into<String>, label: Word, control: Control) -> Self {
        Self {
            id: id.into(),
            label,
            hint: None,
            depth: 0,
            control,
            map: None,
            icons: &[],
            off: &[],
            asks: Vec::new(),
        }
    }

    pub(crate) fn note(id: impl Into<String>, label: Word) -> Self {
        Self::new(id, label, Control::Note)
    }

    pub(crate) fn head(id: impl Into<String>, label: Word, head: Head) -> Self {
        Self::new(id, label, Control::Head(head))
    }

    /// A top-level section, ending at the next section (nested effect heads do not end it).
    pub(crate) fn section(id: impl Into<String>, label: Word, mut head: Head) -> Self {
        let id = id.into();
        head.fold = Some((format!("section:{id}"), false));
        Self::head(id, label, head)
    }

    pub(crate) fn numbers(id: impl Into<String>, label: Word, numbers: Vec<Number>) -> Self {
        Self::new(id, label, Control::Numbers(numbers))
    }

    pub(crate) fn hint(mut self, hint: Word) -> Self {
        self.hint = Some(hint);
        self
    }

    pub(crate) fn mapped(mut self, target: Target) -> Self {
        self.map = Some(target);
        self
    }

    pub(crate) fn deep(mut self) -> Self {
        self.depth = 1;
        self
    }

    /// The numbers of the row.
    pub fn number(&self, field: usize) -> Option<&Number> {
        match &self.control {
            Control::Numbers(numbers) => numbers.get(field),
            _ => None,
        }
    }

    /// What picking the option `at` of a segmented control or a select asks for.
    pub fn choose(&self, at: usize) -> Do {
        if let Some((_, act)) = self.asks.iter().find(|(place, _)| *place == at) {
            return act.clone();
        }
        self.pick(at).map_or(Do::Nothing, Do::Edit)
    }

    /// The edit of picking the option `at` of a segmented control or a select.
    pub fn pick(&self, at: usize) -> Option<VjOp> {
        match &self.control {
            Control::Segments { .. } if self.off.contains(&at) => None,
            Control::Segments { pick, .. } | Control::Select { pick, .. } => pick(at),
            _ => None,
        }
    }

    pub fn flag(&self, on: bool) -> Option<VjOp> {
        match &self.control {
            Control::Flag { set, .. } => set(on),
            _ => None,
        }
    }

    /// The edit of what `change` makes of the curve of the row; `None` when it can make nothing of it.
    pub fn curve(&self, change: impl FnOnce(&Curve) -> Option<Curve>) -> Option<VjOp> {
        match &self.control {
            Control::Curve { curve, set, .. } => set(change(curve)?),
            _ => None,
        }
    }

    /// What flipping the switch of the row to `on` asks for.
    pub fn flip(&self, on: bool) -> Do {
        match &self.control {
            Control::Switch { act, .. } => act.clone(),
            _ => self.flag(on).map_or(Do::Nothing, Do::Edit),
        }
    }

    /// The edit of a colour or a text typed in the row.
    pub fn text(&self, text: String) -> Option<VjOp> {
        match &self.control {
            Control::Colour { set, .. } | Control::Text { set, .. } => set(text),
            _ => None,
        }
    }

    /// What a colour field's text comes to. Besides a colour it can say `@master:<id>` (follow that master),
    /// `@new` (a new master of the colour, which the field follows, named with `id`), `@unlink` (keep the colour
    /// of the master followed), `@remove` (remove the master followed, which leaves its colour in every field) and `@rename:<name>` (rename the master followed). A colour typed in a field that
    /// follows a master sets the master. `None` for a row that is not a colour.
    pub fn colour_edits(&self, text: &str, id: &str) -> Option<Vec<VjOp>> {
        let Control::Colour {
            value,
            set,
            masters,
            ..
        } = &self.control
        else {
            return None;
        };
        let master = followed(value).filter(|id| masters.iter().any(|m| m.id == *id));
        let current = master
            .and_then(|id| masters.iter().find(|m| m.id == id))
            .map_or(value.as_str(), |m| m.colour.as_str());
        let ops = if text == "@new" {
            let add = VjOp::MasterColourAdd {
                id: id.to_owned(),
                name: format!("Master {}", masters.len() + 1),
                colour: current.to_owned(),
            };
            set(reference(id)).map(|link| vec![add, link])
        } else if text == "@unlink" {
            set(current.to_owned()).map(|op| vec![op])
        } else if text == "@remove" {
            master.map(|master| {
                vec![VjOp::MasterColourRemove {
                    id: master.to_owned(),
                }]
            })
        } else if let Some(name) = text.strip_prefix("@rename:") {
            master.map(|master| {
                vec![VjOp::MasterColourRename {
                    id: master.to_owned(),
                    name: name.to_owned(),
                }]
            })
        } else if followed(text).is_some() {
            set(text.to_owned()).map(|op| vec![op])
        } else if let Some(master) = master {
            Some(vec![VjOp::MasterColourSet {
                id: master.to_owned(),
                colour: text.to_owned(),
            }])
        } else {
            set(text.to_owned()).map(|op| vec![op])
        };
        Some(ops.unwrap_or_default())
    }

    /// What button `at` asks for; with `alt`, what an Alt-click does.
    pub fn press(&self, at: usize, alt: bool) -> Do {
        let buttons = match &self.control {
            Control::Menu { items, .. } => {
                return items.get(at).map_or(Do::Nothing, |item| item.act.clone());
            }
            Control::Buttons(buttons) => buttons,
            Control::Head(head) => &head.buttons,
            _ => return Do::Nothing,
        };
        match buttons.get(at) {
            Some(button) if !button.disabled => match (&button.alt, alt) {
                (Some(act), true) => act.clone(),
                _ => button.act.clone(),
            },
            _ => Do::Nothing,
        }
    }

    /// What the name of an effect asks for: folding it. A colour's swatch opens its palette.
    pub fn fold(&self) -> Do {
        match &self.control {
            Control::Colour { .. } => Do::Open(colour::key(&self.id)),
            Control::Head(Head {
                fold: Some((id, _)),
                ..
            }) => Do::Fold(id.clone()),
            _ => Do::Nothing,
        }
    }
}
