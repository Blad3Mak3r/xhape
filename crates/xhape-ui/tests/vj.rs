//! The VJ screen drawn with the software renderer and no display: a real show opened through `xhape_app`, its
//! layers, decks and clock as the backend derives them, shown by `xhape_ui::vj`. The shots go to
//! `XHAPE_GALLERY_DIR` (default `target/gallery`) as `v1-*.png`. The show comes from `XHAPE_SHOW` and the test is
//! skipped without it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::Model;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_app::video::RecordState;
use xhape_app::vj::GridState;
use xhape_app::vj::hardware::VjHardwareStats;
use xhape_app::vj_view::grid::{self, Toggle};
use xhape_app::vj_view::inspector::Tab;
use xhape_app::{App, Paths};
use xhape_ui::editor::{self, Keys, VjMenuState};
use xhape_ui::live::Say;
use xhape_ui::vj::{Inputs, VjView};
use xhape_ui::{VjData, VjWindow, Words};

thread_local! {
    static LAST: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        LAST.with(|last| *last.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
}

/// What the dock draws in a shot: the window, the tab of the inspector and its rows.
type Shown = (
    slint::Weak<VjWindow>,
    Tab,
    slint::ModelRc<xhape_ui::VjParam>,
);

thread_local! {
    static DOCK: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Makes the dock of the default layout what the next shots show, with the inspector on `tab`.
fn dock_on(window: &VjWindow, tab: Tab, rows: slint::ModelRc<xhape_ui::VjParam>) {
    DOCK.with(|dock| *dock.borrow_mut() = Some((window.as_weak(), tab, rows)));
}

/// Writes the leaves, the splitters and the monitors of the default layout for a window of `width` by `height`.
fn fill_dock(
    window: &VjWindow,
    width: f32,
    height: f32,
    tab: Tab,
    rows: slint::ModelRc<xhape_ui::VjParam>,
) {
    use slint::{ModelRc, VecModel};
    use xhape_app::vj_view::layout::{self, Body, Panel, Plan};
    use xhape_project::vj_layout::Store;
    use xhape_ui::{DockData, DockLeaf, DockSash, DockTabItem, MonitorView};
    let words = window.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let state = Store::default().state();
    // The bars above and under the dock.
    let plan = Plan::of(&state, width, height - 72.0);
    let mut monitors = Vec::new();
    let mut leaves = Vec::new();
    for leaf in &plan.leaves {
        let mut row = DockLeaf {
            x: leaf.rect.x,
            y: leaf.rect.y,
            width: leaf.rect.w,
            height: leaf.rect.h,
            tabs: ModelRc::default(),
            kind: 0,
            tab: 0,
            rows: ModelRc::default(),
            first: 0,
            monitor: 0,
        };
        if let Body::Group { panels, active } = &leaf.body {
            let shown = match Panel::of(&panels[*active], &state.current) {
                Some(Panel::Inspector(_)) => {
                    row.kind = 1;
                    row.tab = tab.index();
                    row.rows = rows.clone();
                    layout::inspector_id(tab)
                }
                Some(Panel::Library(shown)) => {
                    row.kind = 2;
                    row.tab = shown.index();
                    panels[*active].as_str()
                }
                _ => {
                    row.kind = 3;
                    row.monitor = monitors.len() as i32;
                    monitors.push(MonitorView {
                        id: panels[*active].as_str().into(),
                        picture: Default::default(),
                        fps: "".into(),
                        pill: "".into(),
                        caption: plain("vj.composition").into(),
                        empty: "".into(),
                    });
                    panels[*active].as_str()
                }
            };
            let titled = |id: &str| match Panel::of(id, &state.current) {
                Some(Panel::Monitor(_)) => words
                    .invoke_label1("vj.monitor.title".into(), plain("vj.composition").into())
                    .to_string(),
                _ => plain(layout::title_key(id)),
            };
            row.tabs = ModelRc::new(VecModel::from(
                panels
                    .iter()
                    .map(|id| DockTabItem {
                        panel: id.as_str().into(),
                        title: titled(id).into(),
                        on: id == shown,
                    })
                    .collect::<Vec<_>>(),
            ));
        }
        leaves.push(row);
    }
    let data = window.global::<DockData>();
    data.set_leaves(ModelRc::new(VecModel::from(leaves)));
    data.set_monitors(ModelRc::new(VecModel::from(monitors)));
    data.set_sashes(ModelRc::new(VecModel::from(
        plan.sashes
            .iter()
            .map(|sash| DockSash {
                x: sash.rect.x,
                y: sash.rect.y,
                width: sash.rect.w,
                height: sash.rect.h,
                row: sash.row,
            })
            .collect::<Vec<_>>(),
    )));
}

fn shoot(width: u32, height: u32, name: &str) {
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
    DOCK.with(|dock| {
        if let Some((window, tab, rows)) = dock.borrow().as_ref()
            && let Some(window) = window.upgrade()
        {
            fill_dock(&window, width as f32, height as f32, *tab, rows.clone());
        }
    });
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    let dir = std::env::var_os("XHAPE_GALLERY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/gallery"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}

// Exercise the real menubar popup with pointer events, not just its menu-navigation helper.
#[test]
fn cascading_menus_should_keep_the_menubar_reachable() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, ModelRc, VecModel};
    use std::cell::Cell;
    use xhape_ui::{MenuEntry, MenuKind, MenuLeaf, MenuTitle};

    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let window = VjWindow::new().unwrap();
    xhape_ui::apply_menu_nav!(window);
    window.set_menus(ModelRc::new(VecModel::from(vec![
        MenuTitle {
            title: "Test first".into(),
            entries: ModelRc::new(VecModel::from(vec![MenuEntry {
                label: "Cascade".into(),
                kind: MenuKind::Submenu,
                sub: ModelRc::new(VecModel::from(vec![MenuLeaf {
                    label: "Child action".into(),
                    kind: MenuKind::Item,
                    ..Default::default()
                }])),
                ..Default::default()
            }])),
        },
        MenuTitle {
            title: "Test second".into(),
            entries: ModelRc::new(VecModel::from(vec![MenuEntry {
                label: "Other action".into(),
                kind: MenuKind::Item,
                ..Default::default()
            }])),
        },
    ])));
    window.show().unwrap();
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(1280, 800));
    let activated = Rc::new(Cell::new(None));
    let seen = activated.clone();
    window.on_menu_activated(move |menu, row, sub| seen.set(Some((menu, row, sub))));
    let title = |label| {
        let handle = ElementHandle::find_by_accessible_label(&window, label)
            .next()
            .expect("the title is visible");
        (handle.absolute_position(), handle.size())
    };
    let (a, a_size) = title("Test first");
    let (b, b_size) = title("Test second");
    let move_to = |position| {
        surface.dispatch_event(WindowEvent::PointerMoved { position });
    };
    let click = |position| {
        move_to(position);
        surface.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        surface.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let first = LogicalPosition::new(a.x + a_size.width / 2.0, a.y + a_size.height / 2.0);
    let second = LogicalPosition::new(b.x + b_size.width / 2.0, b.y + b_size.height / 2.0);
    let cascade = LogicalPosition::new(a.x + 50.0, a.y + a_size.height + 16.0);
    let child = LogicalPosition::new(a.x + 340.0, cascade.y);
    let other = LogicalPosition::new(b.x + 50.0, b.y + b_size.height + 16.0);

    click(first);
    move_to(cascade);
    click(child);
    assert_eq!(activated.take(), Some((0, 0, 0)), "submenu action");

    click(first);
    move_to(cascade);
    move_to(child);
    move_to(second);
    click(other);
    assert_eq!(
        activated.take(),
        Some((1, 0, -1)),
        "hover can switch titles even while a submenu was open"
    );

    click(first);
    move_to(cascade);
    click(LogicalPosition::new(1000.0, 600.0));
    click(second);
    click(other);
    assert_eq!(
        activated.take(),
        Some((1, 0, -1)),
        "outside click dismisses the entire cascade"
    );
}

// Exercise the actual grid without a project, video decoder or GPU.
fn interaction_grid() -> (VjWindow, Rc<MinimalSoftwareWindow>) {
    use slint::{Image, ModelRc, SharedPixelBuffer, VecModel};
    use xhape_ui::{DockData, DockLeaf, VjCell, VjColumn, VjLayer, VjRow};

    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let window = VjWindow::new().unwrap();
    window.show().unwrap();
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    let (width, height) = (1280u32, 800u32);
    surface.set_size(PhysicalSize::new(width, height));
    window
        .global::<DockData>()
        .set_leaves(ModelRc::new(VecModel::from(vec![DockLeaf {
            width: 1100.0,
            height: 650.0,
            ..Default::default()
        }])));
    let data = window.global::<VjData>();
    data.set_columns(ModelRc::new(VecModel::from(
        (0..3)
            .map(|number| VjColumn {
                id: number.to_string().into(),
                number: number + 1,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let picture = |value| {
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(16, 9);
        pixels.make_mut_slice().fill(Rgb8Pixel {
            r: value,
            g: value,
            b: value,
        });
        Image::from_rgb8(pixels)
    };
    let clip = |name: &str, value| VjCell {
        clip: name.into(),
        name: name.into(),
        image: picture(value),
        progress: -1.0,
        ..Default::default()
    };
    let cells = ModelRc::new(VecModel::from(vec![
        clip("Dark clip", 0),
        clip("Light clip", 255),
        VjCell {
            name: "Empty slot".into(),
            progress: -1.0,
            ..Default::default()
        },
    ]));
    let layer = VjLayer {
        id: "layer".into(),
        name: "Hover test layer".into(),
        ..Default::default()
    };
    data.set_rows(ModelRc::new(VecModel::from(vec![VjRow {
        layer: ModelRc::new(VecModel::from(vec![layer])),
        cells,
        ..Default::default()
    }])));

    (window, surface)
}

/// Layers with no clip in any of their cells.
fn empty_layers(layers: usize, columns: usize) -> slint::ModelRc<xhape_ui::VjRow> {
    use slint::{ModelRc, VecModel};
    use xhape_ui::{VjCell, VjLayer, VjRow};

    let rows: Vec<_> = (0..layers)
        .map(|_| VjRow {
            layer: ModelRc::new(VecModel::from(vec![VjLayer::default()])),
            cells: ModelRc::new(VecModel::from(vec![VjCell::default(); columns])),
            ..Default::default()
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// What the header of each row shows, top first.
fn headers(data: &VjData<'_>) -> Vec<xhape_ui::VjLayer> {
    data.get_rows()
        .iter()
        .map(|row| row.layer.row_data(0).unwrap())
        .collect()
}

/// The cells of every row, top first.
fn grid_cells(data: &VjData<'_>) -> Vec<xhape_ui::VjCell> {
    data.get_rows()
        .iter()
        .flat_map(|row| row.cells.iter().collect::<Vec<_>>())
        .collect()
}

#[test]
fn grid_reserves_space_only_for_overflowing_axes() {
    use slint::{ModelRc, VecModel};
    use xhape_ui::VjColumn;

    let (window, surface) = interaction_grid();
    let data = window.global::<VjData>();
    let mut pixels = vec![Rgb8Pixel::default(); 1280 * 800];
    let mut measure = |columns, layers| {
        data.set_columns(ModelRc::new(VecModel::from(vec![
            VjColumn::default();
            columns
        ])));
        data.set_rows(empty_layers(layers, columns));
        slint::platform::update_timers_and_animations();
        surface.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1280);
        });
        slint::platform::update_timers_and_animations();
        data.get_external_geometry()
    };
    let full = measure(3, 1);
    let horizontal = measure(31, 1);
    let vertical = measure(3, 12);
    let both = measure(31, 12);
    assert_eq!(horizontal.width, full.width);
    assert!(horizontal.height < full.height);
    assert_eq!(vertical.height, full.height);
    assert!(vertical.width < full.width);
    assert_eq!(
        (both.width, both.height),
        (vertical.width, horizontal.height)
    );

    let restored = measure(3, 1);
    assert_eq!((restored.width, restored.height), (full.width, full.height));
}

#[test]
fn dragging_the_grid_scrollbars_moves_only_the_requested_axis() {
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, ModelRc, VecModel};
    use xhape_ui::VjColumn;

    let (window, surface) = interaction_grid();
    let data = window.global::<VjData>();
    data.set_columns(ModelRc::new(VecModel::from(vec![VjColumn::default(); 31])));
    data.set_rows(empty_layers(12, 31));
    let mut pixels = vec![Rgb8Pixel::default(); 1280 * 800];
    slint::platform::update_timers_and_animations();
    surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, 1280);
    });
    slint::platform::update_timers_and_animations();
    let grid = data.get_external_geometry();
    assert!(grid.min_x < 0. && grid.min_y < 0.);
    let drag = |x, y, dx, dy| {
        let button = PointerEventButton::Left;
        let position = LogicalPosition::new(x, y);
        surface.dispatch_event(WindowEvent::PointerMoved { position });
        surface.dispatch_event(WindowEvent::PointerPressed { position, button });
        let position = LogicalPosition::new(x + dx, y + dy);
        surface.dispatch_event(WindowEvent::PointerMoved { position });
        surface.dispatch_event(WindowEvent::PointerReleased { position, button });
        slint::platform::update_timers_and_animations();
    };
    drag(grid.x + 10., grid.y + grid.height + 3.5, 100., 0.);
    let x = data.get_grid_x();
    assert!(x < 0.);
    assert_eq!(data.get_grid_y(), 0.);
    drag(grid.x + grid.width + 3.5, grid.y + 10., 0., 100.);
    assert!(data.get_grid_y() < 0.);
    assert_eq!(data.get_grid_x(), x);
}

#[test]
fn exit_cancels_a_clip_drag_and_the_next_drag_can_drop() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{DataTransfer, LogicalPosition};
    use std::cell::Cell;
    use xhape_ui::LibraryData;

    let (window, surface) = interaction_grid();
    let data = window.global::<VjData>();
    data.on_clip_transfer(|id| {
        let mut transfer = DataTransfer::default();
        transfer.set_plain_text(id);
        transfer
    });
    let library = window.global::<LibraryData>();
    library.on_payload_of(|data| data.plain_text().unwrap());
    let dropped = Rc::new(Cell::new(None));
    let seen = dropped.clone();
    data.on_cell_dropped(move |row, col, edge, _| seen.set(Some((row, col, edge))));
    slint::platform::update_timers_and_animations();
    let strip = |label| {
        let item = ElementHandle::find_by_accessible_label(&window, label)
            .next()
            .unwrap();
        let p = item.absolute_position();
        let size = item.size();
        LogicalPosition::new(p.x + size.width / 2.0, p.y + size.height - 8.0)
    };
    let from = strip("Dark clip");
    let to = strip("Light clip");
    let button = PointerEventButton::Left;
    for cancel in [true, false] {
        surface.dispatch_event(WindowEvent::PointerMoved { position: from });
        surface.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button,
        });
        surface.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new((from.x + to.x) / 2.0, from.y),
        });
        surface.dispatch_event(WindowEvent::PointerMoved { position: to });
        slint::platform::update_timers_and_animations();
        assert!(library.get_dragging());
        if cancel {
            surface.dispatch_event(WindowEvent::PointerExited);
        }
        surface.dispatch_event(WindowEvent::PointerReleased {
            position: to,
            button,
        });
        slint::platform::update_timers_and_animations();
        assert!(!library.get_dragging());
        assert_eq!(dropped.take(), (!cancel).then_some((0, 1, 0)));
    }
}

