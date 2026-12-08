//! The Live screen of the cue editor drawn with the software renderer and no display: a real show opened through
//! `xhape_app`, its cues and state as the backend derives them, shown by `xhape_ui::live`. The shots go to
//! `XHAPE_GALLERY_DIR` (default `target/gallery`) as `c5-*.png`. The show comes from `XHAPE_SHOW` and the test is
//! skipped without it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_app::{App, Paths};
use xhape_ui::live::{LiveView, Say};
use xhape_ui::timeline::TimelineView;
use xhape_ui::{EditorWindow, LiveData, Words};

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
fn the_live_screen_of_a_show_should_draw() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-live-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    window.set_live(true);
    window.set_show_name(state.project.name.as_str().into());
    let words = window.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let say = Say {
        plain: &plain,
        with: &with,
    };
    let timeline = TimelineView::default();
    timeline.attach(&window);
    timeline.bar(&window, &state.project, &state.active, false, &plain);
    let mut live = LiveView::default();
    live.attach(&window);
    let (width, height) = (1280, 800);
    let has_setlists = !state.project.setlists.is_empty();

    // Before the cues are read.
    live.set_flags(&window, false, false, has_setlists, &say);
    live.draw(&window, &say);
    shoot(width, height, "c5-loading.png");

    let cues = app.live_cues(&state.project).unwrap();
    assert!(cues.len() > 3, "the show has cues to run: {}", cues.len());
    let first = cues[0].frame;
    let stopped = app
        .live_state(&state.project, first.saturating_sub(1))
        .unwrap();
    live.set_cues(&window, cues.clone(), &say);
    assert!(live.set_state(&window, stopped, &say));
    shoot(width, height, "c5-stopped.png");

    // Playing, between two cues: the standby cue counts down and the running ones show their bars.
    live.set_flags(&window, true, false, has_setlists, &say);
    let mid = cues[cues.len() / 2].frame + 10;
    let playing = app.live_state(&state.project, mid).unwrap();
    assert!(live.set_state(&window, playing, &say));
    shoot(width, height, "c5-playing.png");

    // Searching: the hits list under the box and the first is active.
    let data = window.global::<LiveData>();
    let word = cues[1].name.chars().take(2).collect::<String>();
    data.set_query(word.as_str().into());
    live.typed(&window, &word, &say);
    shoot(width, height, "c5-search.png");
    let (taken, frame) = live.search_key(&window, 2, &say);
    assert!(taken);
    assert!(frame.is_some(), "Enter goes to the first hit");
    assert_eq!(
        data.get_query().as_str(),
        "",
        "going to a cue empties the box"
    );

    // Nothing matches.
    data.set_query("zzzz".into());
    live.typed(&window, "zzzz", &say);
    shoot(width, height, "c5-search-none.png");
    live.search_key(&window, 3, &say);

    // A note on show, and the panic held half-way: the bar fills and letting go empties it.
    let note = cues
        .iter()
        .position(|cue| cue.kind == xhape_engine::cues::CueKind::Note)
        .unwrap();
    let shown = app
        .live_state(&state.project, cues[note].frame + 5)
        .unwrap();
    assert!(!shown.notes.is_empty(), "a note is on show");
    assert!(live.set_state(&window, shown, &say));
    shoot(width, height, "c5-notes.png");
    let at = slint::LogicalPosition::new(1222.0, 159.0);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at });
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });
    slint::platform::update_timers_and_animations();
    std::thread::sleep(std::time::Duration::from_millis(350));
    shoot(width, height, "c5-holding.png");
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });

    // Locked, and a smaller window.
    live.set_flags(&window, true, true, has_setlists, &say);
    shoot(width, height, "c5-locked.png");
    shoot(1366, 768, "c5-locked-small.png");
}
