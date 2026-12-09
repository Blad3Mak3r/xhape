//! The library panel of the VJ window: what its controls say the user did, as the edits the backend makes of it
//! (`xhape_app::vj_view::library`). A drag from the panel ends on a cell of the grid or on the inspector, whose
//! callbacks come here to be read; the media import asks for files and hands them to the backend.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle;
use xhape_app::vj_view::inspector::{Focus, Tab as Inspected};
use xhape_app::vj_view::library::{self, Dragged, Entry, Kind, Tab};
use xhape_project::media::{IMAGE_EXTENSIONS, VIDEO_EXTENSIONS};
use xhape_project::vj::EffectTarget;

use super::VjEditor;
use crate::LibraryData;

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
            |d, f| d.on_tab_picked(f),
            |e, index| {
                if let Some(tab) = Tab::from_index(index) {
                    e.library.borrow_mut().show(tab);
                    e.refresh();
                }
            },
        );
        self.on_library(
            |d, f| d.on_query_edited(move |text| f(text.to_string())),
            |e, text| {
                e.library.borrow_mut().filter.query = text;
                e.refresh();
            },
        );
        self.on_library(
            |d, f| d.on_kind_picked(f),
            |e, index| {
                if let Some(kind) = Kind::from_index(index) {
                    e.library.borrow_mut().filter.kind = kind;
                    e.refresh();
                }
            },
        );
        self.on_library(
            |d, f| d.on_import_clicked(move || f(())),
            |e, ()| e.import_media(),
        );
        self.on_library(
            |d, f| d.on_item_clicked(f),
            |e, at| {
                let mut view = e.library.borrow_mut();
                match view.entry(at) {
                    Some(Entry::Tile(tile)) => {
                        let asset = tile.asset.clone();
                        view.picked = if view.picked == asset { None } else { asset };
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
            |d, f| d.on_preset_clicked(move |at, chip| f((at, chip))),
            |e, (at, chip)| {
                let used = match e.library.borrow().entry(at) {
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
            |d, f| d.on_item_activated(f),
            |e, at| {
                let kind = match e.library.borrow().entry(at) {
                    Some(Entry::Card(card)) => card.kind.clone(),
                    _ => return,
                };
                e.add_effect(&kind);
            },
        );
        self.on_library(
            |d, f| d.on_width_changed(f),
            |e, width| {
                e.library.borrow_mut().set_width(width);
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
            self.inspector.borrow_mut().show(Inspected::Composition);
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

    /// Asks which files to add to the media of the show, where nothing waits for it.
    pub(super) fn import_media(self: &Rc<Self>) {
        self.background(
            |_| {
                let all: Vec<&str> = VIDEO_EXTENSIONS
                    .iter()
                    .chain(IMAGE_EXTENSIONS)
                    .copied()
                    .collect();
                rfd::FileDialog::new()
                    .add_filter("Media", &all)
                    .add_filter("Video", VIDEO_EXTENSIONS)
                    .add_filter("Image", IMAGE_EXTENSIONS)
                    .pick_files()
                    .unwrap_or_default()
            },
            |editor, paths| editor.add_media(&paths),
        );
    }

    /// Adds the files to the media of the show as one step of undo, without putting them on a clip.
    pub(super) fn add_media(self: &Rc<Self>, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let known: HashSet<String> = project.videos.iter().map(|v| v.id.clone()).collect();
        match self.app.project_add_vj_media(project, paths) {
            Ok(placed) => {
                let added: Vec<String> = placed
                    .state
                    .project
                    .videos
                    .iter()
                    .filter(|video| !known.contains(&video.id))
                    .map(|video| video.name.clone())
                    .collect();
                self.state
                    .borrow_mut()
                    .document
                    .apply(placed.state.project, placed.state.active);
                self.after_edit();
                let message = if placed.skipped > 0 {
                    self.say1("status.dropSkipped", &placed.skipped.to_string())
                } else if let [name] = added.as_slice() {
                    self.say1("status.imported", name)
                } else {
                    self.say1("status.importedMany", &added.len().to_string())
                };
                self.data().set_message(message.into());
            }
            Err(err) => {
                log::warn!("the media were not added: {err}");
                self.data().set_message(err.to_string().into());
            }
        }
    }

    /// "Show in media browser" on a clip of a video.
    pub(super) fn show_in_media(self: &Rc<Self>, clip: &str) {
        let asset = library::asset_of(&self.state.borrow().document.project().vj, clip);
        if let Some(asset) = asset {
            self.library.borrow_mut().reveal(&asset);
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