#[test]
fn occupied_inactive_clips_should_show_an_outline_on_hover() {
    use i_slint_backend_testing::ElementHandle;
    use slint::LogicalPosition;
    use slint::platform::WindowEvent;
    use std::cell::Cell;
    use xhape_ui::Theme;

    let (window, surface) = interaction_grid();
    let data = window.global::<VjData>();
    let (width, height) = (1280u32, 800u32);
    let actions = Rc::new(Cell::new(0));
    let launched = actions.clone();
    data.on_cell_launched(move |_, _| launched.set(launched.get() + 1));
    let selected = actions.clone();
    data.on_cell_selected(move |_, _| selected.set(selected.get() + 1));

    let ink = window.global::<Theme>().get_ink();
    let ink = (ink.red(), ink.green(), ink.blue());
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    let mut sample = |x: u32, y: u32| {
        slint::platform::update_timers_and_animations();
        surface.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width as usize);
        });
        let p = pixels[(y * width + x) as usize];
        (p.r, p.g, p.b)
    };
    let move_to = |x, y| {
        surface.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    };
    let cell_at = |name| {
        let element = ElementHandle::find_by_accessible_label(&window, name)
            .next()
            .expect("the grid cell is visible");
        let p = element.absolute_position();
        let size = element.size();
        (p.x + size.width / 2.0, p.y, size.height)
    };
    let cells = data.get_rows().row_data(0).unwrap().cells;
    for size in 0..3 {
        data.set_clip_size(size);
        move_to(1.0, 1.0);
        slint::platform::update_timers_and_animations();
        for (row, name) in [(0, "Dark clip"), (1, "Light clip")] {
            let (x, y, h) = cell_at(name);
            let edge = (x as u32, y as u32 + 1);
            let before = sample(edge.0, edge.1);
            assert_ne!(before, ink);
            move_to(x, y + 8.0);
            assert_eq!(sample(edge.0, edge.1), ink, "{name}, size {size}");
            move_to(x, y + h - 8.0);
            assert_eq!(sample(edge.0, edge.1), ink, "name strip hover");

            let mut active = cells.row_data(row).unwrap();
            active.live = true;
            cells.set_row_data(row, active);
            assert_ne!(sample(edge.0, edge.1), ink, "active clip while hovered");
            let mut inactive = cells.row_data(row).unwrap();
            inactive.live = false;
            cells.set_row_data(row, inactive);
            assert_eq!(sample(edge.0, edge.1), ink, "inactive again");

            move_to(1.0, 1.0);
            assert_eq!(sample(edge.0, edge.1), before, "pointer left");
        }
        let (x, y, _) = cell_at("Empty slot");
        move_to(x, y + 8.0);
        assert_ne!(sample(x as u32, y as u32 + 1), ink, "empty slot");
    }
    assert_eq!(actions.get(), 0, "hover must not select or launch a clip");
}

