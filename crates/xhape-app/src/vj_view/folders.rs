//! The library of linked folders on the media tab (plan item V5): the folders the user linked, shared by every VJ
//! show on the computer, what they hold and which files are favourites. The list itself is the backend's
//! (`App::vj_media_library`); this keeps what the window knows of it (the source shown, the folder and the
//! favourites it narrows to, the last answer, the posters read) and turns it into entries. Nothing here knows Slint.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use xhape_project::vj_library::{LibraryItem, LibraryOp, LibraryView};

use super::cells::Media;
use super::inspector::Word;
use super::library::{Badge, Dragged, Entry, Group, Picture, Tile, payload};
use crate::timeline_view::tiles::Strip;

/// Where the media tab takes its files from, in the order of its keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    /// The folders linked to the library.
    Library,
    /// The files of this show.
    #[default]
    Project,
}

impl Source {
    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Library),
            1 => Some(Self::Project),
            _ => None,
        }
    }
}

/// The most posters read at once.
const READING: usize = 3;

/// What the window keeps of the library of folders.
#[derive(Debug, Default)]
pub struct Folders {
    pub source: Source,
    /// The linked folder (or one inside it) the list is narrowed to.
    pub scope: Option<PathBuf>,
    pub favorites: bool,
    /// The folders whose files are folded away.
    pub collapsed: HashSet<PathBuf>,
    /// The folder whose unlinking waits for a yes.
    pub unlinking: Option<PathBuf>,
    /// The last answer of the backend; none until the first scan ends.
    pub view: Option<LibraryView>,
    /// What was asked of the backend and waits its turn: they run one at a time, so that a list never reads the
    /// library before an earlier change of it is saved.
    ops: VecDeque<LibraryOp>,
    running: bool,
    /// The backend is reading folders, which can take a while.
    pub scanning: bool,
    posters: HashMap<PathBuf, Arc<Strip>>,
    asked: HashSet<PathBuf>,
    queue: VecDeque<PathBuf>,
    reading: usize,
}

impl Folders {
    /// Whether the library was asked for already.
    pub fn loaded(&self) -> bool {
        self.view.is_some() || self.running || !self.ops.is_empty()
    }

    /// Whether the backend is at work or has more to do.
    pub fn busy(&self) -> bool {
        self.running || !self.ops.is_empty()
    }

    /// Asks for `op`; a list is not asked twice in a row, for the one that runs last reads what is wanted then.
    pub fn queue(&mut self, op: LibraryOp) {
        if matches!(op, LibraryOp::List) && matches!(self.ops.back(), Some(LibraryOp::List)) {
            return;
        }
        if matches!(op, LibraryOp::Refresh) {
            self.forget_failed();
        }
        self.ops.push_back(op);
    }

    /// The next thing to ask of the backend, when it is not at work.
    pub fn start(&mut self) -> Option<LibraryOp> {
        if self.running {
            return None;
        }
        let op = self.ops.pop_front()?;
        self.running = true;
        self.scanning = matches!(op, LibraryOp::Refresh | LibraryOp::Link { .. });
        Some(op)
    }

    /// The backend answered, or failed. The scope falls back to all the folders when its folder is not linked any
    /// more.
    pub fn finished(&mut self, view: Option<LibraryView>) {
        self.running = false;
        self.scanning = false;
        let Some(view) = view else { return };
        if let Some(scope) = &self.scope
            && !view.scopes.iter().any(|folder| &folder.path == scope)
        {
            self.scope = None;
        }
        self.view = Some(view);
    }

    /// The scopes to choose from, as `(name, path)`, after the entry of all the folders.
    pub fn scopes(&self) -> Vec<(&str, &Path)> {
        self.view.as_ref().map_or_else(Vec::new, |view| {
            view.scopes
                .iter()
                .map(|scope| (scope.name.as_str(), scope.path.as_path()))
                .collect()
        })
    }

    /// A library that was read and has no folder linked.
    pub fn none_linked(&self) -> bool {
        self.view
            .as_ref()
            .is_some_and(|view| view.folders.is_empty())
    }

    /// The place of the scope in the choices (0 is all the folders).
    pub fn scope_index(&self) -> usize {
        self.scope.as_deref().map_or(0, |scope| {
            self.scopes()
                .iter()
                .position(|(_, path)| *path == scope)
                .map_or(0, |at| at + 1)
        })
    }

    /// Chooses the scope by its place in the choices; false when nothing changed.
    pub fn pick_scope(&mut self, index: usize) -> bool {
        let scope = index
            .checked_sub(1)
            .and_then(|at| self.scopes().get(at).map(|(_, path)| path.to_path_buf()));
        let changed = scope != self.scope;
        self.scope = scope;
        changed
    }

