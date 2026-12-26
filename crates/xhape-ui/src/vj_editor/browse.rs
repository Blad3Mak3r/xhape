//! The library panel of the VJ window: what its controls say the user did, as the edits the backend makes of it
//! (`xhape_app::vj_view::library`). A drag from the panel ends on a cell of the grid or on the inspector, whose
//! callbacks come here to be read; the media import asks for files and hands them to the backend.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle;
use xhape_app::video::VideoThumbs;
use xhape_app::vj_view::cells::{self, Media};
use xhape_app::vj_view::folders::{Folders, Source};
use xhape_app::vj_view::inspector::{Focus, Tab as Inspected};
use xhape_app::vj_view::library::{self, Badge, Dragged, Entry, Kind, Picture, Tab};
use xhape_project::media::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, VIDEO_EXTENSIONS};
use xhape_project::vj::EffectTarget;
use xhape_project::vj_library::{LibraryKind, LibraryOp};

use super::VjEditor;
use crate::LibraryData;

/// How long the pointer rests on a video before its preview is decoded.
const HOVER_REST: std::time::Duration = std::time::Duration::from_millis(200);

/// What a preview is read from.
enum Hovered {
    File(PathBuf),
    Asset(String),
}

impl VjEditor {
    fn on_library<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&LibraryData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<LibraryData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    /// Hooks the callbacks of the library to the methods below.
    pub(super) fn wire_library(self: &Rc<Self>) {
        let data = self.window.global::<LibraryData>();
        data.on_transfer(|text| {
            let mut data = slint::DataTransfer::default();
            data.set_plain_text(text);
            data
        });
        data.on_payload_of(|data| {
            data.plain_text()
                .ok()
                .filter(|text| library::dragged(text).is_some())
                .unwrap_or_default()
                .as_str()
                .into()
        });
        data.on_effect_of(|data| {
            data.plain_text()
                .ok()
                .filter(|text| library::dragged(text).is_some_and(|dragged| dragged.is_effect()))
                .unwrap_or_default()
                .as_str()
                .into()
        });
        self.on_library(
            |d, f| d.on_query_edited(move |text| f(text.to_string())),
            |e, text| {
                e.library.borrow_mut().filter.query = text;
                e.folders_narrowed();
                e.refresh();
            },
        );
        self.on_library(
            |d, f| d.on_kind_picked(f),
            |e, index| {
                if let Some(kind) = Kind::from_index(index) {
                    e.library.borrow_mut().filter.kind = kind;
                    e.folders_narrowed();
                    e.refresh();
                }
            },
        );
        self.on_library(
            |d, f| d.on_import_clicked(move || f(())),
            |e, ()| e.import_media(),
        );
        self.on_library(
            |d, f| d.on_source_picked(f),
            |e, index| {
                if let Some(source) = Source::from_index(index) {
                    e.show_source(source);
                }
            },
        );
        self.on_library(
            |d, f| d.on_scope_picked(f),
            |e, index| {
                let changed = usize::try_from(index)
                    .is_ok_and(|index| e.library.borrow_mut().folders.pick_scope(index));
                if changed {
                    e.folders_ask(LibraryOp::List);
                }
            },
        );
        self.on_library(
            |d, f| d.on_favorites_toggled(move || f(())),
            |e, ()| {
                {
                    let mut view = e.library.borrow_mut();
                    view.folders.favorites = !view.folders.favorites;
                }
                e.folders_ask(LibraryOp::List);
            },
        );
        self.on_library(
            |d, f| d.on_link_clicked(move || f(())),
            |e, ()| e.link_folder(),
        );
        self.on_library(
            |d, f| d.on_refresh_clicked(move || f(())),
            |e, ()| e.folders_ask(LibraryOp::Refresh),
        );
        self.on_library(
            |d, f| d.on_star_clicked(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let path = Tab::from_index(tab).and_then(|tab| {
                    Folders::file(e.library.borrow().entry(tab, at)).map(ToOwned::to_owned)
                });
                if let Some(path) = path {
                    e.folders_ask(LibraryOp::Favorite { path });
                    e.folders_ask(LibraryOp::List);
                }
            },
        );
        self.on_library(
            |d, f| d.on_unlink_clicked(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let path =
                    Tab::from_index(tab).and_then(|tab| match e.library.borrow().entry(tab, at) {
                        Some(Entry::Group(group)) if group.root => Some(group.path.clone()),
                        _ => None,
                    });
                if let Some(path) = path {
                    e.library.borrow_mut().folders.unlinking = Some(path);
                    e.sync_unlinking();
                }
            },
        );
        self.on_library(
            |d, f| d.on_unlink_confirmed(move || f(())),
            |e, ()| {
                let path = e.library.borrow_mut().folders.unlinking.take();
                e.sync_unlinking();
                if let Some(path) = path {
                    e.folders_ask(LibraryOp::Unlink { path });
                }
            },
        );
        self.on_library(
            |d, f| d.on_unlink_cancelled(move || f(())),
            |e, ()| {
                e.library.borrow_mut().folders.unlinking = None;
                e.sync_unlinking();
            },
        );
        self.on_library(
            |d, f| d.on_poster_wanted(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let path = Tab::from_index(tab).and_then(|tab| {
                    Folders::file(e.library.borrow().entry(tab, at)).map(ToOwned::to_owned)
                });
                if let Some(path) = path {
                    e.library.borrow_mut().folders.want(&path);
                    e.read_posters();
                }
            },
        );
        self.on_library(
            |d, f| d.on_hovered(move |tab, at, on| f((tab, at, on))),
            |e, (tab, at, on)| e.hover_media(tab, at, on),
        );
        self.on_library(
            |d, f| d.on_item_clicked(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let Some(tab) = Tab::from_index(tab) else {
                    return;
                };
                let mut view = e.library.borrow_mut();
                match view.entry(tab, at) {
                    Some(Entry::Tile(tile)) => {
                        let asset = tile.asset.clone();
                        view.picked = if view.picked == asset { None } else { asset };
                        drop(view);
                        e.refresh();
                    }
                    Some(Entry::Group(group)) => {
                        let path = group.path.clone();
                        view.folders.toggle_group(&path);
                        view.changed();
                        drop(view);
                        e.refresh();
                    }
                    // A preset that is a card of its own adds its effects; the key lists them all.
                    Some(Entry::Preset(card)) => {
                        let id = card.id.clone();
                        drop(view);
                        e.add_preset(&id, false);
                    }
                    Some(Entry::Manage) => {
                        drop(view);
                        e.manage_presets();
                    }
                    _ => {}
                }
            },
        );
        self.on_library(
            |d, f| d.on_preset_clicked(move |tab, at, chip| f((tab, at, chip))),
            |e, (tab, at, chip)| {
                let Some(tab) = Tab::from_index(tab) else {
                    return;
                };
                let used = match e.library.borrow().entry(tab, at) {
                    Some(Entry::Card(card)) => usize::try_from(chip)
                        .ok()
                        .and_then(|chip| card.presets.get(chip))
                        .map(|chip| (chip.id.clone(), card.composition_only)),
                    _ => None,
                };
                if let Some((id, composition_only)) = used {
                    e.add_preset(&id, composition_only);
                }
            },
        );
        self.on_library(
            |d, f| d.on_item_activated(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let Some(tab) = Tab::from_index(tab) else {
                    return;
                };
                let kind = match e.library.borrow().entry(tab, at) {
                    Some(Entry::Card(card)) => card.kind.clone(),
                    _ => return,
                };
                e.add_effect(&kind);
            },
        );
        let weak = Rc::downgrade(self);
        self.window
            .global::<LibraryData>()
            .on_stepped(move |tab, from, across, down| {
                let (Some(editor), Some(tab)) = (weak.upgrade(), Tab::from_index(tab)) else {
                    return -1;
                };
                editor.library.borrow().step(tab, from, across, down)
            });
        self.on_library(
            |d, f| d.on_item_used(move |tab, at| f((tab, at))),
            |e, (tab, at)| {
                let Some(which) = Tab::from_index(tab) else {
                    return;
                };
                let payload = match e.library.borrow().entry(which, at) {
                    Some(Entry::Tile(tile)) => Some(tile.payload.clone()),
                    Some(Entry::Card(_)) => None,
                    Some(_) => {
                        e.window
                            .global::<LibraryData>()
                            .invoke_item_clicked(tab, at);
                        return;
                    }
                    None => return,
                };
                match payload {
                    Some(payload) => e.use_tile(&payload),
                    None => e
                        .window
                        .global::<LibraryData>()
                        .invoke_item_activated(tab, at),
                }
            },
        );
        self.on_library(
            |d, f| d.on_width_changed(move |tab, width| f((tab, width))),
            |e, (tab, width)| {
                if let Some(tab) = Tab::from_index(tab) {
                    e.library.borrow_mut().set_width(tab, width);
                }
                e.refresh();
            },
        );
        self.on_library(
            |d, f| d.on_effect_dropped(move |text| f(text.to_string())),
            |e, text| {
                let Some(dragged) = library::dragged(&text) else {
                    return;
                };
                let op = {
                    let state = e.state.borrow();
                    let inspector = e.inspector.borrow();
                    let focus = Focus {
                        clip: state.selection.clip.as_deref(),
                        layer: state.selected.as_deref(),
                    };
                    library::stack_target(
                        &state.document.project().vj,
                        inspector.state.tab,
                        &focus,
                        inspector.state.group.as_deref(),
                    )
                    .and_then(|target| library::effect_op(&dragged, &target))
                };
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
    }

    /// Puts a file or a generator on the cell that is selected, as a drop of it there does.
    fn use_tile(self: &Rc<Self>, payload: &str) {
        let Some((row, column)) = self.selected_cell() else {
            self.data()
                .set_message(self.say("vj.library.noCell").into());
            return;
        };
        let (row, column) = (row as i32, column as i32);
        let target = self.view.borrow().target(row, column);
        let (Some(target), Some(dragged)) = (target, library::dragged(payload)) else {
            return;
        };
        let at = cells::drop_at(cells::Edge::Middle, &target.column, None);
        let over = target.clip.as_ref().map(|clip| clip.id.as_str());
        self.drop_on_grid(&dragged, &target.layer, at, over);
        // The clip put there is the one the keys act on next.
        self.select(row, column);
    }

    /// Writes the words of the library, once the window knows its language.
    pub(super) fn word_library(&self) {
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        let words = crate::live::Say {
            plain: &say,
            with: &with,
        };
        self.library.borrow_mut().word(&self.window, &words);
    }

    /// A double click on an effect of the library: it goes to the clip, the layer, the group or the composition the
    /// inspector is about.
    fn add_effect(self: &Rc<Self>, dragged: &Dragged) {
        let Some((op, to)) = library::add_op(dragged, self.browser_target()) else {
            return;
        };
        self.edit(op);
        // The composition's stack is on its own tab, which comes forward.
        if to == EffectTarget::Composition {
            self.show_inspector(Inspected::Composition, true);
            self.refresh();
        }
    }

    /// The stack a double click on an effect, or a click on a preset, of the library goes to.
    pub(super) fn browser_target(&self) -> Option<EffectTarget> {
        let state = self.state.borrow();
        let inspector = self.inspector.borrow();
        let focus = Focus {
            clip: state.selection.clip.as_deref(),
            layer: state.selected.as_deref(),
        };
        library::browser_target(
            &state.document.project().vj,
            inspector.state.tab,
            &focus,
            inspector.state.group.as_deref(),
        )
    }

    /// Chooses where the media tab takes its files from. The first time the library is shown it is scanned.
    pub(super) fn show_source(self: &Rc<Self>, source: Source) {
        let first = {
            let mut view = self.library.borrow_mut();
            view.folders.source = source;
            view.changed();
            source == Source::Library && !view.folders.loaded()
        };
        if first {
            self.folders_ask(LibraryOp::Refresh);
        } else {
            self.refresh();
        }
    }

    /// The search or the kind changed: the folders list what matches them.
    fn folders_narrowed(self: &Rc<Self>) {
        if self.library.borrow().folders.source == Source::Library {
            self.folders_ask(LibraryOp::List);
        }
    }

    /// Asks the library of folders for `op` and shows what it answers. The backend takes one at a time, each with the
    /// search, the kind, the folder and the favourites the window has when its turn comes.
    pub(super) fn folders_ask(self: &Rc<Self>, op: LibraryOp) {
        self.library.borrow_mut().folders.queue(op);
        self.folders_run();
    }

    fn folders_run(self: &Rc<Self>) {
        let (op, query, kind, favorites, scope) = {
            let mut view = self.library.borrow_mut();
            let Some(op) = view.folders.start() else {
                return;
            };
            let kind = match view.filter.kind {
                Kind::All => LibraryKind::All,
                Kind::Video => LibraryKind::Video,
                Kind::Image => LibraryKind::Image,
                Kind::Sound => LibraryKind::Sound,
            };
            (
                op,
                view.filter.query.clone(),
                kind,
                view.folders.favorites,
                view.folders.scope.clone(),
            )
        };
        // Old shows' favourites are carried into the library when it is rescanned.
        let legacy = matches!(op, LibraryOp::Refresh)
            .then(|| self.state.borrow().document.project().videos.clone());
        self.library.borrow_mut().changed();
        self.refresh();
        self.background(
            move |app| app.vj_media_library(op, &query, kind, favorites, scope.as_deref(), legacy),
            |editor, answer| {
                let view = match answer {
                    Ok(view) => Some(view),
                    Err(err) => {
                        log::warn!("the media library did not answer: {err}");
                        editor
                            .data()
                            .set_message(editor.told(&err.to_string()).into());
                        None
                    }
                };
                {
                    let mut library = editor.library.borrow_mut();
                    library.folders.finished(view);
                    library.changed();
                }
                editor.refresh();
                editor.folders_run();
            },
        );
    }

    /// Asks which folder to link to the library.
    fn link_folder(self: &Rc<Self>) {
        self.background(
            |_| rfd::FileDialog::new().pick_folder(),
            |editor, folder| {
                if let Some(path) = folder {
                    editor.link_folders(vec![path]);
                }
            },
        );
    }

    /// Writes the question of an unlink that waits for a yes into the window.
    fn sync_unlinking(&self) {
        let path = self.library.borrow().folders.unlinking.clone();
        let data = self.window.global::<LibraryData>();
        if let Some(path) = &path {
            data.set_unlink_title(self.say("vj.library.unlinkTitle").into());
            data.set_unlink_label(self.say("vj.library.unlinkAction").into());
            data.set_unlink_body(
                self.say1("vj.library.unlinkBody", &path.display().to_string())
                    .into(),
            );
        }
        data.set_unlinking(path.is_some());
    }

    /// Plays the start of the video under the pointer, once it has rested there.
    fn hover_media(self: &Rc<Self>, tab: i32, at: i32, on: bool) {
        let target = Tab::from_index(tab).filter(|_| on).and_then(|tab| {
            match self.library.borrow().entry(tab, at) {
                // Pictures stay still; a file that is not ready has nothing to play.
                Some(Entry::Tile(tile))
                    if tile.state == Media::Ready
                        && !matches!(
                            tile.badge,
                            Some(Badge::Still | Badge::Vector | Badge::Sound)
                        ) =>
                {
                    match (&tile.picture, &tile.asset) {
                        (Picture::File(path), _) => {
                            Some((tile.payload.clone(), Hovered::File(path.clone())))
                        }
                        (Picture::Video(_), Some(asset)) => {
                            Some((tile.payload.clone(), Hovered::Asset(asset.clone())))
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        });
        let payload = target.as_ref().map(|(payload, _)| payload.clone());
        self.hover_want.replace(payload);
        self.window
            .global::<LibraryData>()
            .set_preview_payload(Default::default());
        let Some((payload, target)) = target else {
            return;
        };
        let weak = Rc::downgrade(self);
        slint::Timer::single_shot(HOVER_REST, move || {
            let Some(editor) = weak.upgrade() else {
                return;
            };
            if editor.hover_want.borrow().as_ref() != Some(&payload) {
                return;
            }
            editor.background(
                move |app| {
                    match target {
                        Hovered::File(path) => app.vj_library_hover(&path),
                        Hovered::Asset(asset) => app.vj_media_hover(&asset),
                    }
                    .ok()
                    .and_then(|(meta, jpeg)| crate::timeline::strip_of(&meta, &jpeg))
                },
                move |editor, strip| {
                    let Some(strip) = strip else { return };
                    if editor.hover_want.borrow().as_ref() != Some(&payload) {
                        return;
                    }
                    let data = editor.window.global::<LibraryData>();
                    data.set_preview(crate::vj::picture(
                        strip.tile_w * strip.count,
                        strip.tile_h,
                        &strip.rgba,
                    ));
                    data.set_preview_frames(strip.count as i32);
                    data.set_preview_frame((strip.seconds * 1000.0).max(40.0) as i64);
                    data.set_preview_payload(payload.into());
                },
            );
        });
    }

    /// Links `paths` to the library and shows it.
    pub(super) fn link_folders(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.library.borrow_mut().folders.source = Source::Library;
        self.folders_ask(LibraryOp::Link { paths });
    }

    /// Reads the posters the tiles in view asked for, a few at a time.
    fn read_posters(self: &Rc<Self>) {
        loop {
            let Some(path) = self.library.borrow_mut().folders.next_poster() else {
                return;
            };
            let name = path.clone();
            self.background(
                move |app| {
                    app.vj_library_poster(&name)
                        .ok()
                        .and_then(|(meta, jpeg): (VideoThumbs, Vec<u8>)| {
                            crate::timeline::strip_of(&meta, &jpeg)
                        })
                        .map(std::sync::Arc::new)
                },
                move |editor, strip| {
                    {
                        let mut library = editor.library.borrow_mut();
                        library.folders.poster_read(&path, strip);
                        library.changed();
                    }
                    editor.refresh();
                    editor.read_posters();
                },
            );
        }
    }

    /// Asks which files to add to the media of the show, where nothing waits for it.
    pub(super) fn import_media(self: &Rc<Self>) {
        self.background(
            |_| {
                let all: Vec<&str> = VIDEO_EXTENSIONS
                    .iter()
                    .chain(IMAGE_EXTENSIONS)
                    .chain(AUDIO_EXTENSIONS)
                    .copied()
                    .collect();
                rfd::FileDialog::new()
                    .add_filter("Media", &all)
                    .add_filter("Video", VIDEO_EXTENSIONS)
                    .add_filter("Image", IMAGE_EXTENSIONS)
                    .add_filter("Sound", AUDIO_EXTENSIONS)
                    .pick_files()
                    .unwrap_or_default()
            },
            |editor, paths| editor.add_media(&paths),
        );
    }

    /// Asks for a picture of an image sequence, writes the sequence as a HAP video and adds that to the media.
    pub(super) fn import_sequence(self: &Rc<Self>) {
        self.background(
            |_| {
                let pictures: Vec<&str> = IMAGE_EXTENSIONS
                    .iter()
                    .copied()
                    .filter(|extension| *extension != "svg")
                    .collect();
                rfd::FileDialog::new()
                    .add_filter("Image", &pictures)
                    .pick_file()
            },
            |editor, picture| {
                if let Some(picture) = picture {
                    editor.convert_sequence(picture);
                }
            },
        );
    }

    /// "Show in media browser" on a clip of a video.
    pub(super) fn show_in_media(self: &Rc<Self>, clip: &str) {
        let asset = library::asset_of(&self.state.borrow().document.project().vj, clip);
        if let Some(asset) = asset {
            self.library.borrow_mut().folders.source = Source::Project;
            self.library.borrow_mut().reveal(&asset);
            self.reveal_panel("files", true);
            self.refresh();
        }
    }

    /// "Show in folder" on a clip of a video whose file is on the disk.
    pub(super) fn reveal_media(&self, clip: &str) {
        let state = self.state.borrow();
        let project = state.document.project();
        let path = library::asset_of(&project.vj, clip)
            .and_then(|asset| project.videos.iter().find(|video| video.id == asset))
            .and_then(|video| video.link.as_ref())
            .map(|link| PathBuf::from(&link.path));
        drop(state);
        let Some(folder) = path.as_deref().and_then(std::path::Path::parent) else {
            return;
        };
        if let Err(err) = open::that_detached(folder) {
            log::warn!("the folder of a file did not open: {err}");
        }
    }
}

/// Whether the clip's video can be shown in its folder: it is linked and its file is there.
pub(super) fn on_disk(
    project: &xhape_project::Project,
    offline: &HashSet<String>,
    clip: &str,
) -> Option<bool> {
    let asset = library::asset_of(&project.vj, clip)?;
    let video = project.videos.iter().find(|video| video.id == asset);
    Some(video.is_some_and(|video| video.link.is_some() && !offline.contains(&video.id)))
}
