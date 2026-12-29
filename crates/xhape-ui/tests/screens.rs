//! The windows of U5 draw with the software renderer and no display: the screenshots of the launcher, the
//! welcome window, About, the update prompt and the unsaved-changes and recovery dialogs, with made-up data.
//! They go to `XHAPE_GALLERY_DIR` (default `target/gallery`) as `u5-*.png`; the data exists only here.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, VecModel};
use xhape_app::preferences::Locale;
use xhape_engine::output::{LtcInfo, MtcInfo, OutputInfo, Position};
use xhape_engine::transport::TransportState;
use xhape_project::keymap::{self, Overrides};
use xhape_project::{AudioOutput, LtcOutput, MtcOutput, OutputConfig};
use xhape_ui::editor::{self, Keys, LampInput, MenuState, Presence, Presences};
use xhape_ui::{
    AboutState, CrashKind, EditorWindow, LauncherWindow, RecentRow, RecoveryRow, StartupRow,
    StartupState, TemplateRow, UpdateStep, UpdateView, WelcomeWindow, Words, language,
};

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

/// `window` drawn at `width` x `height`, saved as `name`; answers the pixels.
fn shoot<C: ComponentHandle>(window: &C, width: u32, height: u32, name: &str) -> Vec<Rgb8Pixel> {
    window.show().unwrap();
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    let size = PhysicalSize::new(width, height);
    surface.set_size(size);
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    let drawn = surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    assert!(drawn, "{name} had something to draw");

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
    window.hide().unwrap();
    pixels
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn recent(name: &str, path: &str, vj: bool, state: i32, age: (i32, i32)) -> RecentRow {
    RecentRow {
        path: path.into(),
        name: name.into(),
        initials: name
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .to_uppercase()
            .into(),
        vj,
        state,
        rate: 1,
        tracks: 12,
        layers: 4,
        decks: 3,
        clips: 28,
        age_unit: age.0,
        age: age.1,
    }
}

fn recents() -> ModelRc<RecentRow> {
    model(vec![
        recent(
            "Opening night",
            "/shows/opening-night.xhape",
            false,
            0,
            (3, 2),
        ),
        recent("Club visuals", "/shows/club-visuals.xhape", true, 0, (2, 5)),
        recent("Old tour", "/usb/old-tour.xhape", false, 2, (3, 40)),
    ])
}

fn recoveries() -> ModelRc<RecoveryRow> {
    model(vec![
        RecoveryRow {
            id: "a".into(),
            name: "Opening night".into(),
            path: "/shows/opening-night.xhape".into(),
            saved_at: "2026-12-07 21:40".into(),
            readable: true,
        },
        RecoveryRow {
            id: "b".into(),
            name: "".into(),
            path: "".into(),
            saved_at: "2026-12-06 09:12".into(),
            readable: false,
        },
    ])
}

fn startup(state: StartupState, count: i32) -> StartupRow {
    StartupRow {
        state,
        count,
        message: "".into(),
    }
}

fn differ(a: &[Rgb8Pixel], b: &[Rgb8Pixel]) -> bool {
    a.len() != b.len()
        || a.iter()
            .zip(b)
            .any(|(x, y)| (x.r, x.g, x.b) != (y.r, y.g, y.b))
}

#[test]
fn the_windows_of_u5_should_draw() {
    slint::platform::set_platform(Box::new(Headless)).unwrap();

    let launcher = LauncherWindow::new().unwrap();
    launcher.set_rows(model(vec![
        startup(StartupState::Ready, 2),
        startup(StartupState::Running, -1),
        startup(StartupState::Waiting, -1),
        startup(StartupState::Waiting, -1),
        startup(StartupState::Waiting, -1),
    ]));
    let running = shoot(&launcher, 800, 400, "u5-launcher.png");
    launcher.set_finished(true);
    let done = shoot(&launcher, 800, 400, "u5-launcher-done.png");
    assert!(differ(&running, &done), "the line follows the checks");
    launcher.set_update(UpdateView {
        step: UpdateStep::Available,
        version: "9.9.9".into(),
        code: "".into(),
        progress: -1.0,
    });
    // Spanish, the longer of the two languages.
    language::select(Some(Locale::Es));
    let asking = shoot(&launcher, 800, 400, "u5-launcher-update-es.png");
    language::select(None);
    assert!(differ(&done, &asking), "an update found asks what to do");

    let welcome = WelcomeWindow::new().unwrap();
    welcome.set_recents(recents());
    let normal = shoot(&welcome, 1100, 860, "u5-welcome.png");
    let compact = shoot(&welcome, 760, 520, "u5-welcome-compact.png");
    assert!(differ(&normal, &compact));
    shoot(&welcome, 640, 420, "u5-welcome-narrow.png");

    welcome.set_recoveries(recoveries());
    welcome.set_pending_name("Encore.xhape".into());
    welcome.set_templates(model(vec![TemplateRow {
        id: "club".into(),
        name: "Club rig".into(),
        layers: 4,
        columns: 8,
    }]));
    shoot(&welcome, 1100, 860, "u5-welcome-recovery.png");
    welcome.set_asking_discard_id("a".into());
    welcome.set_asking_discard_name("Opening night".into());
    shoot(&welcome, 1100, 860, "u5-recovery-discard.png");
    shoot(&welcome, 760, 520, "u5-recovery-discard-compact.png");
    welcome.set_asking_discard_id("".into());
    welcome.set_asking_delete_path("/shows/club-visuals.xhape".into());
    welcome.set_asking_delete_name("Club visuals".into());
    shoot(&welcome, 1100, 860, "u5-delete-show.png");
    welcome.set_asking_delete_path("".into());
    welcome.set_filter(2);
    shoot(&welcome, 1100, 860, "u5-welcome-vj-filter.png");

    let crashed = WelcomeWindow::new().unwrap();
    crashed.set_recents(recents());
    crashed.set_crash_kind(CrashKind::Ffmpeg);
    crashed.set_crash_part("avcodec-62.dll".into());
    crashed.set_report_path("/home/ana/xhape-diagnostics.zip".into());
    let told = shoot(&crashed, 760, 520, "u5-welcome-crash.png");
    assert!(differ(&compact, &told), "a crash is told");
    language::select(Some(Locale::Es));
    shoot(&crashed, 640, 420, "u5-welcome-crash-es-narrow.png");
    language::select(None);

    let empty = WelcomeWindow::new().unwrap();
    shoot(&empty, 1100, 860, "u5-welcome-empty.png");

    let about_host = EditorWindow::new().unwrap();
    let about = about_host.global::<AboutState>();
    about.set_animate_transitions(false);
    about.set_version("0.7.0".into());
    about.set_visible(true);
    let update = |step, version: &str, code: &str, progress| UpdateView {
        step,
        version: version.into(),
        code: code.into(),
        progress,
    };
    about.set_update(update(UpdateStep::Current, "", "", -1.0));
    shoot(&about_host, 1100, 860, "u5-about.png");
    about.set_update(update(UpdateStep::Available, "0.8.0", "", -1.0));
    shoot(&about_host, 1100, 860, "u5-update-available.png");
    about.set_update(update(UpdateStep::Installing, "0.8.0", "", 0.45));
    shoot(&about_host, 1100, 860, "u5-update-installing.png");
    about.set_update(update(
        UpdateStep::Failed,
        "0.8.0",
        "connection reset",
        -1.0,
    ));
    shoot(&about_host, 1100, 860, "u5-update-failed.png");
    shoot(&about_host, 960, 600, "u5-about-compact.png");
    about.set_update(update(UpdateStep::Current, "", "", -1.0));
    shoot(&about_host, 1100, 860, "u5-about-cue.png");
    let vj_about = xhape_ui::VjWindow::new().unwrap();
    vj_about
        .global::<AboutState>()
        .set_animate_transitions(false);
    vj_about.global::<AboutState>().set_version("0.7.0".into());
    vj_about.global::<AboutState>().set_visible(true);
    shoot(&vj_about, 1280, 800, "u5-about-vj.png");

    let editor = EditorWindow::new().unwrap();
    editor.set_show_name("Opening night".into());
    editor.set_asking_unsaved(true);
    shoot(&editor, 760, 520, "u5-unsaved-compact.png");
    shoot(&editor, 1100, 860, "u5-unsaved.png");

    // C1: the editor frame with the faceplate. The numbers and the devices are made up here.
    let editor = EditorWindow::new().unwrap();
    let say = |key: &str| {
        editor
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let say1 = |key: &str, value: &str| {
        editor
            .global::<Words>()
            .invoke_label1(key.into(), value.into())
            .to_string()
    };
    let output = OutputConfig {
        audio: Some(AudioOutput {
            device_name: "Studio 24c".into(),
            channels: vec![1, 2],
        }),
        ltc: vec![LtcOutput {
            device_name: "Studio 24c".into(),
            channel: 3,
            level: None,
            offset_ms: None,
        }],
        mtc: vec![MtcOutput {
            port_name: "IAC Bus 1".into(),
            port_index: 0,
            offset_ms: None,
        }],
        ..OutputConfig::default()
    };
    let info = OutputInfo {
        device: "Studio 24c".into(),
        sample_rate: 48_000,
        channels: 4,
        ltc: vec![LtcInfo {
            device: "Studio 24c".into(),
            channel: 3,
            ok: true,
        }],
        mtc: vec![MtcInfo {
            port: "IAC Bus 1".into(),
            ok: true,
        }],
        metronome: None,
        operator: None,
        midi_clock: None,
        cues: Vec::new(),
        warnings: Vec::new(),
    };
    let found = Presences {
        audio: Presence::Found,
        ltc: Presence::Found,
        mtc: Presence::Found,
    };
    let keys = Keys::new(&keymap::view(&Overrides::new()));
    let fill = |playing: bool, live: bool, dirty: bool| {
        let (text, state) = if playing {
            ("00:01:23:12", TransportState::Playing)
        } else {
            ("00:00:00:00", TransportState::Stopped)
        };
        let position = Position {
            state,
            frame: 0,
            position_samples: 0,
            device_lost: false,
            ltc_lost: 0,
            mtc_lost: 0,
            metronome_lost: false,
            operator_lost: false,
            clock_unpaced: false,
        };
        let lamps = editor::lamps(
            &LampInput {
                output: &output,
                presence: found,
                info: playing.then_some(&info),
                position: playing.then_some(&position),
            },
            &say,
            &say1,
        );
        let menus = editor::menus(&MenuState {
            playing,
            live,
            timelines: vec![("Timeline".into(), true)],
            ..MenuState::default()
        });
        editor.set_menus(editor::titles(&menus, &keys, &say));
        editor.set_lamps(model(lamps));
        editor.set_show_name("Untitled show".into());
        editor.set_dirty(dirty);
        editor.set_live(live);
        editor.set_view_locked(playing);
        editor.set_view_locked_reason(say("view.lockedPlaying").into());
        editor.set_glyphs(model(editor::glyphs(text)));
        editor.set_timecode(text.into());
        editor.set_mode(editor::mode_of(state));
        editor.set_state_word(say(editor::state_key(state)).into());
        editor.set_rate(say("frameRate.fps25").into());
        editor.set_start_text(say1("readout.start", "00:00:00:00").into());
    };
    fill(false, false, false);
    shoot(&editor, 1280, 800, "c1-editor-empty.png");
    shoot(&editor, 1366, 768, "c1-editor-compact.png");
    fill(true, false, true);
    shoot(&editor, 1280, 800, "c1-editor-playing.png");
    fill(false, true, false);
    shoot(&editor, 1280, 800, "c1-editor-live.png");
}
