//! The library panel of the VJ screen: the entries of `ui/vj-library.slint` and what is written into them. What each
//! tab lists, where each entry sits and what a drag of it carries is `xhape_app::vj_view::library`; this turns its
//! entries into the model of the screen, writing only the rows that differ, and keeps the state the entries are made
//! from (the tab, the filter, the file picked).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::vj_view::cells::{self, Library, Media};
use xhape_app::vj_view::library::{
    self, Badge, Card, Entry, Filter, Flow, Info, Kind, Picture, PresetCard, Tab, Tile,
};
use xhape_project::Project;
use xhape_project::vj_presets::EffectPreset;

use crate::live::Say;
use crate::vj::{THUMB_AT, picture};
use crate::{LibChip, LibItem, LibraryData, Segment, VjWindow};

/// What the media tab is drawn from besides the project.
pub struct MediaInputs<'a> {
    pub state: &'a Library,
    pub infos: &'a HashMap<String, Info>,
    pub on_air: &'a HashSet<String>,
    /// The user's presets, listed in the effects.
    pub presets: &'a [EffectPreset],
}

#[derive(Default)]
pub struct LibraryView {
    model: Rc<VecModel<LibItem>>,
    /// What each row of the model shows, as text: a row is written only when this differs.
    sigs: Vec<String>,
    pub tab: Tab,
    pub filter: Filter,
    /// The file the user picked, or asked to see.
    pub picked: Option<String>,
    /// The entries as last made, for the controls that name one by its place.
    entries: Vec<Entry>,
    /// The width of the list, which the entries are laid out in.
    width: f32,
    /// The project, the tab or the words changed since the entries were made.
    dirty: bool,
    /// The tab and the kind written into the window.
    shown: (i32, i32),
    /// The sketches of the generators already drawn, by what a drag of them carries.
    sketches: HashMap<String, slint::Image>,
    /// The file the list is to scroll to, and the number the window was last told.
    focus: Option<String>,
    serial: i32,
}

impl LibraryView {
    pub fn attach(&self, window: &VjWindow) {
        window
            .global::<LibraryData>()
            .set_items(ModelRc::from(self.model.clone()));
    }

    /// The entries are made again on the next draw.
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    pub fn set_width(&mut self, width: f32) {
        if (self.width - width).abs() > 0.5 {
            self.width = width;
            self.dirty = true;
        }
    }

    pub fn entry(&self, at: i32) -> Option<&Entry> {
        self.entries.get(usize::try_from(at).ok()?)
    }

