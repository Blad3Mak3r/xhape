//! The widget gallery draws with the software renderer and no display: the screenshots of the kit.
//! They go to `XHAPE_GALLERY_DIR` (default `target/gallery`) as `u4-gallery.png` and `u4-gallery-compact.png`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_ui::{WidgetGallery, apply_widgets};

thread_local! {
    static LAST: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// A platform whose windows are software-rendered into memory.
struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        LAST.with(|last| *last.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
}

/// The gallery drawn at its own size, as RGB pixels.
fn render(compact: bool) -> (u32, u32, Vec<Rgb8Pixel>) {
    let gallery = WidgetGallery::new().unwrap();
    apply_widgets!(gallery);
    gallery.set_compact(compact);
    gallery.show().unwrap();
    let window = LAST.with(|last| last.borrow().clone()).unwrap();
    // The size `WidgetGallery` declares.
    let size = PhysicalSize::new(1700, 900);
    window.set_size(size);
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
    let drawn = window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, size.width as usize);
    });
    assert!(drawn, "the window had something to draw");
    (size.width, size.height, pixels)
}

fn save(name: &str, (width, height, pixels): &(u32, u32, Vec<Rgb8Pixel>)) {
    let dir = std::env::var_os("XHAPE_GALLERY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/gallery"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), *width, *height);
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
fn the_gallery_should_draw_in_both_densities() {
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let normal = render(false);
    let compact = render(true);
    save("u4-gallery.png", &normal);
    save("u4-gallery-compact.png", &compact);

    // Not blank, and the density changes what is drawn (the bars and buttons are shorter).
    let panel = normal.2[0];
    assert!(
        normal
            .2
            .iter()
            .any(|p| (p.r, p.g, p.b) != (panel.r, panel.g, panel.b))
    );
    assert!(
        normal.2 != compact.2,
        "the compact density draws differently"
    );
}