#[test]
fn the_vj_screen_of_a_show_should_draw() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-vj-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let mut state = app.project_open(show).unwrap();
    let window = VjWindow::new().unwrap();
    window.show().unwrap();
    window.set_show_name(state.project.name.as_str().into());
    let words = window.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let say = Say {
        plain: &plain,
        with: &with,
    };
    let menus = editor::vj_menus(&VjMenuState::default());
    window.set_menus(editor::titles(&menus, &Keys::default(), &plain));
    window
        .global::<VjData>()
        .set_message(with("status.opened", &state.project.name).into());
    let mut view = VjView::default();
    view.attach(&window);
    dock_on(&window, Tab::Clip, Default::default());
    let play = GridState::default();
    let draw = |view: &mut VjView, project: &xhape_project::Project| {
        view.changed();
        view.draw(&window, project, &play, &Inputs::default(), &say);
    };
    let stats = VjHardwareStats {
        fps: Some(59.9),
        gpu_percent: Some(23.0),
        cpu_percent: Some(41.0),
        ram_used_bytes: Some(9 << 30),
        ram_total_bytes: Some(32 << 30),
        gpu_names: vec!["Test GPU".into()],
    };
    let record = RecordState {
        recording: true,
        elapsed_ms: 83_000,
        dropped: 3,
        path: Some("/tmp/take.mov".into()),
        ..RecordState::default()
    };

    draw(&mut view, &state.project);
    shoot(1920, 1080, "v1-normal.png");
    shoot(1366, 768, "v1-compact.png");
    clip_grid(&app, &window, &mut view, &state.project, &say);
    state = inspectors(&app, &window, state, &say);
    state = library(&app, &window, state, &say);
    draw(&mut view, &state.project);
    preset_dialogs(&window);

    // The top layer folded.
    let top = state.project.vj.layers.last().unwrap().clone();
    state = app
        .vj_edit(
            Some(state.project.clone()),
            grid::toggle(&top, Toggle::Fold),
        )
        .unwrap();
    draw(&mut view, &state.project);
    shoot(1920, 1080, "v1-folded.png");

    // Solo on the second layer, bypass on the third.
    let layers = state.project.vj.layers.clone();
    for (layer, key) in [
        (layers.get(1), Toggle::Solo),
        (layers.get(2), Toggle::Bypass),
    ] {
        if let Some(layer) = layer {
            state = app
                .vj_edit(Some(state.project.clone()), grid::toggle(layer, key))
                .unwrap();
        }
    }
    draw(&mut view, &state.project);
    shoot(1920, 1080, "v1-solo-bypass.png");

    // The two lowest layers in a group, the load readout and a recording on the way.
    let ids: Vec<String> = state
        .project
        .vj
        .layers
        .iter()
        .take(2)
        .map(|layer| layer.id.clone())
        .collect();
    state = app
        .vj_edit(
            Some(state.project.clone()),
            xhape_project::VjOp::GroupLayers { layers: ids },
        )
        .unwrap();
    view.changed();
    view.draw(
        &window,
        &state.project,
        &play,
        &Inputs {
            stats: Some(&stats),
            record: Some(&record),
            ..Inputs::default()
        },
        &say,
    );
    let data = window.global::<VjData>();
    let rows = headers(&data);
    assert_eq!(rows.iter().filter(|row| row.group_row).count(), 1);
    assert_eq!(
        rows.iter()
            .filter(|row| !row.group_row && row.depth == 1)
            .count(),
        2
    );
    assert_eq!(data.get_fps().as_str(), "59.9");
    assert_eq!(data.get_ram().as_str(), "28%");
    assert!(data.get_recording());
    assert_eq!(data.get_rec_time().as_str(), "0:01:23");
    shoot(1920, 1080, "v1-group.png");

    // Folded to its header, the group hides its layers.
    let group = state.project.vj.groups[0].clone();
    state = app
        .vj_edit(
            Some(state.project.clone()),
            xhape_project::VjOp::GroupCollapse {
                group: group.id,
                on: true,
            },
        )
        .unwrap();
    draw(&mut view, &state.project);
    assert_eq!(window.global::<VjData>().get_rows().row_count(), 2);
    shoot(1920, 1080, "v1-group-folded.png");
}

