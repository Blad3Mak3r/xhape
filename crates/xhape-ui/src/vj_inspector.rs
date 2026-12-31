//! The inspector of the VJ screen: the rows of `ui/vj-inspector.slint` and what is written into them. What a row
//! is and what a control of it does is `xhape_app::vj_view::inspector`; this turns its rows into the model of the
//! screen, writing only the rows that differ so that a control being dragged stays where it is, and keeps the
//! state the rows are drawn from (the tab, what is folded or open).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::luts::LutFile;
use xhape_app::timeline_view::tiles::Strip;
use xhape_app::vj::GridState;
use xhape_app::vj_view::cells::{self, Library};
use xhape_app::vj_view::inspector::{
    self, Button, Choice, Control, Do, Focus, Number, Row, State, Tab, Word,
};
use xhape_app::vj_view::map::id_of;
use xhape_project::Project;
use xhape_project::vj::Clip;
use xhape_project::vj_mapping::Target;

use crate::live::Say;
use crate::{
    InspectorData, MasterChoice, MenuEntry, MenuKind, Segment, VjButton, VjNumber, VjParam,
    VjPoint, VjWindow,
};

/// A number being scrubbed by its handle: which, and what it was when the hand took hold of it.
#[derive(Debug, Clone)]
pub struct Scrub {
    pub row: String,
    pub field: usize,
    pub from: f64,
}