    /// Shows the tab `tab`.
    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.dirty = true;
    }

    /// Shows the media list with the file `asset` picked and in view.
    pub fn reveal(&mut self, asset: &str) {
        self.tab = Tab::Media;
        self.filter = Filter::default();
        self.picked = Some(asset.to_owned());
        self.focus = Some(asset.to_owned());
        self.dirty = true;
    }

    /// Writes the words of the header; the language may have changed, so the entries are made again too.
    pub fn word(&mut self, window: &VjWindow, say: &Say<'_>) {
        let data = window.global::<LibraryData>();
        data.set_search((say.plain)("vj.media.search").into());
        data.set_import_label((say.plain)("vj.media.import").into());
        data.set_import_tip((say.plain)("vj.media.importNote").into());
        data.set_kinds(ModelRc::new(VecModel::from(
            Kind::ALL
                .iter()
                .map(|kind| Segment {
                    text: (say.plain)(kind.key()).into(),
                    icon: Default::default(),
                    enabled: true,
                })
                .collect::<Vec<_>>(),
        )));
        self.sigs.clear();
        self.dirty = true;
    }

    /// Makes the entries of the tab shown, if anything they are drawn from changed, and writes the rows that differ.
    pub fn draw(
        &mut self,
        window: &VjWindow,
        project: &Project,
        media: &MediaInputs<'_>,
        say: &Say<'_>,
    ) {
        let data = window.global::<LibraryData>();
        if self.shown != (self.tab.index(), self.filter.kind.index()) {
            self.shown = (self.tab.index(), self.filter.kind.index());
            data.set_tab(self.tab.index());
            data.set_kind(self.filter.kind.index());
        }
        // The files change as they are read, and with what plays: they are looked at every time.
        let entries = match self.tab {
            Tab::Media => library::media(
                &project.videos,
                media.infos,
                media.state,
                media.on_air,
                &self.filter,
            ),
            _ if !self.dirty => return,
            Tab::Generators => library::generators(&project.vj),
            Tab::Effects => library::effects(&project.vj, media.presets),
        };
        self.dirty = false;
        let flow = library::flow(&entries, self.tab, self.width);
        let old = std::mem::take(&mut self.sigs);
        let picked = self.picked.clone();
        let rows: Vec<(String, Option<LibItem>)> = entries
            .iter()
            .zip(&flow.rects)
            .enumerate()
            .map(|(at, (entry, rect))| {
                let old = old.get(at).map(String::as_str);
                self.row(entry, rect, picked.as_deref(), media.state, say, old)
            })
            .collect();
        self.write(rows);
        let texts = Texts::of(self.tab, &self.filter, &entries, say);
        self.entries = entries;
        if (data.get_content_height() - flow.height).abs() > 0.5 {
            data.set_content_height(flow.height);
        }
        texts.write(&data);
        if data.get_query().as_str() != self.filter.query {
            data.set_query(self.filter.query.as_str().into());
        }
        self.scroll(&data, &flow);
    }

    /// The signature of an entry as drawn and, when it is to be written, the row; building the picture is the costly
    /// part, so it waits until the signature says the row differs.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        entry: &Entry,
        rect: &library::Rect,
        picked: Option<&str>,
        state: &Library,
        say: &Say<'_>,
        old: Option<&str>,
    ) -> (String, Option<LibItem>) {
        let at = format!("{:.1},{:.1},{:.1},{:.1}", rect.x, rect.y, rect.w, rect.h);
        match entry {
            Entry::Heading(word) => {
                let title = word.text(say.plain, say.with);
                let sig = format!("h|{title}|{at}");
                let item = (old != Some(sig.as_str())).then(|| LibItem {
                    kind: 0,
                    title: title.as_str().into(),
                    ..blank(rect)
                });
                (sig, item)
            }
            Entry::Tile(tile) => self.tile(tile, &at, rect, picked, state, say, old),
            Entry::Card(card) => card_row(card, &at, rect, say, old),
            Entry::Preset(card) => preset_row(card, &at, rect, say, old),
            Entry::Manage => {
                let title = (say.plain)("vj.preset.manage");
                let sig = format!("m|{title}|{at}");
                let item = (old != Some(sig.as_str())).then(|| LibItem {
                    kind: 4,
                    title: title.as_str().into(),
                    ..blank(rect)
                });
                (sig, item)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self,
        tile: &Tile,
        at: &str,
        rect: &library::Rect,
        picked: Option<&str>,
        state: &Library,
        say: &Say<'_>,
        old: Option<&str>,
    ) -> (String, Option<LibItem>) {
        let title = tile.name.text(say.plain, say.with);
        let badge = match &tile.badge {
            None => String::new(),
            Some(Badge::Vector) => (say.plain)("vj.media.vector"),
            Some(Badge::Still) => (say.plain)("vj.media.still"),
            Some(Badge::Length(clock)) => clock.clone(),
        };
        let state_text = match tile.state {
            Media::Ready => String::new(),
            Media::Processing => (say.plain)("vj.state.processing"),
            Media::Failed => (say.plain)("vj.state.failed"),
            Media::Offline => (say.plain)("vj.state.offline"),
        };
        let sel = tile.asset.as_deref().is_some_and(|a| Some(a) == picked);
        let strip = match &tile.picture {
            Picture::Video(asset) => state.strips.get(asset),
            Picture::Generator(_) => None,
        };
        let sig = format!(
            "t|{}|{title}|{badge}|{state_text}|{}|{}|{sel}|{}|{}|{at}",
            tile.payload,
            tile.codec,
            tile.using,
            tile.state as i32,
            strip.map_or(0, |s| std::sync::Arc::as_ptr(s) as usize),
        );
        if old == Some(sig.as_str()) {
            return (sig, None);
        }
        let cover = matches!(tile.picture, Picture::Generator(_));
        let image = match &tile.picture {
            Picture::Generator(_) => self
                .sketches
                .entry(tile.payload.clone())
                .or_insert_with(|| match &tile.picture {
                    Picture::Generator(generator) => {
                        picture(160, 90, &cells::swatch(generator).pixels(160, 90))
                    }
                    Picture::Video(_) => slint::Image::default(),
                })
                .clone(),
            Picture::Video(_) => strip
                .and_then(|strip| cells::frame(strip, THUMB_AT))
                .map(|(w, h, pixels)| picture(w, h, &pixels))
                .unwrap_or_default(),
        };
        let tip = if cover {
            (say.plain)("vj.generators.note")
        } else {
            String::new()
        };
        let item = LibItem {
            kind: 1,
            title: title.as_str().into(),
            caption: tile.codec.as_str().into(),
            badge: badge.as_str().into(),
            state_text: state_text.as_str().into(),
            state: tile.state as i32,
            image,
            cover,
            using: tile.using,
            sel,
            payload: tile.payload.as_str().into(),
            tip: tip.as_str().into(),
            ..blank(rect)
        };
        (sig, Some(item))
    }

    /// Writes the rows that differ (the others come as `None`), and takes away or adds the rest.
    fn write(&mut self, rows: Vec<(String, Option<LibItem>)>) {
        let count = self.model.row_count();
        let mut sigs = Vec::with_capacity(rows.len());
        for (at, (sig, item)) in rows.into_iter().enumerate() {
            sigs.push(sig);
            let Some(item) = item else { continue };
            if at < count {
                self.model.set_row_data(at, item);
            } else {
                self.model.push(item);
            }
        }
        while self.model.row_count() > sigs.len() {
            self.model.remove(self.model.row_count() - 1);
        }
        self.sigs = sigs;
    }

    /// Asks the list to scroll to the file that was asked for.
    fn scroll(&mut self, data: &LibraryData<'_>, flow: &Flow) {
        let Some(asset) = self.focus.take() else {
            return;
        };
        let at = self.entries.iter().position(|entry| {
            matches!(entry, Entry::Tile(tile) if tile.asset.as_deref() == Some(asset.as_str()))
        });
        if let Some(rect) = at.and_then(|at| flow.rects.get(at)) {
            data.set_focus_y(rect.y);
            self.serial += 1;
            data.set_focus_serial(self.serial);
        }
    }
}

/// A row of nothing at `rect`.
fn blank(rect: &library::Rect) -> LibItem {
    LibItem {
        kind: 0,
        title: Default::default(),
        caption: Default::default(),
        badge: Default::default(),
        state_text: Default::default(),
        state: 0,
        image: Default::default(),
        cover: false,
        using: false,
        sel: false,
        animated: false,
        payload: Default::default(),
        presets: ModelRc::default(),
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        tip: Default::default(),
    }
}

fn card_row(
    card: &Card,
    at: &str,
    rect: &library::Rect,
    say: &Say<'_>,
    old: Option<&str>,
) -> (String, Option<LibItem>) {
    let title = card.name.text(say.plain, say.with);
    let hint = card
        .hint
        .as_ref()
        .map(|hint| hint.text(say.plain, say.with))
        .unwrap_or_default();
    let tag = if card.composition_only {
        (say.plain)("vj.composition.only")
    } else {
        String::new()
    };
    let chips: Vec<LibChip> = card
        .presets
        .iter()
        .map(|chip| LibChip {
            name: chip.name.as_str().into(),
            tip: (say.with)("vj.preset.use", &chip.name).into(),
        })
        .collect();
    let names: Vec<&str> = card.presets.iter().map(|chip| chip.name.as_str()).collect();
    let sig = format!(
        "c|{}|{title}|{hint}|{tag}|{}|{names:?}|{at}",
        card.payload, card.animated
    );
    if old == Some(sig.as_str()) {
        return (sig, None);
    }
    let item = LibItem {
        kind: 2,
        title: title.as_str().into(),
        caption: hint.as_str().into(),
        badge: tag.as_str().into(),
        animated: card.animated,
        payload: card.payload.as_str().into(),
        presets: ModelRc::new(VecModel::from(chips)),
        tip: (say.plain)("vj.effects.note").into(),
        ..blank(rect)
    };
    (sig, Some(item))
}

/// A preset that is a card of its own: its name, and how many effects a stack holds.
fn preset_row(
    card: &PresetCard,
    at: &str,
    rect: &library::Rect,
    say: &Say<'_>,
    old: Option<&str>,
) -> (String, Option<LibItem>) {
    let caption = card
        .stack
        .map(|n| (say.with)("vj.preset.stackOf", &n.to_string()))
        .unwrap_or_default();
    let sig = format!("p|{}|{}|{caption}|{at}", card.id, card.name);
    if old == Some(sig.as_str()) {
        return (sig, None);
    }
    let item = LibItem {
        kind: 3,
        title: card.name.as_str().into(),
        caption: caption.as_str().into(),
        tip: (say.with)("vj.preset.use", &card.name).into(),
        ..blank(rect)
    };
    (sig, Some(item))
}

/// The words of the header and of an empty list.
struct Texts {
    note: String,
    empty: String,
}

impl Texts {
    fn of(tab: Tab, filter: &Filter, entries: &[Entry], say: &Say<'_>) -> Self {
        let say = say.plain;
        Self {
            note: match tab {
                Tab::Media => String::new(),
                Tab::Generators => say("vj.generators.note"),
                Tab::Effects => say("vj.effects.note"),
            },
            empty: match tab {
                Tab::Media if entries.is_empty() && filter.is_empty() => say("vj.media.empty"),
                Tab::Media if entries.is_empty() => say("vj.media.none"),
                _ => String::new(),
            },
        }
    }

    fn write(&self, data: &LibraryData<'_>) {
        if data.get_note().as_str() != self.note {
            data.set_note(self.note.as_str().into());
        }
        if data.get_empty().as_str() != self.empty {
            data.set_empty(self.empty.as_str().into());
        }
    }
}