/// A clip goes on playing when another deck is shown, whose grid has no cell for it.
#[test]
fn the_header_keeps_the_picture_of_a_clip_on_another_deck() {
    use xhape_project::vj::{DropAt, DropSource, Generator, Region, Vj, VjOp, apply};

    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let window = VjWindow::new().unwrap();
    let mut project = xhape_project::Project::new("Show", xhape_core::FrameRate::Fps25);
    project.mode = xhape_project::ProjectMode::Vj;
    let mut last = 0;
    let mut id = || {
        last += 1;
        format!("id{last}")
    };
    project.vj = Vj::starting(&mut id);
    let layer = project.vj.layers[0].id.clone();
    let column = project.vj.decks[0].columns[0].id.clone();
    let red = DropSource::Generator {
        generator: Generator::Solid {
            colour: "#ff0000".into(),
        },
    };
    let drop = VjOp::DropClips {
        sources: vec![red],
        layer: layer.clone(),
        at: DropAt::Cell { column },
    };
    apply(&mut project, drop, &mut id).unwrap();
    let play = GridState {
        playing: vec![xhape_app::vj::PlayingClip {
            clip: project.vj.layers[0].clips[0].id.clone(),
            layer,
            seconds: 0.0,
            position: None,
            progress: None,
            remaining: None,
            region: Region {
                start: 0.0,
                end: 1.0,
            },
            cues: Default::default(),
            rate: 1.0,
            pass_seconds: None,
            level: 1.0,
            transition: None,
            stopping: false,
            line: None,
        }],
        ..GridState::default()
    };
    apply(&mut project, VjOp::AddDeck, &mut id).unwrap();
    let deck = project.vj.decks[1].id.clone();
    apply(&mut project, VjOp::SelectDeck { deck }, &mut id).unwrap();

    let say = Say {
        plain: &|key| key.to_owned(),
        with: &|key, _| key.to_owned(),
    };
    let mut view = VjView::default();
    view.attach(&window);
    view.changed();
    view.draw(&window, &project, &play, &Inputs::default(), &say);
    let data = window.global::<VjData>();
    assert!(grid_cells(&data).iter().all(|cell| cell.clip.is_empty()));
    let shown = headers(&data);
    let header = shown.iter().find(|row| row.has_clip).expect("on air");
    let pixels = header.image.to_rgba8().expect("a picture");
    assert_eq!(pixels.as_bytes()[..3], [255, 0, 0]);
    view.draw(&window, &project, &play, &Inputs::default(), &say);
    assert!(shown == headers(&data), "a frame writes no header");

    // A fader that a controller moves is written in its header; the cells, dear to draw, are left as they are. (A
    // picture that is made again is another one.)
    let deck = project.vj.decks[0].id.clone();
    apply(&mut project, VjOp::SelectDeck { deck }, &mut id).unwrap();
    view.moved();
    view.draw(&window, &project, &play, &Inputs::default(), &say);
    let cells = grid_cells(&data);
    assert!(cells.iter().any(|cell| cell.live), "the other deck's cells");
    let (layer, clip) = {
        let layer = &project.vj.layers[0];
        (layer.id.clone(), layer.clips[0].id.clone())
    };
    let opacity = VjOp::LayerOpacity { layer, value: 0.25 };
    apply(&mut project, opacity, &mut id).unwrap();
    view.moved();
    view.draw(&window, &project, &play, &Inputs::default(), &say);
    assert!(headers(&data).iter().any(|row| row.video == 0.25));
    assert!(cells == grid_cells(&data), "a fader writes no cell");
    let green = VjOp::ClipGenerator {
        clip,
        generator: Generator::Solid {
            colour: "#00ff00".into(),
        },
    };
    apply(&mut project, green, &mut id).unwrap();
    view.moved();
    view.draw(&window, &project, &play, &Inputs::default(), &say);
    let now = grid_cells(&data);
    let written: Vec<_> = now.iter().zip(&cells).filter(|(a, b)| a != b).collect();
    assert_eq!(written.len(), 1, "only the cell whose clip moved");
    let pixels = written[0].0.image.to_rgba8().expect("a picture");
    assert_eq!(pixels.as_bytes()[..3], [0, 255, 0]);
    assert!(written[0].0.live, "and it goes on being on air");
}

