//! The windows build and show with no display.

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle, Model};
use xhape_app::preferences::Locale;
use xhape_ui::{
    AdvancedOutputWindow, EditorWindow, GraphWindow, LauncherWindow, WelcomeWindow, language,
};

#[test]
fn windows_should_build_and_show_on_the_testing_backend() {
    i_slint_backend_testing::init_no_event_loop();

    let launcher = LauncherWindow::new().unwrap();
    assert_eq!(launcher.get_rows().row_count(), 5);
    assert!(!launcher.get_finished());
    launcher.show().unwrap();

    WelcomeWindow::new().unwrap().show().unwrap();
    EditorWindow::new().unwrap().show().unwrap();
    GraphWindow::new().unwrap().show().unwrap();
    AdvancedOutputWindow::new().unwrap().show().unwrap();
}

/// How many elements of the window show `text`.
fn shown(window: &EditorWindow, text: &str) -> usize {
    ElementHandle::find_by_accessible_label(window, text).count()
}

#[test]
fn the_language_should_follow_the_selected_catalogue() {
    i_slint_backend_testing::init_no_event_loop();
    let editor = EditorWindow::new().unwrap();
    editor.show().unwrap();
    assert_eq!(shown(&editor, "About Xhape"), 1);

    language::select(Some(Locale::Es));
    assert_eq!(shown(&editor, "Acerca de Xhape"), 1);

    language::select(None);
    assert_eq!(shown(&editor, "About Xhape"), 1);
}

#[test]
fn a_short_window_should_take_the_compact_density() {
    use xhape_ui::Theme;
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    welcome.show().unwrap();
    let theme = welcome.global::<Theme>();

    welcome
        .window()
        .set_size(slint::LogicalSize::new(1200.0, 900.0));
    slint::platform::update_timers_and_animations();
    assert!(!theme.get_compact());
    assert_eq!(theme.get_statusbar_h(), 34.0);

    welcome
        .window()
        .set_size(slint::LogicalSize::new(1366.0, 768.0));
    slint::platform::update_timers_and_animations();
    assert!(theme.get_compact());
    assert_eq!(theme.get_statusbar_h(), 28.0);
}

// The About is part of the existing editor window and is available only in CUE and VJ.
#[test]
fn about_should_open_and_close_in_each_editor() {
    use std::{cell::Cell, rc::Rc, time::Duration};
    use xhape_ui::{AboutState, VjWindow};
    i_slint_backend_testing::init_no_event_loop();
    macro_rules! exercise {
        ($window:expr) => {{
            let window = $window;
            window.show().unwrap();
            let about = window.global::<AboutState>();
            about.set_animate_transitions(false);
            assert!(!about.get_visible());
            let checked = Rc::new(Cell::new(false));
            let called = checked.clone();
            about.on_check_update(move || called.set(true));
            about.set_visible(true);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
            ElementHandle::find_by_accessible_label(&window, "Check for updates")
                .next()
                .expect("About update action is inside its host")
                .invoke_accessible_default_action();
            assert!(checked.get());
            about.set_visible(false);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
            assert!(!about.get_visible());
            assert_eq!(
                ElementHandle::find_by_accessible_label(&window, "Check for updates").count(),
                0
            );
            window.hide().unwrap();
        }};
    }
    exercise!(EditorWindow::new().unwrap());
    exercise!(VjWindow::new().unwrap());
}

#[test]
fn welcome_should_not_offer_about() {
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    welcome.show().unwrap();
    assert_eq!(
        ElementHandle::find_by_accessible_label(&welcome, "About Xhape").count(),
        0
    );
    assert_eq!(
        ElementHandle::find_by_accessible_label(&welcome, "Check for updates").count(),
        0
    );
}