#[derive(Default)]
pub struct InspectorView {
    /// The rows of each tab, as the window draws them: a model of its own, so that tabs can be shown side by side.
    models: [Rc<VecModel<VjParam>>; 6],
    /// The rows as the backend gave them, for the controls that name one by its place.
    rows: Vec<Row>,
    /// What each row of a tab shows, as its id and its text: a row is written only when this differs.
    sigs: [Vec<(String, String)>; 6],
    pub state: State,
    /// The scrub under the hand, and whether a move of the hand has been previewed since it began.
    pub scrub: Option<Scrub>,
    pub moved: bool,
    /// The project or what the rows are drawn from changed since they were made.
    dirty: bool,
    transport_strip: Option<Arc<Strip>>,
    /// The tabs the dock shows now, and where the rows of each are among those of the window.
    visible: Vec<Tab>,
    ranges: Vec<(Tab, usize, usize)>,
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
        flag: Default::default(),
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

/// What a control that maps `target` tells the marks, as its kind and id (empty for a control that is not mapped).
fn mapped(target: Option<&Target>, sig: &mut String) -> (slint::SharedString, slint::SharedString) {
    let (kind, id) = target.map(id_of).unwrap_or_default();
    sig.push_str(&format!("{{{kind}|{id}}}"));
    (kind.into(), id.into())
}

fn number(number: &Number, say: &Say<'_>, sig: &mut String) -> VjNumber {
    let mut tag = text(&number.tag, say);
    // The unit is said after the number: its handle does not say it again.
    if tag == number.unit {
        tag = "↔".into();
    }
    let shown = number.text();
    let modulation = number.modulation.as_ref();
    sig.push_str(&format!(
        "[{tag}|{shown}|{}|{:.4}|{}{}]",
        number.unit,
        number.fraction(),
        modulation.is_some_and(|m| m.on),
        modulation.is_some_and(|m| m.open),
    ));
    let (map_kind, map_id) = mapped(number.map.as_ref(), sig);
    VjNumber {
        map_kind,
        map_id,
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
            // A key with neither an icon nor letters of its own says what its tip says.
            let letters = if button.icon.is_empty() && button.text.is_empty() {
                tip.as_str()
            } else {
                button.text.as_str()
            };
            sig.push_str(&format!(
                "<{}|{letters}|{tip}|{}{}>",
                button.icon, button.on, button.disabled
            ));
            let (map_kind, map_id) = mapped(button.map.as_ref(), sig);
            VjButton {
                map_kind,
                map_id,
                icon: button.icon.into(),
                text: letters.into(),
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
    let (map_kind, map_id) = mapped(row.map.as_ref(), &mut sig);
    let mut param = VjParam {
        map_kind,
        map_id,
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
        masters: ModelRc::default(),
        can_link: false,
        master_id: Default::default(),
        master_name: Default::default(),
        on: false,
        fold: -1,
        count: Default::default(),
        dim: false,
        points: ModelRc::default(),
    };
    match &row.control {
        Control::Head(head) => {
            param.kind = 0;
            param.fold = head
                .fold
                .as_ref()
                .map_or(-1, |(_, folded)| i32::from(*folded));
            param.count = head
                .count
                .as_ref()
                .map(|count| text(count, say))
                .unwrap_or_default()
                .into();
            param.dim = head.dim;
            param.buttons = buttons(&head.buttons, say, &mut sig);
            sig.push_str(&format!("h{}{:?}{}", param.fold, head.count, head.dim));
        }
        Control::Transport => {
            param.kind = 15;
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
            param.kind =
                if row.id.contains("/dashboard/knob/") || row.id.starts_with("dashboard/knob/") {
                    13
                } else {
                    2
                };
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
                .enumerate()
                .map(|(at, word)| {
                    let label = text(word, say);
                    let enabled = !row.off.contains(&at);
                    sig.push_str(&format!("<{label}{enabled}>"));
                    Segment {
                        text: label.into(),
                        icon: row.icons.get(at).copied().unwrap_or_default().into(),
                        enabled,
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
            param.kind = if row.id.ends_with("/generator/font") {
                14
            } else {
                4
            };
            param.entries = choices(options, say, &mut sig);
            param.current = current.map_or(-1, |at| at as i32);
            if current.is_none() {
                // A select that adds, as `Add effect...`, says so in its own box and has no label beside it.
                param.placeholder = std::mem::take(&mut param.label);
            }
            sig.push_str(&format!("{current:?}"));
        }
        Control::Colour {
            value,
            masters,
            can_link,
            open,
            ..
        } => {
            param.kind = if row.id.ends_with("/palette") { 16 } else { 5 };
            param.on = *open;
            let master = xhape_project::vj::followed(value)
                .and_then(|id| masters.iter().find(|master| master.id == id));
            // A field that follows a master shows the master's colour.
            let shown = master.map_or(value.as_str(), |master| master.colour.as_str());
            param.text = shown.into();
            param.swatch = colour(shown);
            param.can_link = *can_link;
            param.master_id = master.map(|m| m.id.as_str()).unwrap_or_default().into();
            param.master_name = master.map(|m| m.name.as_str()).unwrap_or_default().into();
            param.masters = ModelRc::new(VecModel::from(
                masters
                    .iter()
                    .map(|master| MasterChoice {
                        id: master.id.as_str().into(),
                        name: master.name.as_str().into(),
                        colour: colour(&master.colour),
                    })
                    .collect::<Vec<_>>(),
            ));
            sig.push_str(value);
            for master in masters.iter() {
                sig.push_str(&format!("{}{}{}", master.id, master.name, master.colour));
            }
        }
        Control::Flag { on, .. } => {
            param.kind = 6;
            param.on = *on;
            sig.push_str(&on.to_string());
        }
        Control::Curve { curve, smooth, .. } => {
            param.kind = 17;
            param.on = *smooth;
            sig.push_str(&format!("{smooth}{:?}", curve.points()));
            let points: Vec<VjPoint> = curve
                .points()
                .iter()
                .map(|&[x, y]| VjPoint { x, y })
                .collect();
            param.points = ModelRc::from(Rc::new(VecModel::from(points)));
        }
        Control::Text {
            value, placeholder, ..
        } => {
            param.kind = if row.id.ends_with("/generator/text") {
                12
            } else {
                7
            };
            let placeholder = text(placeholder, say);
            param.text = value.as_str().into();
            param.placeholder = placeholder.as_str().into();
            sig.push_str(&format!("{value}|{placeholder}"));
        }
        Control::Buttons(list) => {
            param.kind = 8;
            param.buttons = buttons(list, say, &mut sig);
        }
        Control::Switch { on, .. } => {
            param.kind = 6;
            param.on = *on;
            sig.push_str(&on.to_string());
        }
        Control::Menu {
            title,
            items,
            ticks,
        } => {
            param.kind = if *ticks { 10 } else { 11 };
            let title = text(title, say);
            let list: Vec<MenuEntry> = items
                .iter()
                .map(|item| {
                    let label = text(&item.word, say);
                    sig.push_str(&format!("({label}|{})", item.on));
                    MenuEntry {
                        checked: item.on,
                        ..entry(MenuKind::Item, label)
                    }
                })
                .collect();
            param.entries = ModelRc::from(Rc::new(VecModel::from(list)));
            sig.push_str(&title);
            param.text = title.into();
        }
    }
    (param, sig)
}

impl InspectorView {
    /// The rows of `tab`, which a leaf of the dock draws.
    pub fn model(&self, tab: Tab) -> ModelRc<VjParam> {
        ModelRc::from(self.models[tab.index() as usize].clone())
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

    /// Makes `tab` the one the inspector acts on (the stack an effect is dropped on, the one the keys follow).
    pub fn show(&mut self, tab: Tab) {
        self.state.tab = tab;
        self.dirty = true;
    }

    /// Says which tabs the dock shows now, in order: the rows of each are made, one after the other.
    pub fn set_visible(&mut self, tabs: &[Tab]) {
        if self.visible != tabs {
            self.visible = tabs.to_vec();
            self.dirty = true;
        }
    }

    /// The rows of `tab` among those written: where they start and end, as the window counts them.
    pub fn range(&self, tab: Tab) -> (i32, i32) {
        self.ranges
            .iter()
            .find(|(of, ..)| *of == tab)
            .map_or((0, 0), |(_, first, last)| (*first as i32, *last as i32))
    }

    pub fn transport_visible(&self) -> bool {
        self.rows
            .iter()
            .any(|row| matches!(row.control, Control::Transport))
    }

    /// Only the playhead changes during playback; sampled thumbnails are reused until the asset changes.
    pub fn draw_transport(
        &mut self,
        window: &VjWindow,
        project: &Project,
        selected: Option<&str>,
        library: &Library,
        play: &GridState,
        waves: &HashMap<String, Option<slint::Image>>,
    ) {
        if !self.transport_visible() {
            return;
        }
        let data = window.global::<InspectorData>();
        let clip = selected.and_then(|id| project.vj.find_clip(id).map(|(_, clip)| clip));
        let id = clip.map_or("", |clip| clip.id.as_str());
        if data.get_transport_clip().as_str() != id {
            data.set_transport_clip(id.into());
        }
        let (start, end) = clip.map_or((0.0, 1.0), |clip| (clip.region.start, clip.region.end));
        if data.get_transport_start() != start {
            data.set_transport_start(start);
        }
        if data.get_transport_end() != end {
            data.set_transport_end(end);
        }
        let whole = clip.is_some_and(Clip::is_countdown);
        if data.get_transport_whole() != whole {
            data.set_transport_whole(whole);
        }
        let cues: Vec<f32> = clip
            .map(|clip| clip.cues.iter().map(|cue| cue.unwrap_or(-1.0)).collect())
            .unwrap_or_default();
        if !data.get_transport_cues().iter().eq(cues.iter().copied()) {
            data.set_transport_cues(ModelRc::new(VecModel::from(cues)));
        }
        let position = play
            .playing
            .iter()
            .find(|playing| playing.clip == id && !playing.stopping)
            .and_then(|playing| playing.position)
            .map_or(-1.0, |position| position as f32);
        if data.get_transport_position() != position {
            data.set_transport_position(position);
        }
        let asset = clip
            .map(|clip| &clip.asset)
            .filter(|asset| !library.offline.contains(*asset));
        let audio = asset
            .and_then(|asset| waves.get(asset))
            .and_then(Option::as_ref);
        let removed = clip.is_some_and(|clip| clip.audio_removed);
        let available = audio.is_some() || removed;
        if data.get_transport_has_audio() != available {
            data.set_transport_has_audio(available);
        }
        let sound = asset.is_some_and(|asset| {
            let videos = &project.videos;
            videos.iter().any(|v| v.id == *asset && v.is_sound())
        });
        let key = available && (removed || !sound);
        if data.get_transport_audio_key() != key {
            data.set_transport_audio_key(key);
        }
        if data.get_transport_audio_removed() != removed {
            data.set_transport_audio_removed(removed);
        }
        let wave = if removed {
            slint::Image::default()
        } else {
            audio.cloned().unwrap_or_default()
        };
        if data.get_transport_wave() != wave {
            data.set_transport_wave(wave);
        }
        // The picture of a sound is its waveform, which the strip draws once and at its full length.
        let strip = asset
            .filter(|_| !sound)
            .and_then(|asset| library.strips.get(asset));
        let same = match (&self.transport_strip, strip) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let (aspect, frames) = strip.map_or((16.0 / 9.0, Vec::new()), |strip| {
                let count = strip.count.min(24);
                let frames = (0..count)
                    .filter_map(|index| {
                        cells::frame(strip, (f64::from(index) + 0.5) / f64::from(count))
                            .map(|(w, h, rgba)| crate::vj::picture(w, h, &rgba))
                    })
                    .collect();
                (strip.tile_w as f32 / strip.tile_h.max(1) as f32, frames)
            });
            data.set_transport_aspect(aspect);
            data.set_transport_frames(ModelRc::new(VecModel::from(frames)));
            self.transport_strip = strip.cloned();
        }
    }

    pub fn set_cameras(&mut self, cameras: Vec<(String, String)>) {
        if self.state.cameras != cameras {
            self.state.cameras = cameras;
            self.dirty = true;
        }
    }

    pub fn set_luts(&mut self, luts: Vec<LutFile>) {
        if self.state.luts != luts {
            self.state.luts = luts;
            self.dirty = true;
        }
    }

    /// Whether a LUT effect is among the rows shown, which then need the files of the library.
    pub fn shows_a_lut(&self) -> bool {
        self.rows
            .iter()
            .any(|row| matches!(&row.control, Control::Buttons(buttons) if buttons.iter().any(|b| b.act == Do::OpenLutFolder)))
    }

    /// Makes the rows of the tabs shown, if anything they are drawn from changed, and writes those that differ.
    pub fn draw(
        &mut self,
        project: &Project,
        focus: &Focus<'_>,
        heavy: &std::collections::HashSet<String>,
        heard: bool,
        say: &Say<'_>,
    ) {
        // The sound of a file is found after its clip is drawn.
        self.dirty |= std::mem::replace(&mut self.state.heard, heard) != heard;
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let mut rows = Vec::new();
        self.ranges.clear();
        for tab in &self.visible {
            let state = State {
                tab: *tab,
                heavy: heavy.clone(),
                screens: project.output.screens.clone(),
                ..self.state.clone()
            };
            let first = rows.len();
            rows.extend(inspector::rows(&project.vj, &project.videos, focus, &state));
            self.ranges.push((*tab, first, rows.len()));
        }
        let drawn: Vec<(VjParam, String)> = rows.iter().map(|row| slint_row(row, say)).collect();
        for (tab, first, last) in &self.ranges {
            let at = tab.index() as usize;
            let model = &self.models[at];
            let now: Vec<(String, String)> = (*first..*last)
                .map(|i| (rows[i].id.clone(), drawn[i].1.clone()))
                .collect();
            let same = now.len() == self.sigs[at].len()
                && now.iter().zip(&self.sigs[at]).all(|(a, b)| a.0 == b.0);
            if same {
                for (i, (param, sig)) in drawn[*first..*last].iter().enumerate() {
                    if self.sigs[at][i].1 != *sig {
                        model.set_row_data(i, param.clone());
                    }
                }
            } else {
                model.set_vec(
                    drawn[*first..*last]
                        .iter()
                        .map(|(p, _)| p.clone())
                        .collect::<Vec<_>>(),
                );
            }
            self.sigs[at] = now;
        }
        self.rows = rows;
    }
}