/// The cells of the clip grid: every row by every column, a launched clip lit with its time, a selected one outlined,
/// a video that is still being read marked as such, and only the cells that changed written.
fn clip_grid(
    app: &App,
    window: &VjWindow,
    view: &mut VjView,
    project: &xhape_project::Project,
    say: &Say<'_>,
) {
    use xhape_app::vj_view::cells::{Library, Selection};
    let data = window.global::<VjData>();
    let columns = data.get_columns().row_count();
    let rows = data.get_rows().row_count();
    assert_eq!(grid_cells(&data).len(), rows * columns);
    let clips: Vec<String> = project
        .vj
        .layers
        .iter()
        .flat_map(|layer| layer.clips.iter().map(|clip| clip.id.clone()))
        .collect();
    let filled = grid_cells(&data)
        .iter()
        .filter(|c| !c.clip.is_empty())
        .count();
    assert_eq!(filled, clips.len(), "a cell for each clip, in its column");
    let Some(first) = clips.first() else { return };
    let grid: Vec<_> = data.get_rows().iter().collect();
    let play = app.vj_launch(first).unwrap();
    let library = Library::default();
    let selection = Selection::clip(clips.last().unwrap());
    let inputs = Inputs {
        library: Some(&library),
        selection: Some(&selection),
        ..Inputs::default()
    };
    view.draw(window, project, &play, &inputs, say);
    let cells = grid_cells(&data);
    let lit = cells.iter().filter(|c| c.live).count();
    assert_eq!(lit, 1, "the launched clip is on air");
    assert_eq!(cells.iter().filter(|c| c.selected).count(), 1);
    assert!(
        grid == data.get_rows().iter().collect::<Vec<_>>(),
        "a launch writes no row, which would draw every cell of it again"
    );
    shoot(1920, 1080, "v2-grid.png");
    shoot(1366, 768, "v2-grid-compact.png");

    // The clip moves on: its cell and the time in its header are written, and nothing else of the row.
    let before = headers(&data);
    let mut later = play.clone();
    for playing in &mut later.playing {
        playing.progress = Some(0.5);
        playing.remaining = Some(7.0);
        playing.transition = Some(0.25);
    }
    view.draw(window, project, &later, &inputs, say);
    let after = headers(&data);
    assert!(before == after, "a frame writes no header");
    let row = after.iter().find(|row| row.playing).unwrap();
    assert_eq!(row.play.row_data(0).unwrap().bar, 0.5);
    assert_eq!(row.progress.row_data(0), Some(0.25));
    app.vj_stop(None).unwrap();
}

