//! The VJ screen drawn with the software renderer and no display: a real show opened through `xhape_app`, its
//! layers, decks and clock as the backend derives them, shown by `xhape_ui::vj`. The shots go to
//! `XHAPE_GALLERY_DIR` (default `target/gallery`) as `v1-*.png`. The show comes from `XHAPE_SHOW` and the test is
//! skipped without it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_app::vj::GridState;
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

    draw(&mut view, &state.project);
    shoot(1920, 1080, "v1-normal.png");
    shoot(1366, 768, "v1-compact.png");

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
}
