//! The inspector of the VJ screen: the rows of `ui/vj-inspector.slint` and what is written into them. What a row
//! is and what a control of it does is `xhape_app::vj_view::inspector`; this turns its rows into the model of the
//! screen, writing only the rows that differ so that a control being dragged stays where it is, and keeps the
//! state the rows are drawn from (the tab, what is folded or open).

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::vj_view::inspector::{
    self, Button, Choice, Control, Do, Focus, Number, Row, State, Tab, Word,
};
use xhape_project::Project;

use crate::live::Say;
use crate::{InspectorData, MenuEntry, MenuKind, Segment, VjButton, VjNumber, VjParam, VjWindow};

/// A number being scrubbed by its handle: which, and what it was when the hand took hold of it.
#[derive(Debug, Clone)]
pub struct Scrub {
    pub row: String,
    pub field: usize,
    pub from: f64,
}

#[derive(Default)]
pub struct InspectorView {
    model: Rc<VecModel<VjParam>>,
    /// The rows as the backend gave them, for the controls that name one by its place.
    rows: Vec<Row>,
    /// What each row of the model shows, as text: a row is written only when this differs.
    sigs: Vec<String>,
    pub state: State,
    /// The scrub under the hand, and whether a move of the hand has been previewed since it began.
    pub scrub: Option<Scrub>,
    pub moved: bool,
    /// The project or what the rows are drawn from changed since they were made.
    dirty: bool,
    /// The tab written into the window.
    tab: i32,
}

fn text(word: &Word, say: &Say<'_>) -> String {
    word.text(say.plain, say.with)
}

fn entry(kind: MenuKind, label: String) -> MenuEntry {
    MenuEntry {
        kind,
        label: label.into(),
        shortcut: Default::default(),
        checked: false,
        disabled: false,
        sub: ModelRc::default(),
    }
}

fn colour(hex: &str) -> slint::Color {
    let byte = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(0)
    };
    slint::Color::from_rgb_u8(byte(1), byte(3), byte(5))
}

fn number(number: &Number, say: &Say<'_>, sig: &mut String) -> VjNumber {
    let tag = text(&number.tag, say);
    let shown = number.text();
    let modulation = number.modulation.as_ref();
    sig.push_str(&format!(
        "[{tag}|{shown}|{}|{:.4}|{}{}]",
        number.unit,
        number.fraction(),
        modulation.is_some_and(|m| m.on),
        modulation.is_some_and(|m| m.open),
    ));
    VjNumber {
        present: true,
        tag: tag.into(),
        text: shown.into(),
        unit: number.unit.as_str().into(),
        fraction: number.fraction() as f32,
        can_modulate: modulation.is_some(),
        modulated: modulation.is_some_and(|m| m.on),
        open: modulation.is_some_and(|m| m.open),
    }
}

fn buttons(buttons: &[Button], say: &Say<'_>, sig: &mut String) -> ModelRc<VjButton> {
    let list: Vec<VjButton> = buttons
        .iter()
        .map(|button| {
            let tip = text(&button.label, say);
            sig.push_str(&format!(
                "<{}|{}|{tip}|{}{}>",
                button.icon, button.text, button.on, button.disabled
            ));
            VjButton {
                icon: button.icon.into(),
                text: button.text.as_str().into(),
                tip: tip.into(),
                on: button.on,
                disabled: button.disabled,
                menu: matches!(button.act, Do::Presets(_)),
            }
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(list)))
}

fn choices(options: &[Choice], say: &Say<'_>, sig: &mut String) -> ModelRc<MenuEntry> {
    let list: Vec<MenuEntry> = options
        .iter()
        .map(|choice| {
            let label = text(&choice.word, say);
            sig.push_str(&format!("({label}|{})", choice.heading));
            entry(
                if choice.heading {
                    MenuKind::Heading
                } else {
                    MenuKind::Item
                },
                label,
            )
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(list)))
}