    /// The folders, then the files they hold that match what the backend was asked.
    /// The heads of the folders with their files; `narrowed` says the search or the kind leave some out, in which
    /// case a linked folder with no file left has no head.
    pub fn entries(&self, narrowed: bool) -> Vec<Entry> {
        let Some(view) = &self.view else {
            return Vec::new();
        };
        let mut groups: BTreeMap<&Path, Vec<&LibraryItem>> = BTreeMap::new();
        for item in &view.items {
            if let Some(parent) = item.path.parent() {
                groups.entry(parent).or_default().push(item);
            }
        }
        let mut out = Vec::new();
        // A linked folder has its head even when it holds no file, so that it can be unlinked.
        if !narrowed && !self.favorites && self.scope.is_none() {
            for folder in &view.folders {
                groups.entry(folder.path.as_path()).or_default();
            }
        }
        for (path, items) in groups {
            let collapsed = self.collapsed.contains(path);
            let linked = view.folders.iter().find(|folder| folder.path == path);
            let label = view
                .scopes
                .iter()
                .find(|scope| scope.path == path)
                .map_or_else(|| path.display().to_string(), |scope| scope.name.clone());
            out.push(Entry::Group(Group {
                path: path.to_path_buf(),
                label,
                count: items.len(),
                collapsed,
                root: linked.is_some(),
                offline: linked.is_some_and(|folder| folder.offline),
            }));
            if !collapsed {
                out.extend(items.into_iter().map(|item| Entry::Tile(tile(item))));
            }
        }
        out
    }

    /// Folds the files of the folder away, or unfolds them.
    pub fn toggle_group(&mut self, path: &Path) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_path_buf());
        }
    }

    /// The file of the entry, for a click on its star.
    pub fn file(entry: Option<&Entry>) -> Option<&Path> {
        match entry {
            Some(Entry::Tile(tile)) => tile.path.as_deref(),
            _ => None,
        }
    }

    // ---- The posters ----

    /// The poster of `path`, once it was read.
    pub fn poster(&self, path: &Path) -> Option<&Arc<Strip>> {
        self.posters.get(path)
    }

    /// Asks for the poster of a file that shows; each is read once.
    pub fn want(&mut self, path: &Path) {
        if self.asked.insert(path.to_path_buf()) {
            self.queue.push_back(path.to_path_buf());
        }
    }

    /// The next poster to read, while fewer than [`READING`] are.
    pub fn next_poster(&mut self) -> Option<PathBuf> {
        if self.reading >= READING {
            return None;
        }
        let path = self.queue.pop_front()?;
        self.reading += 1;
        Some(path)
    }

    /// A poster was read, or could not be.
    pub fn poster_read(&mut self, path: &Path, strip: Option<Arc<Strip>>) {
        self.reading = self.reading.saturating_sub(1);
        if let Some(strip) = strip {
            self.posters.insert(path.to_path_buf(), strip);
        }
    }

    /// A rescan was asked: the files that had no poster may be read again.
    pub fn forget_failed(&mut self) {
        let posters = &self.posters;
        self.asked.retain(|path| posters.contains_key(path));
    }
}

