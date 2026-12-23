//! Native VJ grid and library drops. Windows and X11 need a cursor sample alongside winit's paths.
//! Wayland sends the surface coordinates and transfers the URI list after the drop.

#[cfg(target_os = "linux")]
use crate::wayland_drop as wayland;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Model, Timer, TimerMode};
use xhape_app::vj_view::cells::{self, Edge};
use xhape_project::vj::DropAt;
use xhape_project::{MediaKind, media_kind};

use super::VjEditor;
use crate::windowing::{cursor, digit};
use crate::{DockData, VjDropGrid, VjLayer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hit {
    row: i32,
    column: i32,
    edge: i32,
}

fn hit(
    grid: &VjDropGrid,
    rows: impl Iterator<Item = VjLayer>,
    columns: usize,
    (x, y): (f32, f32),
) -> Option<Hit> {
    let x = x - grid.x;
    let y = y - grid.y;
    if !(0.0..grid.width).contains(&x) || !(0.0..grid.height).contains(&y) || grid.cell_width <= 0.0
    {
        return None;
    }
    let x = x - grid.scroll_x;
    let y = y - grid.scroll_y;
    let stride = grid.cell_width + 4.0;
    let column = (x / stride).floor() as usize;
    let within = x - column as f32 * stride;
    let edge_width = (grid.cell_width / 4.0).min(12.0);
    let edge = if column == columns && within < grid.cell_width / 2.0 {
        0
    } else if column >= columns || within >= grid.cell_width {
        return None;
    } else if within < edge_width {
        -1
    } else if within > grid.cell_width - edge_width {
        1
    } else {
        0
    };

    let mut top = 0.0;
    for (row, layer) in rows.enumerate() {
        let start = top + if layer.split { 8.0 } else { grid.gap };
        let height = if layer.collapsed {
            28.0
        } else if layer.group_row {
            66.0
        } else {
            grid.row_height
        };
        top = start + height;
        if (start..top).contains(&y) {
            return (!layer.group_row).then_some(Hit {
                row: i32::try_from(row).ok()?,
                column: i32::try_from(column).ok()?,
                edge,
            });
        }
    }
    None
}

/// One frame at the grid's 60 Hz refresh rate. The layer headers only scroll vertically.
fn scroll_target(grid: &VjDropGrid, (x, y): (f32, f32)) -> Option<(f32, f32)> {
    let x = x - grid.x;
    let y = y - grid.y;
    if !(-grid.header_width - 4.0..grid.width).contains(&x) || !(0.0..grid.height).contains(&y) {
        return None;
    }
    let step = |at: f32, size: f32| {
        let band = 28.0_f32.min(size / 3.0);
        if at < band {
            8.0
        } else if at > size - band {
            -8.0
        } else {
            0.0
        }
    };
    let dx = if x < 0.0 { 0.0 } else { step(x, grid.width) };
    let dy = step(y, grid.height);
    let next = (
        (grid.scroll_x + dx).clamp(grid.min_x, 0.0),
        (grid.scroll_y + dy).clamp(grid.min_y, 0.0),
    );
    (next != (grid.scroll_x, grid.scroll_y)).then_some(next)
}

enum Target {
    Library,
    Grid(Hit),
}

fn in_library(leaf: &crate::DockLeaf, tab_height: f32, x: f32, y: f32) -> bool {
    leaf.kind == 2
        && (leaf.x..leaf.x + leaf.width).contains(&x)
        && (leaf.y + tab_height..leaf.y + leaf.height).contains(&y)
}

enum Destination {
    Library,
    Grid { layer: String, at: DropAt },
}

struct Pending {
    destination: Destination,
    paths: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct FileDrag {
    #[cfg(target_os = "linux")]
    wayland: Option<wayland::Receiver>,
    hovering: bool,
    pointer: Option<(f32, f32)>,
    pending: Option<Pending>,
    imports: std::collections::VecDeque<Pending>,
    // Winit delivers a multi-file drop as consecutive DroppedFile events.
    batch: Timer,
}

fn supported(path: &Path) -> bool {
    matches!(media_kind(path), Some(MediaKind::Video | MediaKind::Image))
}

impl VjEditor {
    pub(super) fn wire_file_drop(self: &Rc<Self>) {
        #[cfg(target_os = "linux")]
        wayland::attach(self, &self.window, |editor, receiver| {
            editor.file_drag.borrow_mut().wayland = Some(receiver);
        });
        let weak = Rc::downgrade(self);
        self.window
            .window()
            .on_winit_window_event(move |window, event| {
                let Some(editor) = weak.upgrade() else {
                    return EventResult::Propagate;
                };
                if let WindowEvent::KeyboardInput { event, .. } = event
                    && event.state == ElementState::Pressed
                {
                    editor.digit.set(digit(event.physical_key));
                }
                match event {
                    WindowEvent::CursorMoved { position, .. } => {
                        let p = position.to_logical::<f32>(f64::from(window.scale_factor()));
                        editor.file_drag.borrow_mut().pointer = Some((p.x, p.y));
                        return EventResult::Propagate;
                    }
                    WindowEvent::CursorLeft { .. } => {
                        editor.file_drag.borrow_mut().pointer = None;
                        return EventResult::Propagate;
                    }
                    WindowEvent::KeyboardInput { event, .. }
                        if event.state == ElementState::Pressed
                            && event.logical_key == Key::Named(NamedKey::Escape)
                            && editor.window.global::<crate::LibraryData>().get_dragging() =>
                    {
                        // Slint ends an in-window drag on Exit without sending Drop to the target.
                        window.dispatch_event(slint::platform::WindowEvent::PointerExited);
                    }
                    WindowEvent::HoveredFile(path) => {
                        if supported(path) || path.is_dir() {
                            editor.file_drag.borrow_mut().hovering = true;
                            editor.show_file_hit(editor.file_hit(window));
                        }
                    }
                    WindowEvent::HoveredFileCancelled => {
                        editor.clear_file_hover();
                    }
                    WindowEvent::DroppedFile(path) => {
                        let linked = editor.link_dropped_folder(window, path);
                        editor.clear_file_hover();
                        if !linked {
                            editor.queue_file(window, path.clone());
                        }
                    }
                    _ => return EventResult::Propagate,
                }
                EventResult::PreventDefault
            });
    }

    pub(super) fn tick_file_drag(self: &Rc<Self>) {
        #[cfg(target_os = "linux")]
        {
            let update = self
                .file_drag
                .borrow_mut()
                .wayland
                .as_mut()
                .map(wayland::Receiver::poll);
            if let Some((pointer, batches)) = update {
                for (import, paths) in batches {
                    import(paths);
                }
                if let Some(position) = pointer {
                    self.file_drag.borrow_mut().hovering = true;
                    self.scroll_drag(Some(position), true);
                    return;
                }
                if self.file_drag.borrow().hovering {
                    self.clear_file_hover();
                }
            }
        }
        let native = self.file_drag.borrow().hovering;
        if !native && !self.window.global::<crate::LibraryData>().get_dragging() {
            return;
        }
        let window = self.window.window();
        let pointer = if native {
            cursor(window)
        } else {
            self.file_drag.borrow().pointer
        };
        self.scroll_drag(pointer, native);
    }

    fn scroll_drag(&self, pointer: Option<(f32, f32)>, native: bool) {
        if native && pointer.is_some_and(|p| self.library_at(p)) {
            self.show_file_hit(Some(Target::Library));
            return;
        }
        let Some(position) = pointer.filter(|_| self.grid_available()) else {
            if native {
                self.show_file_hit(None);
            }
            return;
        };
        let data = self.data();
        let mut grid = self.geometry();
        if let Some((x, y)) = scroll_target(&grid, position) {
            data.set_grid_x(x);
            data.set_grid_y(y);
            grid.scroll_x = x;
            grid.scroll_y = y;
            if !native {
                // Slint negotiates the target on motion, even when only the content moved.
                self.window
                    .window()
                    .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(position.0, position.1),
                    });
            }
        }
        if native {
            self.show_file_hit(self.hit_at(&grid, position).map(Target::Grid));
        }
    }

    fn accepts_file_drop(&self) -> bool {
        self.accepts_project_input() && !self.window.get_modal_open()
    }

    fn grid_available(&self) -> bool {
        self.accepts_file_drop()
            && self
                .window
                .global::<DockData>()
                .get_leaves()
                .iter()
                .any(|leaf| leaf.kind == 0)
    }

    fn geometry(&self) -> VjDropGrid {
        let data = self.data();
        // The geometry change notification can lag a wheel or timer event by one frame.
        VjDropGrid {
            scroll_x: data.get_grid_x(),
            scroll_y: data.get_grid_y(),
            ..data.get_external_geometry()
        }
    }

    fn library_at(&self, (x, y): (f32, f32)) -> bool {
        self.accepts_file_drop()
            && self
                .window
                .global::<DockData>()
                .get_leaves()
                .iter()
                .any(|leaf| {
                    in_library(
                        &leaf,
                        self.window.get_dock_tab_height(),
                        x - self.window.get_dock_x(),
                        y - self.window.get_dock_y(),
                    )
                })
    }

    fn file_hit(&self, window: &slint::Window) -> Option<Target> {
        self.target_at(cursor(window)?)
    }

    fn target_at(&self, position: (f32, f32)) -> Option<Target> {
        if self.library_at(position) {
            return Some(Target::Library);
        }
        if !self.grid_available() {
            return None;
        }
        self.hit_at(&self.geometry(), position).map(Target::Grid)
    }

    fn hit_at(&self, grid: &VjDropGrid, position: (f32, f32)) -> Option<Hit> {
        let data = self.data();
        hit(
            grid,
            data.get_layers().iter(),
            data.get_columns().row_count(),
            position,
        )
    }

    fn show_file_hit(&self, target: Option<Target>) {
        let data = self.data();
        data.set_external_library(matches!(target, Some(Target::Library)));
        let target = match target {
            Some(Target::Grid(hit)) => Some(hit),
            _ => None,
        };
        data.set_external_row(target.map_or(-1, |hit| hit.row));
        data.set_external_column(target.map_or(-1, |hit| hit.column));
        data.set_external_edge(target.map_or(0, |hit| hit.edge));
    }

    fn clear_file_hover(&self) {
        self.file_drag.borrow_mut().hovering = false;
        self.show_file_hit(None);
    }

    fn pending_at(&self, target: Target) -> Option<Pending> {
        let Target::Grid(target) = target else {
            return Some(Pending {
                destination: Destination::Library,
                paths: Vec::new(),
            });
        };
        let layer = self.layer_id(target.row)?;
        let at = if let Some(cell) = self.view.borrow().target(target.row, target.column) {
            cells::drop_at(Edge::of(target.edge), &cell.column, cell.next.as_deref())
        } else {
            DropAt::End
        };
        Some(Pending {
            destination: Destination::Grid { layer, at },
            paths: Vec::new(),
        })
    }

    fn queue_file(self: &Rc<Self>, window: &slint::Window, path: PathBuf) {
        if !self.accepts_file_drop() {
            return;
        }
        let mut drag = self.file_drag.borrow_mut();
        if drag.pending.is_none() {
            let Some(target) = self.file_hit(window) else {
                return;
            };
            drag.pending = self.pending_at(target);
        }
        let Some(pending) = drag.pending.as_mut() else {
            return;
        };
        pending.paths.push(path);
        let weak = Rc::downgrade(self);
        drag.batch.start(
            TimerMode::SingleShot,
            Duration::from_millis(30),
            move || {
                if let Some(editor) = weak.upgrade() {
                    editor.place_files();
                }
            },
        );
    }

    fn place_files(self: &Rc<Self>) {
        let Some(pending) = self.file_drag.borrow_mut().pending.take() else {
            return;
        };
        self.apply_files(pending);
    }

    /// A file of a linked folder was dropped on the grid: it is imported and placed as a file dropped from the system.
    pub(super) fn drop_library_file(self: &Rc<Self>, path: PathBuf, layer: &str, at: DropAt) {
        self.apply_files(Pending {
            destination: Destination::Grid {
                layer: layer.to_owned(),
                at,
            },
            paths: vec![path],
        });
    }

    /// A folder dropped from the system on the library is linked to it; false when it was not dropped there.
    fn link_dropped_folder(self: &Rc<Self>, window: &slint::Window, path: &Path) -> bool {
        if !path.is_dir()
            || !self.accepts_file_drop()
            || !matches!(self.file_hit(window), Some(Target::Library))
        {
            return false;
        }
        self.link_folders(vec![path.to_path_buf()]);
        true
    }

    pub(super) fn add_media(self: &Rc<Self>, paths: &[PathBuf]) {
        self.enqueue_import(Pending {
            destination: Destination::Library,
            paths: paths.to_vec(),
        });
    }

    fn apply_files(self: &Rc<Self>, pending: Pending) {
        if self.accepts_file_drop() {
            self.enqueue_import(pending);
        }
    }

    fn enqueue_import(self: &Rc<Self>, pending: Pending) {
        if !pending.paths.iter().any(|path| supported(path)) {
            return;
        }
        self.file_drag.borrow_mut().imports.push_back(pending);
        if self.data().get_importing() == 0 {
            self.import_next();
        }
    }

    // Serialize project edits, but let preview workers continue while the next batch is staged.
    fn import_next(self: &Rc<Self>) {
        let Some(Pending { destination, paths }) = self.file_drag.borrow_mut().imports.pop_front()
        else {
            self.data().set_importing(0);
            return;
        };
        let count = paths.len();
        self.data().set_importing(count as i32);
        let before = self.state.borrow().document.project().clone();
        let project = before.clone();
        let library = matches!(destination, Destination::Library);
        self.background(
            move |app| match destination {
                Destination::Library => app.project_add_vj_media(project, &paths),
                Destination::Grid { layer, at } => app.project_drop_vj(project, &paths, &layer, at),
            },
            move |editor, result| {
                let message = match result {
                    Ok(_) if editor.state.borrow().document.project() != &before => {
                        editor.say("prefs.importChanged")
                    }
                    Ok(placed) => {
                        let message = if placed.skipped > 0 {
                            editor.say1("status.dropSkipped", &placed.skipped.to_string())
                        } else if library
                            && count == 1
                            && let Some(video) = placed.state.project.videos.last()
                        {
                            editor.say1("status.imported", &video.name)
                        } else {
                            editor.say1("status.importedMany", &count.to_string())
                        };
                        editor.media_changed(placed.state);
                        message
                    }
                    Err(err) => editor.told(&err.to_string()),
                };
                editor.data().set_message(message.into());
                editor.import_next();
            },
        );
    }
}