/// The panels of the inspector: a generator clip with its settings, an effect added from the select and its
/// settings, a modulation opened, the layer, the composition and the dashboard. Only the rows that differ are written.
fn inspectors(
    app: &App,
    window: &VjWindow,
    mut state: xhape_project::ProjectState,
    say: &Say<'_>,
) -> xhape_project::ProjectState {
    use xhape_app::vj_view::inspector::{Do, Focus};
    use xhape_ui::vj_inspector::InspectorView;
    let mut view = InspectorView::default();
    let clip = state
        .project
        .vj
        .layers
        .iter()
        .flat_map(|layer| {
            layer
                .clips
                .iter()
                .map(move |clip| (layer.id.clone(), clip.clone()))
        })
        .find(|(_, clip)| clip.generator.is_some())
        .or_else(|| {
            state
                .project
                .vj
                .layers
                .iter()
                .flat_map(|layer| {
                    layer
                        .clips
                        .iter()
                        .map(move |clip| (layer.id.clone(), clip.clone()))
                })
                .next()
        })
        .expect("a show with a clip");
    let focus = |clip: &str, layer: &str| (clip.to_owned(), layer.to_owned());
    let (layer, clip) = (clip.0, clip.1);
    let at = focus(&clip.id, &layer);
    let draw = |view: &mut InspectorView, project: &xhape_project::Project, tab: Tab| {
        view.show(tab);
        view.set_visible(&[tab]);
        dock_on(window, tab, view.model(tab));
        view.draw(
            project,
            &Focus {
                clip: Some(&at.0),
                layer: Some(&at.1),
            },
            &Default::default(),
            false,
            say,
        );
    };
    draw(&mut view, &state.project, Tab::Clip);
    assert!(view.model(Tab::Clip).row_count() > 10, "the clip's rows");
    shoot(1920, 1080, "v4-clip.png");
    shoot(1366, 768, "v4-clip-compact.png");
    // An effect from the select, the way a pick of it goes: the backend answers with the project.
    let rows = xhape_app::vj_view::inspector::rows(
        &state.project.vj,
        &state.project.videos,
        &Focus {
            clip: Some(&clip.id),
            layer: Some(&layer),
        },
        &view.state,
    );
    let add = rows.iter().find(|row| row.id.ends_with("/add")).unwrap();
    for kind in ["vj.effect.hue", "vj.effect.kaleidoscope", "vj.effect.tint"] {
        let rows = xhape_app::vj_view::inspector::rows(
            &state.project.vj,
            &state.project.videos,
            &Focus {
                clip: Some(&clip.id),
                layer: Some(&layer),
            },
            &view.state,
        );
        let add = rows
            .iter()
            .find(|row| row.id.ends_with("/add"))
            .unwrap_or(add);
        let xhape_app::vj_view::inspector::Control::Select { options, .. } = &add.control else {
            panic!("a select");
        };
        let at = options
            .iter()
            .position(|o| o.word == xhape_app::vj_view::inspector::Word::key(kind))
            .unwrap();
        state = app
            .vj_edit(Some(state.project.clone()), add.pick(at).unwrap())
            .unwrap();
    }
    view.changed();
    draw(&mut view, &state.project, Tab::Clip);
    let before = view.model(Tab::Clip).row_count();
    shoot(1920, 1080, "v4-clip-effects.png");
    // A modulation started on the first number of the first effect opens its rows under it.
    let effect = state
        .project
        .vj
        .layers
        .iter()
        .flat_map(|l| l.clips.iter())
        .find(|c| c.id == clip.id)
        .unwrap()
        .effects[1]
        .id
        .clone();
    let rows = xhape_app::vj_view::inspector::rows(
        &state.project.vj,
        &state.project.videos,
        &Focus {
            clip: Some(&clip.id),
            layer: Some(&layer),
        },
        &view.state,
    );
    let row = rows
        .iter()
        .find(|row| row.id == format!("{effect}/segments"))
        .expect("the segments of a kaleidoscope");
    let Do::Start(key, op) = row.number(0).unwrap().modulation.as_ref().unwrap().press() else {
        panic!("a modulation starts");
    };
    state = app
        .vj_edit(Some(state.project.clone()), op.clone())
        .unwrap();
    view.state.apply(&Do::Start(key, op));
    view.changed();
    draw(&mut view, &state.project, Tab::Clip);
    assert!(
        view.model(Tab::Clip).row_count() > before,
        "the modulation's rows"
    );
    shoot(1920, 1080, "v4-clip-modulation.png");
    for (tab, name) in [
        (Tab::Layer, "v4-layer.png"),
        (Tab::Composition, "v4-composition.png"),
        (Tab::Dashboard, "v4-dashboard.png"),
    ] {
        view.changed();
        draw(&mut view, &state.project, tab);
        assert!(view.model(tab).row_count() > 0 || tab == Tab::Mappings);
        shoot(1920, 1080, name);
    }
    state
}

/// A picture of one colour, written as a PNG file.
fn write_png(path: &std::path::Path, colour: [u8; 3]) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 64, 36);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = (0..64 * 36).flat_map(|_| colour).collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}

/// The dialogs of the presets, over the screen: the question for a name, the list and the delete that waits.
fn preset_dialogs(window: &VjWindow) {
    use xhape_ui::{PresetRow, PresetsData};
    let data = window.global::<PresetsData>();
    data.set_ask_title("Rename preset".into());
    data.set_ask_confirm("Rename".into());
    data.set_ask_value("Warm".into());
    data.set_asking(true);
    shoot(1920, 1080, "v5b-name.png");
    data.set_asking(false);
    data.set_list_title("Manage presets…".into());
    data.set_list_where("Presets are yours.".into());
    data.set_list_delete("Delete preset".into());
    data.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        PresetRow {
            name: "Warm".into(),
            note: "Tint".into(),
        },
        PresetRow {
            name: "Look".into(),
            note: "2 effects".into(),
        },
    ])));
    data.set_managing(true);
    shoot(1920, 1080, "v5b-list.png");
    data.set_templates(true);
    shoot(1920, 1080, "v5b-templates.png");
    data.set_remove_body("Warm will be deleted from this computer.".into());
    data.set_removing(true);
    shoot(1920, 1080, "v5b-delete.png");
    data.set_removing(false);
    data.set_managing(false);
}