#[test]
fn an_update_found_should_ask_in_the_launcher() {
    use std::{cell::Cell, rc::Rc};
    use xhape_ui::{UpdateStep, UpdateView};
    i_slint_backend_testing::init_no_event_loop();
    let launcher = LauncherWindow::new().unwrap();
    launcher.show().unwrap();
    let count = |text: &str| ElementHandle::find_by_accessible_label(&launcher, text).count();
    // A button is found twice: itself and the text it holds.
    let keys = || (count("Update") > 0, count("Continue") > 0);
    let press = |text: &str| {
        ElementHandle::find_by_accessible_label(&launcher, text)
            .next()
            .expect(text)
            .invoke_accessible_default_action();
    };
    let step = |step| {
        launcher.set_update(UpdateView {
            step,
            version: "9.9.9".into(),
            code: Default::default(),
            progress: -1.0,
        });
    };
    let (updated, continued) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let called = updated.clone();
    launcher.on_install_update(move || called.set(called.get() + 1));
    let called = continued.clone();
    launcher.on_continue(move || called.set(called.get() + 1));
    launcher.set_opening("Tour".into());
    assert_eq!(keys(), (false, false));

    step(UpdateStep::Checking);
    assert_eq!(count("Checking for updates…"), 1);
    assert_eq!(keys(), (false, false));

    step(UpdateStep::Available);
    assert_eq!(count("Version 9.9.9 is available."), 1);
    press("Update");
    press("Continue");
    assert_eq!((updated.get(), continued.get()), (1, 1));

    step(UpdateStep::Installing);
    assert_eq!(keys(), (false, false));

    // A failed install still lets the show open.
    step(UpdateStep::Failed);
    assert_eq!(keys(), (false, true));

    step(UpdateStep::Idle);
    assert_eq!(count("Opening “Tour”"), 1);
}

#[test]
fn the_recent_shows_should_filter_by_kind_and_leave_the_list_from_their_menu() {
    use std::{cell::RefCell, path::PathBuf, rc::Rc};
    use xhape_app::recents::RecentShow;
    use xhape_project::{FrameRate, ProjectMeta, ProjectMode};
    i_slint_backend_testing::init_no_event_loop();
    let show = |name: &str, mode: Option<ProjectMode>| RecentShow {
        path: PathBuf::from(format!("/{name}.xhape")),
        opened_at: 0,
        exists: mode.is_some(),
        meta: mode.map(|mode| ProjectMeta {
            name: name.into(),
            frame_rate: FrameRate::Fps25,
            track_count: 1,
            mode,
            layer_count: 1,
            deck_count: 1,
            clip_count: 1,
        }),
    };
    let (cue, vj, gone) = (
        show("Cue one", Some(ProjectMode::Timeline)),
        show("Grid one", Some(ProjectMode::Vj)),
        show("Gone", None),
    );
    let welcome = WelcomeWindow::new().unwrap();
    xhape_ui::apply_menu_nav!(welcome);
    welcome.show().unwrap();
    let find = |text: &str| ElementHandle::find_by_accessible_label(&welcome, text).next();
    let listed =
        |name: &str| find(&format!("Open {name}")).is_some_and(|row| row.size().height > 0.0);

    // One kind alone leaves nothing to filter, whatever the filter was.
    welcome.set_filter(1);
    xhape_ui::welcome::set_recents(&welcome, &[vj.clone(), gone.clone()], 0);
    assert!(!welcome.get_mixed() && listed("Grid one") && listed("Gone.xhape"));

    // A file that cannot be read has no kind.
    xhape_ui::welcome::set_recents(&welcome, &[cue, vj, gone], 0);
    assert!(welcome.get_mixed() && listed("Cue one"));
    assert!(!listed("Grid one") && !listed("Gone.xhape"));

    let forgotten = Rc::new(RefCell::new(String::new()));
    let called = forgotten.clone();
    welcome.on_forget(move |path| *called.borrow_mut() = path.into());
    for label in ["Options for Cue one", "Remove from list"] {
        find(label).expect(label).invoke_accessible_default_action();
    }
    assert_eq!(*forgotten.borrow(), "/Cue one.xhape");
}

