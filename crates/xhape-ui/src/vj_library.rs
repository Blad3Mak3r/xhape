//! The library panel of the VJ screen: the entries of `ui/vj-library.slint` and what is written into them. What each
//! tab lists, where each entry sits and what a drag of it carries is `xhape_app::vj_view::library`; this turns its
//! entries into the model of the screen, writing only the rows that differ, and keeps the state the entries are made
//! from (the tab, the filter, the file picked).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::timeline_view::tiles::Strip;
use xhape_app::vj_view::cells::{self, Library, Media};
use xhape_app::vj_view::folders::{Folders, Source};
use xhape_app::vj_view::library::{
    self, Badge, Card, Entry, Filter, Flow, Group, Info, Kind, Picture, PresetCard, Tab, Tile,
};
use xhape_project::Project;
use xhape_project::vj_presets::EffectPreset;

use crate::live::Say;
use crate::vj::{THUMB_AT, picture};
use crate::{LibChip, LibItem, LibList, LibraryData, MenuEntry, MenuKind, Segment, VjWindow};

/// What the media tab is drawn from besides the project.
pub struct MediaInputs<'a> {
    pub state: &'a Library,
    pub infos: &'a HashMap<String, Info>,
    pub on_air: &'a HashSet<String>,
    /// The user's presets, listed in the effects.
    pub presets: &'a [EffectPreset],
}

/// What one tab of the library keeps: its rows in the window, what they were made from and where they sit.
#[derive(Default)]
struct Pane {
    model: Rc<VecModel<LibItem>>,
    /// What each row of the model shows, as text: a row is written only when this differs.
    sigs: Vec<String>,
    /// The entries as last made, for the controls that name one by its place.
    entries: Vec<Entry>,
    /// Where each entry sits.
    flow: Flow,
    /// The width of the list, which the entries are laid out in.
    width: f32,
    /// The project, the tab or the words changed since the entries were made.
    dirty: bool,
    /// A leaf (or the larger copy) shows it: only these are made.
    shown: bool,
    /// The file the list is to scroll to, and the number the window was last told.
    focus: Option<String>,
    serial: i32,
    /// What the window says of the list besides its rows.
    list: LibList,
}

#[derive(Default)]
pub struct LibraryView {
    panes: [Pane; 3],
    pub filter: Filter,
    /// The width of the larger copy that opens over the dock.
    pub larger: f32,
    /// The file the user picked, or asked to see.
    pub picked: Option<String>,
    /// The kind written into the window.
    shown_kind: i32,
    /// The linked folders: what the media tab lists when its source is the library.
    pub folders: Folders,
    /// What the header of the folders says, as last written.
    shown_header: String,
}

fn at(tab: Tab) -> usize {
    tab.index() as usize
}

impl LibraryView {
    pub fn attach(&mut self, window: &VjWindow) {
        let lists: Vec<LibList> = self
            .panes
            .iter_mut()
            .map(|pane| {
                pane.list.items = ModelRc::from(pane.model.clone());
                pane.list.clone()
            })
            .collect();
        window
            .global::<LibraryData>()
            .set_lists(ModelRc::new(VecModel::from(lists)));
    }

    /// The entries are made again on the next draw.
    pub fn changed(&mut self) {
        for pane in &mut self.panes {
            pane.dirty = true;
        }
    }

    fn set_width(&mut self, tab: Tab, width: f32) {
        let pane = &mut self.panes[at(tab)];
        if (pane.width - width).abs() > 0.5 {
            pane.width = width;
            pane.dirty = true;
        }
    }

    pub fn entry(&self, tab: Tab, at_: i32) -> Option<&Entry> {
        self.panes[at(tab)].entries.get(usize::try_from(at_).ok()?)
    }

    /// The entry the arrows go to from the entry `from` (-1 for none), or -1 when the list has none.
    pub fn step(&self, tab: Tab, from: i32, across: i32, down: i32) -> i32 {
        let pane = &self.panes[at(tab)];
        pane.flow
            .step(&pane.entries, usize::try_from(from).ok(), across, down)
            .and_then(|place| i32::try_from(place).ok())
            .unwrap_or(-1)
    }

