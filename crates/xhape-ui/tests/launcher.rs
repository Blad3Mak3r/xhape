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
    assert_eq!(launcher.get_rows().row_count(), 4);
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