#[test]
fn a_menu_or_a_dialog_of_a_recent_show_should_give_the_focus_back_to_its_row() {
    use slint::platform::{Key, PointerEventButton, WindowEvent, update_timers_and_animations};
    use std::{cell::Cell, rc::Rc};
    use xhape_ui::RecentRow;
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    xhape_ui::apply_menu_nav!(welcome);
    welcome.set_recents(slint::ModelRc::from([RecentRow {
        path: "/tour.xhape".into(),
        name: "Tour".into(),
        ..Default::default()
    }]));
    welcome.show().unwrap();
    let opened = Rc::new(Cell::new(0));
    let called = opened.clone();
    welcome.on_open_show(move |_| called.set(called.get() + 1));
    let key = |key: Key| {
        let text = slint::SharedString::from(key);
        welcome
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        welcome
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        update_timers_and_animations();
    };
    let row = ElementHandle::find_by_accessible_label(&welcome, "Open Tour")
        .next()
        .unwrap();
    let at = row.absolute_position();
    let position = slint::LogicalPosition::new(at.x + 200.0, at.y + 20.0);
    let button = PointerEventButton::Right;
    let right_click = || {
        for event in [
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            welcome.window().dispatch_event(event);
        }
        update_timers_and_animations();
    };

    // Return goes to the menu while it is open, and to the row once Escape closes it.
    right_click();
    key(Key::Return);
    assert_eq!(opened.get(), 0);
    key(Key::Escape);
    key(Key::Return);
    assert_eq!(opened.get(), 1);

    right_click();
    key(Key::End);
    key(Key::Return);
    assert_eq!(welcome.get_asking_delete_path(), "/tour.xhape");
    key(Key::Escape);
    assert_eq!(welcome.get_asking_delete_path(), "");
    key(Key::Return);
    assert_eq!(opened.get(), 2);
}

/// The contrast of two colours, as WCAG measures it.
fn contrast(a: slint::Color, b: slint::Color) -> f32 {
    let luminance = |colour: slint::Color| {
        let linear = |channel: u8| {
            let c = f32::from(channel) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(colour.red())
            + 0.7152 * linear(colour.green())
            + 0.0722 * linear(colour.blue())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_faintest_ink_should_be_readable_as_small_text() {
    use xhape_ui::Theme;
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    let theme = welcome.global::<Theme>();
    for (name, ground) in [
        ("panel", theme.get_panel()),
        ("panel-hi", theme.get_panel_hi()),
        ("panel-lo", theme.get_panel_lo()),
        ("screen", theme.get_screen()),
        ("live-bar", theme.get_live_bar()),
        ("vj-panel", theme.get_vj_panel()),
        ("vj-head", theme.get_vj_head()),
        ("vj-row", theme.get_vj_row()),
        ("vj-global", theme.get_vj_global()),
        ("vj-group", theme.get_vj_group()),
        ("vj-ctl", theme.get_vj_ctl()),
        ("vj-ctl-hi", theme.get_vj_ctl_hi()),
    ] {
        let ratio = contrast(theme.get_ink_faint(), ground);
        assert!(ratio >= 4.5, "ink-faint on {name} is {ratio:.2}");
    }
}

#[test]
fn a_window_should_follow_the_reduced_motion_of_the_system() {
    use i_slint_backend_testing::set_motion_preference;
    use i_slint_core::MotionPreference;
    use xhape_ui::Theme;
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    xhape_ui::apply_theme!(welcome);
    let theme = welcome.global::<Theme>();
    assert!(!theme.invoke_reduced_motion());
    set_motion_preference(MotionPreference::Reduced);
    assert!(theme.invoke_reduced_motion());
    set_motion_preference(MotionPreference::NoPreference);
    assert!(!theme.invoke_reduced_motion());
}