#[cfg(target_os = "linux")]
impl wayland::Target for VjEditor {
    fn accepts(&self, position: (f32, f32)) -> bool {
        self.target_at(position).is_some()
    }

    fn prepare(self: Rc<Self>, position: (f32, f32)) -> Option<wayland::Import> {
        let mut pending = self.pending_at(self.target_at(position)?)?;
        let weak = Rc::downgrade(&self);
        Some(Box::new(move |paths| {
            if let Some(editor) = weak.upgrade() {
                pending.paths = paths;
                editor.apply_files(pending);
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_visible_library_body_accepts_files() {
        let mut leaf = crate::DockLeaf {
            kind: 2,
            x: 30.,
            y: 15.,
            width: 200.,
            height: 120.,
            ..Default::default()
        };
        assert!(in_library(&leaf, 24., 30., 39.));
        assert!(!in_library(&leaf, 24., 30., 38.));
        assert!(!in_library(&leaf, 24., 230., 39.));
        assert!(!in_library(&leaf, 24., 31., 135.));
        leaf.kind = 4;
        assert!(!in_library(&leaf, 24., 31., 40.));
    }

    #[test]
    fn vj_modals_block_file_drops_until_closed() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::VjWindow::new().unwrap();
        let presets = window.global::<crate::PresetsData>();
        let mappings = window.global::<crate::MapFileData>();

        assert!(!window.get_modal_open());
        presets.set_managing(true);
        assert!(window.get_modal_open());
        presets.set_managing(false);
        presets.set_asking(true);
        assert!(window.get_modal_open());
        presets.set_asking(false);
        let library = window.global::<crate::LibraryData>();
        library.set_unlinking(true);
        assert!(window.get_modal_open());
        library.set_unlinking(false);
        presets.set_removing(true);
        assert!(window.get_modal_open());
        presets.set_removing(false);
        mappings.set_asking(true);
        assert!(window.get_modal_open());
        mappings.set_asking(false);
        window.set_asking_unsaved(true);
        assert!(window.get_modal_open());
        window.set_asking_unsaved(false);
        assert!(!window.get_modal_open());

        let about = window.global::<crate::AboutState>();
        about.set_visible(true);
        assert!(window.get_modal_open());
        about.set_visible(false);
        assert!(!window.get_modal_open());
    }

    fn grid() -> VjDropGrid {
        VjDropGrid {
            x: 100.0,
            y: 30.0,
            width: 300.0,
            height: 120.0,
            cell_width: 100.0,
            row_height: 80.0,
            gap: 4.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            min_x: -120.0,
            min_y: -100.0,
            header_width: 80.0,
        }
    }

    fn at(grid: &VjDropGrid, x: f32, y: f32) -> Option<Hit> {
        hit(grid, std::iter::once(VjLayer::default()), 2, (x, y))
    }

    #[test]
    fn distinguishes_cell_edges_and_end_zone() {
        let grid = grid();
        assert_eq!(at(&grid, 105.0, 40.0).map(|h| h.edge), Some(-1));
        assert_eq!(at(&grid, 150.0, 40.0).map(|h| h.edge), Some(0));
        assert_eq!(at(&grid, 195.0, 40.0).map(|h| h.edge), Some(1));
        assert_eq!(at(&grid, 325.0, 40.0).map(|h| h.column), Some(2));
        assert_eq!(at(&grid, 202.0, 40.0), None);
    }

    #[test]
    fn rejects_headers_groups_and_clipped_positions() {
        let grid = grid();
        assert_eq!(at(&grid, 99.0, 40.0), None);
        assert_eq!(at(&grid, 150.0, 32.0), None);
        let group = VjLayer {
            group_row: true,
            ..Default::default()
        };
        assert_eq!(hit(&grid, std::iter::once(group), 2, (150.0, 40.0)), None);
    }

    #[test]
    fn auto_scroll_respects_headers_edges_and_limits() {
        let mut grid = grid();
        assert_eq!(scroll_target(&grid, (250.0, 90.0)), None);
        assert_eq!(scroll_target(&grid, (101.0, 31.0)), None);
        assert_eq!(scroll_target(&grid, (399.0, 149.0)), Some((-8.0, -8.0)));
        assert_eq!(scroll_target(&grid, (400.0, 149.0)), None);
        grid.scroll_x = -118.0;
        grid.scroll_y = -99.0;
        assert_eq!(scroll_target(&grid, (399.0, 149.0)), Some((-120.0, -100.0)));
        assert_eq!(scroll_target(&grid, (101.0, 31.0)), Some((-110.0, -91.0)));
        assert_eq!(scroll_target(&grid, (50.0, 31.0)), Some((-118.0, -91.0)));
    }

    #[test]
    fn scroll_offsets_follow_the_visible_cells() {
        let grid = VjDropGrid {
            scroll_x: -104.0,
            scroll_y: -84.0,
            ..grid()
        };
        let rows = [VjLayer::default(), VjLayer::default()];
        assert_eq!(
            hit(&grid, rows.into_iter(), 2, (150.0, 40.0)),
            Some(Hit {
                row: 1,
                column: 1,
                edge: 0,
            })
        );
    }
}