    /// The tabs that something shows, each with the width it is listed in; only those are made.
    pub fn show(&mut self, tabs: &[(Tab, f32)]) {
        for tab in [Tab::Media, Tab::Generators, Tab::Effects] {
            let width = tabs
                .iter()
                .find(|(shown, _)| *shown == tab)
                .map(|(_, w)| *w);
            if let Some(width) = width {
                self.set_width(tab, width);
            }
            let pane = &mut self.panes[at(tab)];
            let shown = width.is_some();
            if shown && !pane.shown {
                pane.dirty = true;
            }
            pane.shown = shown;
        }
    }

    /// Whether a leaf (or the larger copy) lists the tab.
    pub fn shows(&self, tab: Tab) -> bool {
        self.panes[at(tab)].shown
    }

    /// Picks the file `asset` of the media list and puts it in view.
    pub fn reveal(&mut self, asset: &str) {
        self.filter = Filter::default();
        self.picked = Some(asset.to_owned());
        let pane = &mut self.panes[at(Tab::Media)];
        pane.focus = Some(asset.to_owned());
        pane.dirty = true;
    }

    /// Writes the words of the header; the language may have changed, so the entries are made again too.
    pub fn word(&mut self, window: &VjWindow, say: &Say<'_>) {
        let data = window.global::<LibraryData>();
        data.set_search((say.plain)("vj.media.search").into());
        data.set_import_label((say.plain)("vj.media.import").into());
        data.set_import_tip((say.plain)("vj.media.importNote").into());
        data.set_expand_tip((say.plain)("vj.library.expand").into());
        data.set_shrink_tip((say.plain)("vj.library.shrink").into());
        data.set_sources(ModelRc::new(VecModel::from(
            ["vj.library.library", "vj.library.project"]
                .map(|key| Segment {
                    text: (say.plain)(key).into(),
                    icon: Default::default(),
                    enabled: true,
                })
                .to_vec(),
        )));
        data.set_link_label((say.plain)("vj.library.link").into());
        data.set_refresh_label((say.plain)("vj.library.refresh").into());
        data.set_favorites_tip((say.plain)("vj.media.favorites").into());
        data.set_scope_tip((say.plain)("vj.library.folder").into());
        self.shown_header.clear();
        data.set_titles(ModelRc::new(VecModel::from(
            ["vj.media", "vj.browser.generators", "vj.effects"]
                .map(|key| slint::SharedString::from((say.plain)(key)))
                .to_vec(),
        )));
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
        for pane in &mut self.panes {
            pane.sigs.clear();
            pane.dirty = true;
        }
    }

    /// Makes the entries of the tabs that are shown, if anything they are drawn from changed, and writes the rows
    /// that differ.
    pub fn draw(
        &mut self,
        window: &VjWindow,
        project: &Project,
        media: &MediaInputs<'_>,
        say: &Say<'_>,
    ) {
        let data = window.global::<LibraryData>();
        if self.shown_kind != self.filter.kind.index() {
            self.shown_kind = self.filter.kind.index();
            data.set_kind(self.shown_kind);
        }
        if data.get_query().as_str() != self.filter.query {
            data.set_query(self.filter.query.as_str().into());
        }
        self.draw_header(&data, say);
        for tab in [Tab::Media, Tab::Generators, Tab::Effects] {
            if self.panes[at(tab)].shown {
                self.draw_tab(&data, tab, project, media, say);
            }
        }
    }

    /// Writes the source of the media tab and what the folders can be narrowed to.
    fn draw_header(&mut self, data: &LibraryData<'_>, say: &Say<'_>) {
        let folders = &self.folders;
        data.set_source(folders.source.index());
        data.set_favorites(folders.favorites);
        data.set_scanning(folders.scanning);
        data.set_none_linked(folders.none_linked());
        let scopes = folders.scopes();
        let sig = format!("{}|{:?}", folders.scope_index(), scopes);
        if sig == self.shown_header {
            return;
        }
        self.shown_header = sig;
        let choice = |label: &str, checked: bool| MenuEntry {
            kind: MenuKind::Item,
            label: label.into(),
            shortcut: Default::default(),
            checked,
            disabled: false,
            flag: Default::default(),
            sub: ModelRc::default(),
        };
        let current = folders.scope_index();
        let rows: Vec<MenuEntry> =
            std::iter::once(choice(&(say.plain)("vj.library.allFolders"), current == 0))
                .chain(
                    scopes
                        .iter()
                        .enumerate()
                        .map(|(at, (name, _))| choice(name, current == at + 1)),
                )
                .collect();
        data.set_scopes(ModelRc::new(VecModel::from(rows)));
        data.set_scope(current as i32);
    }

