//! Native VJ grid drops. Windows and X11 need a cursor sample alongside winit's paths.
//! Wayland sends the surface coordinates and transfers the URI list after the drop.

#[cfg(target_os = "linux")]
mod wayland;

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

struct Pending {
    layer: String,
    at: DropAt,
    paths: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct FileDrag {
    #[cfg(target_os = "linux")]
    wayland: Option<wayland::Receiver>,
    hovering: bool,
    pointer: Option<(f32, f32)>,
    pending: Option<Pending>,
    // Winit delivers a multi-file drop as consecutive DroppedFile events.
    batch: Timer,
}

fn supported(path: &Path) -> bool {
    matches!(media_kind(path), Some(MediaKind::Video | MediaKind::Image))
}

impl VjEditor {
    pub(super) fn wire_file_drop(self: &Rc<Self>) {
        #[cfg(target_os = "linux")]
        {
            let weak = Rc::downgrade(self);
            let window = self.window.as_weak();
            if let Err(err) = slint::spawn_local(async move {
                let Some(window) = window.upgrade() else {
                    return;
                };
                if let Ok(native) = window.window().winit_window().await
                    && let Some(editor) = weak.upgrade()
                {
                    editor.file_drag.borrow_mut().wayland = wayland::Receiver::new(native, weak);
                }
            }) {
                log::warn!("could not attach Wayland file drops: {err}");
            }
        }
        let weak = Rc::downgrade(self);
        self.window
            .window()
            .on_winit_window_event(move |window, event| {
                let Some(editor) = weak.upgrade() else {
                    return EventResult::Propagate;
                };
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
                        if supported(path) {
                            editor.file_drag.borrow_mut().hovering = true;
                            editor.show_file_hit(editor.file_hit(window));
                        }
                    }
                    WindowEvent::HoveredFileCancelled => {
                        editor.clear_file_hover();
                    }
                    WindowEvent::DroppedFile(path) => {
                        editor.clear_file_hover();
                        editor.queue_file(window, path.clone());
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
                for batch in batches {
                    self.apply_files(batch);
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
            self.show_file_hit(self.hit_at(&grid, position));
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

    fn file_hit(&self, window: &slint::Window) -> Option<Hit> {
        if !self.grid_available() {
            return None;
        }
        self.hit_at(&self.geometry(), cursor(window)?)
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

    fn show_file_hit(&self, target: Option<Hit>) {
        let data = self.data();
        data.set_external_row(target.map_or(-1, |hit| hit.row));
        data.set_external_column(target.map_or(-1, |hit| hit.column));
        data.set_external_edge(target.map_or(0, |hit| hit.edge));
    }

    fn clear_file_hover(&self) {
        self.file_drag.borrow_mut().hovering = false;
        self.show_file_hit(None);
    }

    fn pending_at(&self, target: Hit) -> Option<Pending> {
        let layer = self.layer_id(target.row)?;
        let at = if let Some(cell) = self.view.borrow().target(target.row, target.column) {
            cells::drop_at(Edge::of(target.edge), &cell.column, cell.next.as_deref())
        } else {
            DropAt::End
        };
        Some(Pending {
            layer,
            at,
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

    fn apply_files(self: &Rc<Self>, pending: Pending) {
        if !self.accepts_file_drop() || !pending.paths.iter().any(|path| supported(path)) {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        match self
            .app
            .project_drop_vj(project, &pending.paths, &pending.layer, pending.at)
        {
            Ok(placed) => {
                self.state
                    .borrow_mut()
                    .document
                    .apply(placed.state.project, placed.state.active);
                self.after_edit();
                let message = if placed.skipped > 0 {
                    self.say1("status.dropSkipped", &placed.skipped.to_string())
                } else {
                    self.say1("status.importedMany", &pending.paths.len().to_string())
                };
                self.data().set_message(message.into());
            }
            Err(err) => {
                log::warn!("the files were not placed on the grid: {err}");
                self.data().set_message(err.to_string().into());
            }
        }
    }
}

fn cursor(window: &slint::Window) -> Option<(f32, f32)> {
    window
        .with_winit_window(|native| {
            let origin = native.inner_position().ok()?;
            let (x, y) = screen_cursor()?;
            let scale = window.scale_factor();
            Some(((x - origin.x) as f32 / scale, (y - origin.y) as f32 / scale))
        })
        .flatten()
}

#[cfg(target_os = "windows")]
fn screen_cursor() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes a POINT to the valid pointer for the duration of this call.
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(target_os = "linux")]
fn screen_cursor() -> Option<(i32, i32)> {
    use std::cell::OnceCell;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    // Winit 0.30 only delivers these file events on X11, not native Wayland.
    thread_local! {
        static X11: OnceCell<Option<(RustConnection, u32)>> = const { OnceCell::new() };
    }
    X11.with(|slot| {
        let (connection, root) = slot
            .get_or_init(|| {
                let (connection, screen) = x11rb::connect(None).ok()?;
                let root = connection.setup().roots.get(screen)?.root;
                Some((connection, root))
            })
            .as_ref()?;
        let pointer = connection.query_pointer(*root).ok()?.reply().ok()?;
        pointer
            .same_screen
            .then_some((i32::from(pointer.root_x), i32::from(pointer.root_y)))
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn screen_cursor() -> Option<(i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
