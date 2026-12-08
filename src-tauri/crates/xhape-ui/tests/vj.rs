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

fn shoot(width: u32, height: u32, name: &str) {
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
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
    window.set_composition_title(with("vj.monitor.title", &plain("vj.composition")).into());
    window.set_preview_title(with("vj.monitor.title", &plain("vj.preview")).into());
    window.set_composition_caption(plain("vj.composition").into());
    window.set_preview_caption(plain("vj.preview").into());
    window
        .global::<VjData>()
        .set_message(with("status.opened", &state.project.name).into());
    let mut view = VjView::default();
    view.attach(&window);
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
    let rows: Vec<_> = data.get_layers().iter().collect();
    assert_eq!(rows.iter().filter(|row| row.group_row).count(), 1);
    assert_eq!(rows.iter().filter(|row| row.in_group).count(), 2);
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
    assert_eq!(window.global::<VjData>().get_layers().row_count(), 2);
    shoot(1920, 1080, "v1-group-folded.png");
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
    let rows = data.get_layers().row_count();
    assert_eq!(data.get_cells().row_count(), rows * columns);
    let clips: Vec<String> = project
        .vj
        .layers
        .iter()
        .flat_map(|layer| layer.clips.iter().map(|clip| clip.id.clone()))
        .collect();
    let filled = data
        .get_cells()
        .iter()
        .filter(|c| !c.clip.is_empty())
        .count();
    assert_eq!(filled, clips.len(), "a cell for each clip, in its column");
    let Some(first) = clips.first() else { return };
    let play = app.vj_launch(first).unwrap();
    let library = Library::default();
    let selection = Selection::clip(clips.last().unwrap());
    let inputs = Inputs {
        library: Some(&library),
        selection: Some(&selection),
        ..Inputs::default()
    };
    view.draw(window, project, &play, &inputs, say);
    let cells: Vec<_> = data.get_cells().iter().collect();
    let lit = cells.iter().filter(|c| c.live).count();
    assert_eq!(lit, 1, "the launched clip is on air");
    assert_eq!(cells.iter().filter(|c| c.selected).count(), 1);
    shoot(1920, 1080, "v2-grid.png");
    shoot(1366, 768, "v2-grid-compact.png");

    // Nothing changed the next frame: no cell is written.
    let before = data.get_cells();
    view.draw(window, project, &play, &inputs, say);
    assert!(
        before
            .iter()
            .zip(data.get_cells().iter())
            .all(|(a, b)| a.live == b.live)
    );
    app.vj_stop(None).unwrap();
}