    fn draw_tab(
        &mut self,
        data: &LibraryData<'_>,
        tab: Tab,
        project: &Project,
        media: &MediaInputs<'_>,
        say: &Say<'_>,
    ) {
        // The files change as they are read, and with what plays: they are looked at every time.
        let entries = match tab {
            Tab::Media if self.folders.source == Source::Library => {
                self.folders.entries(!self.filter.is_empty())
            }
            Tab::Media => library::media(
                &project.videos,
                media.infos,
                media.state,
                media.on_air,
                &self.filter,
            ),
            _ if !self.panes[at(tab)].dirty => return,
            Tab::Generators => library::generators(&project.vj),
            Tab::Effects => library::effects(&project.vj, media.presets),
        };
        self.panes[at(tab)].dirty = false;
        let flow = library::flow(&entries, tab, self.panes[at(tab)].width);
        let old = std::mem::take(&mut self.panes[at(tab)].sigs);
        let picked = self.picked.clone();
        let rows: Vec<(String, Option<LibItem>)> = entries
            .iter()
            .zip(&flow.rects)
            .enumerate()
            .map(|(place, (entry, rect))| {
                let old = old.get(place).map(String::as_str);
                self.row(entry, rect, picked.as_deref(), media.state, say, old)
            })
            .collect();
        let texts = Texts::of(tab, &self.filter, &entries, &self.folders, say);
        let pane = &mut self.panes[at(tab)];
        pane.write(rows);
        pane.entries = entries;
        let mut list = pane.list.clone();
        list.content_height = flow.height;
        list.note = texts.note.as_str().into();
        list.empty = texts.empty.as_str().into();
        if let Some(asset) = pane.focus.take() {
            let place = pane.entries.iter().position(|entry| {
                matches!(entry, Entry::Tile(tile) if tile.asset.as_deref() == Some(asset.as_str()))
            });
            if let Some(rect) = place.and_then(|place| flow.rects.get(place)) {
                list.focus_y = rect.y;
                pane.serial += 1;
                list.focus_serial = pane.serial;
            }
        }
        pane.flow = flow;
        let changed = (list.content_height - pane.list.content_height).abs() > 0.5
            || list.note != pane.list.note
            || list.empty != pane.list.empty
            || list.focus_serial != pane.list.focus_serial;
        if changed {
            pane.list = list.clone();
            if let Some(lists) = data
                .get_lists()
                .as_any()
                .downcast_ref::<VecModel<LibList>>()
            {
                lists.set_row_data(at(tab), list);
            }
        }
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
            Entry::Group(group) => group_row(group, &at, rect, say, old),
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
            Some(Badge::Sound) => (say.plain)("vj.media.kind.sound"),
            Some(Badge::Length(clock)) => clock.clone(),
        };
        let state_text = match tile.state {
            Media::Ready => String::new(),
            Media::Processing => (say.plain)("vj.state.processing"),
            Media::Failed => (say.plain)("vj.state.failed"),
            Media::Offline => (say.plain)("vj.state.offline"),
        };
        let sel = tile.asset.as_deref().is_some_and(|a| Some(a) == picked);
        let strip: Option<Arc<Strip>> = match &tile.picture {
            Picture::Video(asset) => state.strips.get(asset).cloned(),
            Picture::File(path) => self.folders.poster(path).cloned(),
            Picture::Generator(_) => None,
        };
        let strip = strip.as_ref();
        let sig = format!(
            "t|{}|{title}|{badge}|{state_text}|{}|{}|{}|{sel}|{}|{}|{at}",
            tile.payload,
            tile.codec,
            tile.detail,
            tile.using,
            tile.state as i32,
            match &tile.picture {
                Picture::Generator(sketch) => sketch.rgba.as_ptr() as usize,
                Picture::Video(_) | Picture::File(_) => {
                    strip.map_or(0, |s| Arc::as_ptr(s) as usize)
                }
            },
        );
        let sig = format!("{sig}|{:?}", tile.favorite);
        if old == Some(sig.as_str()) {
            return (sig, None);
        }
        let cover = matches!(tile.picture, Picture::Generator(_));
        let image = match &tile.picture {
            Picture::Generator(sketch) => picture(sketch.width, sketch.height, &sketch.rgba),
            Picture::Video(_) | Picture::File(_) => strip
                .and_then(|strip| cells::frame(strip, THUMB_AT))
                .map(|(w, h, pixels)| picture(w, h, &pixels))
                .unwrap_or_default(),
        };
        let tip = match &tile.path {
            _ if cover => (say.plain)("vj.generators.note"),
            Some(path) => path.display().to_string(),
            None => String::new(),
        };
        let item = LibItem {
            kind: 1,
            title: title.as_str().into(),
            caption: tile.codec.as_str().into(),
            detail: tile.detail.as_str().into(),
            badge: badge.as_str().into(),
            state_text: state_text.as_str().into(),
            state: tile.state as i32,
            image,
            cover,
            using: tile.using,
            sel,
            payload: tile.payload.as_str().into(),
            tip: tip.as_str().into(),
            favorite: tile.favorite.map_or(-1, i32::from),
            ..blank(rect)
        };
        (sig, Some(item))
    }
}