fn tile(item: &LibraryItem) -> Tile {
    Tile {
        payload: payload(&Dragged::File(item.path.clone())),
        asset: None,
        path: Some(item.path.clone()),
        favorite: Some(item.favorite),
        name: Word::raw(&item.name),
        picture: Picture::File(item.path.clone()),
        badge: if item.sound {
            Some(Badge::Sound)
        } else {
            item.still.then_some(Badge::Still)
        },
        codec: String::new(),
        detail: String::new(),
        state: if item.offline {
            Media::Offline
        } else {
            Media::Ready
        },
        using: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::vj_library::{LibraryFolder, LibraryScope};

    fn item(path: &str, still: bool, favorite: bool, offline: bool) -> LibraryItem {
        LibraryItem {
            path: PathBuf::from(path),
            name: path.rsplit('/').next().unwrap().to_owned(),
            still,
            sound: false,
            favorite,
            offline,
        }
    }

    fn view() -> LibraryView {
        LibraryView {
            folders: vec![LibraryFolder {
                path: "/media".into(),
                offline: false,
            }],
            scopes: vec![
                LibraryScope {
                    path: "/media".into(),
                    name: "media".into(),
                },
                LibraryScope {
                    path: "/media/loops".into(),
                    name: "media / loops".into(),
                },
            ],
            items: vec![
                item("/media/tunnel.mp4", false, true, false),
                item("/media/logo.png", true, false, true),
            ],
        }
    }

    fn strip() -> Arc<Strip> {
        Arc::new(Strip {
            tile_w: 1,
            tile_h: 1,
            count: 1,
            seconds: 0.0,
            rgba: vec![0; 4],
        })
    }

    #[test]
    fn the_files_come_in_groups_by_folder() {
        let mut folders = Folders::default();
        assert!(folders.entries(false).is_empty());
        let mut with_loops = view();
        with_loops
            .items
            .push(item("/media/loops/beat.mp4", false, false, false));
        folders.finished(Some(with_loops));
        let entries = folders.entries(false);
        assert!(
            matches!(&entries[0], Entry::Group(g) if g.label == "media" && g.count == 2 && !g.collapsed && g.root && !g.offline)
        );
        let Entry::Tile(video) = &entries[1] else {
            panic!("a tile")
        };
        assert_eq!(video.favorite, Some(true));
        assert_eq!(video.badge, None);
        assert_eq!(video.state, Media::Ready);
        assert_eq!(video.asset, None);
        let Entry::Tile(still) = &entries[2] else {
            panic!("a tile")
        };
        assert_eq!(still.badge, Some(Badge::Still));
        assert_eq!(still.state, Media::Offline);
        assert!(
            matches!(&entries[3], Entry::Group(g) if g.label == "media / loops" && g.count == 1 && !g.root)
        );
        assert!(matches!(&entries[4], Entry::Tile(_)));
        assert_eq!(
            Folders::file(entries.get(1)),
            Some(Path::new("/media/tunnel.mp4"))
        );
        assert_eq!(Folders::file(entries.first()), None);

        // A folded group keeps its head and its count and loses its files.
        folders.toggle_group(Path::new("/media"));
        let entries = folders.entries(false);
        assert!(matches!(&entries[0], Entry::Group(g) if g.collapsed && g.count == 2));
        assert!(matches!(&entries[1], Entry::Group(_)));
        folders.toggle_group(Path::new("/media"));
        assert_eq!(folders.entries(false).len(), 5);
    }

    #[test]
    fn a_linked_folder_with_no_file_keeps_its_head_until_the_list_is_narrowed() {
        let mut folders = Folders::default();
        let mut empty = view();
        empty.items.clear();
        empty.folders[0].offline = true;
        folders.finished(Some(empty));
        let entries = folders.entries(false);
        assert!(matches!(&entries[..], [Entry::Group(g)] if g.count == 0 && g.root && g.offline));
        assert!(folders.entries(true).is_empty());
        folders.favorites = true;
        assert!(folders.entries(false).is_empty());
    }

    #[test]
    fn a_file_drags_as_its_path_and_is_named_back() {
        let dragged = Dragged::File(PathBuf::from("/media/a b:c.mp4"));
        assert_eq!(
            super::super::library::dragged(&payload(&dragged)),
            Some(dragged)
        );
    }

    #[test]
    fn changes_wait_their_turn_and_a_list_is_asked_once() {
        let mut folders = Folders::default();
        assert!(!folders.loaded());
        folders.queue(LibraryOp::Refresh);
        folders.queue(LibraryOp::List);
        folders.queue(LibraryOp::List);
        folders.queue(LibraryOp::Link {
            paths: vec!["/media".into()],
        });
        assert!(folders.loaded() && folders.busy());
        assert!(matches!(folders.start(), Some(LibraryOp::Refresh)));
        assert!(folders.scanning);
        assert!(folders.start().is_none());
        folders.finished(Some(view()));
        assert!(!folders.scanning);
        assert!(matches!(folders.start(), Some(LibraryOp::List)));
        folders.finished(None);
        assert!(matches!(folders.start(), Some(LibraryOp::Link { .. })));
        folders.finished(None);
        assert!(folders.start().is_none() && !folders.busy());
        assert!(folders.view.is_some());
    }

    #[test]
    fn the_scope_is_picked_by_its_place_and_dropped_with_its_folder() {
        let mut folders = Folders::default();
        folders.finished(Some(view()));
        assert_eq!(folders.scope_index(), 0);
        assert!(folders.pick_scope(2));
        assert_eq!(folders.scope.as_deref(), Some(Path::new("/media/loops")));
        assert_eq!(folders.scope_index(), 2);
        assert!(!folders.pick_scope(2));
        assert!(folders.pick_scope(0));
        assert_eq!(folders.scope, None);
        folders.pick_scope(1);
        let mut gone = view();
        gone.scopes.clear();
        folders.finished(Some(gone));
        assert_eq!(folders.scope, None);
    }

    #[test]
    fn posters_are_read_once_and_a_few_at_a_time() {
        let mut folders = Folders::default();
        let paths: Vec<PathBuf> = (0..5)
            .map(|n| PathBuf::from(format!("/m/{n}.mp4")))
            .collect();
        for path in &paths {
            folders.want(path);
            folders.want(path);
        }
        let started: Vec<_> = std::iter::from_fn(|| folders.next_poster()).collect();
        assert_eq!(started, paths[..READING]);
        folders.poster_read(&paths[0], Some(strip()));
        assert!(folders.poster(&paths[0]).is_some());
        assert_eq!(folders.next_poster(), Some(paths[3].clone()));
        // One that failed is asked for again after a rescan, one that was read is not.
        folders.poster_read(&paths[1], None);
        folders.forget_failed();
        folders.want(&paths[0]);
        folders.want(&paths[1]);
        folders.poster_read(&paths[2], None);
        assert_eq!(folders.next_poster(), Some(paths[4].clone()));
        assert_eq!(folders.next_poster(), Some(paths[1].clone()));
        assert_eq!(folders.next_poster(), None);
    }
}