/// What a row shows, and the text of everything it shows.
fn slint_row(row: &Row, say: &Say<'_>) -> (VjParam, String) {
    let label = text(&row.label, say);
    let hint = row
        .hint
        .as_ref()
        .map(|hint| text(hint, say))
        .unwrap_or_default();
    let mut sig = format!("{}|{label}|{hint}|{}|", row.id, row.depth);
    let mut param = VjParam {
        kind: 1,
        label: label.as_str().into(),
        hint: hint.into(),
        depth: i32::from(row.depth),
        a: VjNumber::default(),
        b: VjNumber::default(),
        segments: ModelRc::default(),
        entries: ModelRc::default(),
        buttons: ModelRc::default(),
        current: -1,
        text: Default::default(),
        placeholder: Default::default(),
        swatch: slint::Color::default(),
        on: false,
        fold: -1,
        count: Default::default(),
        dim: false,
    };
    match &row.control {
        Control::Head(head) => {
            param.kind = 0;
            param.fold = head
                .fold
                .as_ref()
                .map_or(-1, |(_, folded)| i32::from(*folded));
            param.count = head.count.clone().unwrap_or_default().into();
            param.dim = head.dim;
            param.buttons = buttons(&head.buttons, say, &mut sig);
            sig.push_str(&format!("h{}{:?}{}", param.fold, head.count, head.dim));
        }
        Control::Note => {
            param.kind = 1;
        }
        Control::Value(value) => {
            param.kind = 9;
            let value = text(value, say);
            param.text = value.as_str().into();
            sig.push_str(&value);
        }
        Control::Numbers(numbers) => {
            param.kind = 2;
            if let Some(first) = numbers.first() {
                param.a = number(first, say, &mut sig);
            }
            if let Some(second) = numbers.get(1) {
                param.b = number(second, say, &mut sig);
            }
        }
        Control::Segments {
            options, current, ..
        } => {
            param.kind = 3;
            let list: Vec<Segment> = options
                .iter()
                .map(|word| {
                    let label = text(word, say);
                    sig.push_str(&format!("<{label}>"));
                    Segment {
                        text: label.into(),
                        icon: Default::default(),
                        enabled: true,
                    }
                })
                .collect();
            param.segments = ModelRc::from(Rc::new(VecModel::from(list)));
            param.current = *current as i32;
            sig.push_str(&current.to_string());
        }
        Control::Select {
            options, current, ..
        } => {
            param.kind = 4;
            param.entries = choices(options, say, &mut sig);
            param.current = current.map_or(-1, |at| at as i32);
            if current.is_none() {
                // A select that adds, as `Add effect...`, says so in its own box and has no label beside it.
                param.placeholder = std::mem::take(&mut param.label);
            }
            sig.push_str(&format!("{current:?}"));
        }
        Control::Colour { value, .. } => {
            param.kind = 5;
            param.text = value.as_str().into();
            param.swatch = colour(value);
            sig.push_str(value);
        }
        Control::Flag { on, .. } => {
            param.kind = 6;
            param.on = *on;
            sig.push_str(&on.to_string());
        }
        Control::Text {
            value, placeholder, ..
        } => {
            param.kind = 7;
            let placeholder = text(placeholder, say);
            param.text = value.as_str().into();
            param.placeholder = placeholder.as_str().into();
            sig.push_str(&format!("{value}|{placeholder}"));
        }
        Control::Buttons(list) => {
            param.kind = 8;
            param.buttons = buttons(list, say, &mut sig);
        }
    }
    (param, sig)
}

impl InspectorView {
    pub fn attach(&self, window: &VjWindow) {
        window
            .global::<InspectorData>()
            .set_params(ModelRc::from(self.model.clone()));
    }

    /// The rows are made again on the next draw.
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    pub fn row(&self, at: i32) -> Option<&Row> {
        self.rows.get(usize::try_from(at).ok()?)
    }

    pub fn number(&self, at: i32, field: i32) -> Option<Number> {
        self.row(at)?.number(usize::try_from(field).ok()?).cloned()
    }

    /// Shows the tab `tab` and its rows.
    pub fn show(&mut self, tab: Tab) {
        self.state.tab = tab;
        self.dirty = true;
    }

    /// Makes the rows of the panel shown, if anything they are drawn from changed, and writes those that differ.
    pub fn draw(&mut self, window: &VjWindow, project: &Project, focus: &Focus<'_>, say: &Say<'_>) {
        let data = window.global::<InspectorData>();
        if self.tab != self.state.tab.index() || data.get_tab() != self.state.tab.index() {
            self.tab = self.state.tab.index();
            data.set_tab(self.tab);
        }
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let rows = inspector::rows(&project.vj, &project.videos, focus, &self.state);
        let drawn: Vec<(VjParam, String)> = rows.iter().map(|row| slint_row(row, say)).collect();
        let same =
            rows.len() == self.rows.len() && rows.iter().zip(&self.rows).all(|(a, b)| a.id == b.id);
        if same {
            for (at, (param, sig)) in drawn.into_iter().enumerate() {
                if self.sigs[at] != sig {
                    self.model.set_row_data(at, param);
                    self.sigs[at] = sig;
                }
            }
        } else {
            self.sigs = drawn.iter().map(|(_, sig)| sig.clone()).collect();
            self.model.set_vec(
                drawn
                    .into_iter()
                    .map(|(param, _)| param)
                    .collect::<Vec<_>>(),
            );
        }
        self.rows = rows;
    }
}