impl Pane {
    /// Writes the rows that differ (the others come as `None`), and takes away or adds the rest.
    fn write(&mut self, rows: Vec<(String, Option<LibItem>)>) {
        let count = self.model.row_count();
        let mut sigs = Vec::with_capacity(rows.len());
        for (place, (sig, item)) in rows.into_iter().enumerate() {
            sigs.push(sig);
            let Some(item) = item else { continue };
            if place < count {
                self.model.set_row_data(place, item);
            } else {
                self.model.push(item);
            }
        }
        while self.model.row_count() > sigs.len() {
            self.model.remove(self.model.row_count() - 1);
        }
        self.sigs = sigs;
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
        detail: Default::default(),
        favorite: -1,
    }
}

/// The head of the files of one folder: its name, how many files it holds, whether they are folded away and, for a
/// linked folder, whether it is offline and the key that unlinks it.
fn group_row(
    group: &Group,
    at: &str,
    rect: &library::Rect,
    say: &Say<'_>,
    old: Option<&str>,
) -> (String, Option<LibItem>) {
    let sig = format!(
        "g|{}|{}|{}|{}|{}|{at}",
        group.label, group.count, group.collapsed, group.root, group.offline
    );
    if old == Some(sig.as_str()) {
        return (sig, None);
    }
    let path = group.path.display().to_string();
    let item = LibItem {
        kind: 6,
        title: group.label.as_str().into(),
        caption: group.count.to_string().into(),
        // Folded away: 1; a linked folder: 2 more.
        state: i32::from(group.collapsed) + if group.root { 2 } else { 0 },
        state_text: if group.offline {
            (say.plain)("vj.state.offline").into()
        } else {
            Default::default()
        },
        tip: if group.root {
            (say.with)("vj.library.unlink", &path).into()
        } else {
            path.as_str().into()
        },
        ..blank(rect)
    };
    (sig, Some(item))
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
    fn of(tab: Tab, filter: &Filter, entries: &[Entry], folders: &Folders, say: &Say<'_>) -> Self {
        let say = say.plain;
        if tab == Tab::Media && folders.source == Source::Library {
            let tiles = entries
                .iter()
                .any(|entry| matches!(entry, Entry::Tile(_) | Entry::Group(_)));
            return Self {
                note: String::new(),
                empty: if tiles {
                    String::new()
                } else if folders.scanning {
                    say("vj.library.scanning")
                } else if folders
                    .view
                    .as_ref()
                    .is_some_and(|view| view.folders.is_empty())
                {
                    say("vj.library.empty")
                } else if folders.view.is_some() {
                    say("vj.media.none")
                } else {
                    String::new()
                },
            };
        }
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
}