/// The library panel: files imported through the backend, listed with their badge, narrowed by the search and the
/// kind; the generators and the effects; a dragged payload read back as the edit it comes to.
fn library(
    app: &App,
    window: &VjWindow,
    state: xhape_project::ProjectState,
    say: &Say<'_>,
) -> xhape_project::ProjectState {
    use std::collections::{HashMap, HashSet};
    use xhape_app::vj::presets::PresetSource;
    use xhape_app::vj_view::cells::Library;
    use xhape_app::vj_view::library::{self as lib, Dragged, Info, Kind, Tab};
    use xhape_project::{VjOp, vj::EffectTarget};
    use xhape_ui::LibraryData;
    use xhape_ui::vj_library::{LibraryView, MediaInputs};

    let folder = std::env::temp_dir().join("xhape-vj-library-test");
    std::fs::create_dir_all(&folder).unwrap();
    let files: Vec<_> = [
        ("Sunrise", [250, 170, 60]),
        ("Logo", [60, 160, 250]),
        ("Sunset", [220, 60, 90]),
    ]
    .iter()
    .map(|(name, colour)| {
        let path = folder.join(format!("{name}.png"));
        write_png(&path, *colour);
        path
    })
    .collect();
    let notes = folder.join("notes.txt");
    std::fs::write(&notes, "not media").unwrap();
    let mut paths = files.clone();
    paths.push(notes);
    let before = state.project.videos.len();
    let placed = app
        .project_add_vj_media(state.project.clone(), &paths)
        .unwrap();
    assert_eq!(placed.skipped, 1, "a text file is not media");
    assert_eq!(placed.state.project.videos.len(), before + 3);
    let state = placed.state;

    let mut infos = HashMap::new();
    let mut known = Library::default();
    for video in &state.project.videos {
        let probe = app.video_probe(video).unwrap();
        assert!(probe.still);
        infos.insert(video.id.clone(), Info::of(&probe));
        known.ready.insert(video.id.clone());
    }
    let on_air = HashSet::new();
    let media = MediaInputs {
        state: &known,
        infos: &infos,
        on_air: &on_air,
        presets: &[],
    };
    let mut view = LibraryView::default();
    view.attach(window);
    view.word(window, say);
    view.set_width(Tab::Media, 660.0);
    view.set_width(Tab::Generators, 660.0);
    view.set_width(Tab::Effects, 660.0);
    let data = window.global::<LibraryData>();
    let list = |tab: usize| data.get_lists().row_data(tab).unwrap();
    // Every tab that a leaf shows has a list of its own, so none says it is shown elsewhere.
    view.show(&[Tab::Media, Tab::Generators, Tab::Effects]);
    view.draw(window, &state.project, &media, say);
    assert_eq!(list(0).items.row_count(), before + 3);
    assert!(list(1).items.row_count() > 20);
    assert!(list(2).items.row_count() > 10);
    assert_eq!(list(0).empty.as_str(), "");
    view.show(&[Tab::Media]);
    let first = list(0).items.row_data(0).unwrap();
    assert_eq!(first.badge.as_str(), (say.plain)("vj.media.still"));
    shoot(1920, 1080, "v5a-media.png");

    // The search and the kind narrow the list; the words of an empty list say why.
    view.filter.query = "sun".into();
    view.draw(window, &state.project, &media, say);
    assert_eq!(list(0).items.row_count(), 2);
    view.filter.kind = Kind::Video;
    view.draw(window, &state.project, &media, say);
    assert_eq!(list(0).items.row_count(), 0);
    assert_eq!(list(0).empty.as_str(), (say.plain)("vj.media.none"));
    shoot(1920, 1080, "v5a-media-none.png");
    view.filter = Default::default();
    view.draw(window, &state.project, &media, say);
    assert_eq!(list(0).items.row_count(), before + 3);

    // The linked folders: the scratch folder is linked, its pictures listed with a star and a poster, one is made a
    // favourite and the list narrowed to the favourites; a dragged file names its path.
    {
        use xhape_app::vj_view::folders::Source;
        use xhape_project::vj_library::{LibraryKind, LibraryOp};
        let ask = |op: LibraryOp, favorites: bool| {
            app.vj_media_library(op, "", LibraryKind::All, favorites, None, None)
                .unwrap()
        };
        // The library is the computer's: start from none, as an earlier run left favourites in it.
        let _ = std::fs::remove_file(
            std::env::temp_dir().join("xhape-vj-test/data/vj-media-library.json"),
        );
        view.folders.source = Source::Library;
        view.folders.finished(Some(ask(
            LibraryOp::Link {
                paths: vec![folder.clone()],
            },
            false,
        )));
        view.changed();
        view.draw(window, &state.project, &media, say);
        // The head of the linked folder (with the key that unlinks it) and its three pictures.
        assert_eq!(list(0).items.row_count(), 4);
        assert_eq!(list(0).items.row_data(0).unwrap().kind, 6);
        assert_eq!(list(0).items.row_data(0).unwrap().state, 2);
        let tile = list(0).items.row_data(1).unwrap();
        assert_eq!((tile.kind, tile.favorite), (1, 0));
        let path = xhape_app::vj_view::folders::Folders::file(view.entry(Tab::Media, 1))
            .unwrap()
            .to_owned();
        assert_eq!(
            lib::dragged(tile.payload.as_str()),
            Some(Dragged::File(path.clone()))
        );
        let (meta, jpeg) = app.vj_library_poster(&path).unwrap();
        let strip = xhape_ui::timeline::strip_of(&meta, &jpeg).unwrap();
        view.folders.want(&path);
        assert_eq!(view.folders.next_poster().as_deref(), Some(path.as_path()));
        view.folders
            .poster_read(&path, Some(std::sync::Arc::new(strip)));
        view.changed();
        view.draw(window, &state.project, &media, say);
        shoot(1920, 1080, "v5-folders.png");
        // Folding the head of the folder away leaves the head.
        view.folders.toggle_group(&folder);
        view.changed();
        view.draw(window, &state.project, &media, say);
        assert_eq!(list(0).items.row_count(), 1);
        assert_eq!(list(0).items.row_data(0).unwrap().state, 3);
        view.folders.toggle_group(&folder);
        view.changed();
        view.draw(window, &state.project, &media, say);
        let starred = ask(LibraryOp::Favorite { path: path.clone() }, false);
        view.folders.finished(Some(starred));
        view.changed();
        view.draw(window, &state.project, &media, say);
        assert_eq!(list(0).items.row_data(1).unwrap().favorite, 1);
        view.folders.favorites = true;
        view.folders.finished(Some(ask(LibraryOp::List, true)));
        view.changed();
        view.draw(window, &state.project, &media, say);
        assert_eq!(list(0).items.row_count(), 2, "the head and its favourite");
        // Unlinking the folder leaves the empty list that says to link one.
        view.folders.favorites = false;
        view.folders.finished(Some(ask(
            LibraryOp::Unlink {
                path: folder.clone(),
            },
            false,
        )));
        view.changed();
        view.draw(window, &state.project, &media, say);
        assert_eq!(list(0).items.row_count(), 0);
        assert_eq!(list(0).empty.as_str(), (say.plain)("vj.library.empty"));
        shoot(1920, 1080, "v5-folders-empty.png");
        view.folders.source = Source::Project;
        view.changed();
        view.draw(window, &state.project, &media, say);
        assert_eq!(list(0).items.row_count(), before + 3);
    }

    view.show(&[Tab::Generators]);
    view.draw(window, &state.project, &media, say);
    assert!(list(1).items.row_count() > 20);
    shoot(1920, 1080, "v5a-generators.png");
    // The larger copy opens over the dock, with its own title, and closes with the same key.
    data.set_expanded(1);
    view.show(&[Tab::Media, Tab::Generators]);
    view.set_width(Tab::Generators, 800.0);
    view.draw(window, &state.project, &media, say);
    shoot(1920, 1080, "v5a-generators-expanded.png");
    data.set_expanded(-1);
    view.show(&[Tab::Generators]);
    view.show(&[Tab::Effects]);
    view.draw(window, &state.project, &media, say);
    assert!(list(2).content_height > 600.0);
    shoot(1920, 1080, "v5a-effects.png");
    // The presets are keys under their effect, cards of their own, and the list ends in the key that manages them.
    // The scratch folder keeps the presets of the last run.
    for old in app.vj_presets_list().unwrap() {
        app.vj_preset_delete(&old.id).unwrap();
    }
    let layer0 = state.project.vj.layers[0].id.clone();
    let mut with = state.project.clone();
    for kind in ["tint", "blur"] {
        with = app
            .vj_edit(
                Some(with),
                VjOp::AddEffect {
                    target: EffectTarget::Layer(layer0.clone()),
                    kind: kind.into(),
                },
            )
            .unwrap()
            .project;
    }
    let tint = with.vj.layers[0].effects[0].id.clone();
    app.vj_preset_save(&with, &PresetSource::Effect(tint), "Warm")
        .unwrap();
    let presets = app
        .vj_preset_save(
            &with,
            &PresetSource::Stack(EffectTarget::Layer(layer0)),
            "Look",
        )
        .unwrap();
    let rows = list(2).items.row_count();
    let plain = MediaInputs {
        presets: &presets,
        ..MediaInputs {
            state: &known,
            infos: &infos,
            on_air: &on_air,
            presets: &[],
        }
    };
    view.set_width(Tab::Effects, 660.0);
    view.changed();
    view.draw(window, &state.project, &plain, say);
    let items = list(2).items;
    let chips: usize = (0..items.row_count())
        .map(|at| items.row_data(at).unwrap().presets.row_count())
        .sum();
    assert_eq!(chips, 1, "Warm is a key under the tint card");
    let kinds: Vec<_> = (0..items.row_count())
        .map(|at| items.row_data(at).unwrap().kind)
        .collect();
    assert_eq!(
        kinds.iter().filter(|kind| **kind == 3).count(),
        1,
        "the stack Look is a card"
    );
    assert_eq!(kinds.last(), Some(&4), "the list ends in the manage key");
    assert!(items.row_count() >= rows + 2);
    shoot(1920, 1080, "v5b-effects.png");
    view.changed();
    view.draw(window, &state.project, &media, say);
    // A narrower panel puts fewer in a row, so it is taller.
    let wide = list(2).content_height;
    view.set_width(Tab::Effects, 300.0);
    view.draw(window, &state.project, &media, say);
    assert!(list(2).content_height > wide);

    // A file dragged to a cell is a clip there, one step of undo in the backend's answer.
    let asset = state.project.videos.last().unwrap().id.clone();
    let layer = state.project.vj.layers[0].id.clone();
    let column = state.project.vj.decks[0].columns[0].id.clone();
    let op = lib::drop_op(
        &lib::dragged(&lib::payload(&Dragged::Asset(asset.clone()))).unwrap(),
        &layer,
        xhape_project::vj::DropAt::Cell { column },
        None,
    )
    .unwrap();
    let state = app.vj_edit(Some(state.project.clone()), op).unwrap();
    assert!(
        state.project.vj.layers[0]
            .clips
            .iter()
            .any(|clip| clip.asset == asset),
        "the file is on the layer"
    );
    state
}
