//! The timeline of the cue editor drawn with the software renderer and no display: a real show opened through
//! `xhape_app`, its lanes and media worked out by `xhape_ui::timeline`. The shots go to `XHAPE_GALLERY_DIR`
//! (default `target/gallery`) as `c2-*.png`. The show comes from `XHAPE_SHOW` and the test is skipped without it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_app::{App, Paths};
use xhape_ui::timeline::{TimelineView, media_of};
use xhape_ui::{EditorWindow, TimelineData, Words};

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

fn shoot(window: &EditorWindow, width: u32, height: u32, name: &str) {
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    let drawn = surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    // Nothing changed since the last shot of this name: it stays as it was.
    if !drawn {
        return;
    }
    let _ = window;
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
fn the_timeline_of_a_show_should_draw() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-timeline-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let media = media_of(&app, &state.project);

    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    window.set_show_name(state.project.name.as_str().into());
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media);
    view.load(&window, &state.project, &state.active, &say);
    window
        .global::<TimelineData>()
        .set_message(say("status.analysed").into());
    view.bar(&window, &state.project, &state.active, false, &say);
    // The first look, at the size of the React reference shot.
    shoot(&window, 1366, 768, "c2-timeline-100.png");
    let data = window.global::<TimelineData>();
    let (w, h) = (f64::from(data.get_view_w()), f64::from(data.get_view_h()));
    assert!(
        w > 400.0 && h > 100.0,
        "the clip area was laid out: {w} x {h}"
    );
    view.resize(&window, w, h);
    shoot(&window, 1366, 768, "c2-timeline-100.png");
    view.fit(&window);
    view.playhead(&window, 150, false, 0.0);
    shoot(&window, 1366, 768, "c2-timeline-fit.png");
    view.set_ruler_bars(&window, true);
    shoot(&window, 1366, 768, "c2-timeline-bars.png");
}
