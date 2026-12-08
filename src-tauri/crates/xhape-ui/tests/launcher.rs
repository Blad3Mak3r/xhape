//! The windows build and show with no display.

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use xhape_app::preferences::Locale;
use xhape_ui::{
    AdvancedOutputWindow, EditorWindow, GraphWindow, LauncherWindow, WelcomeWindow, language,
};

#[test]
fn windows_should_build_and_show_on_the_testing_backend() {
    i_slint_backend_testing::init_no_event_loop();

    let launcher = LauncherWindow::new().unwrap();
    assert_eq!(launcher.get_step(), -1);
    launcher.set_step(2);
    launcher.show().unwrap();
    assert_eq!(launcher.get_step(), 2);

    WelcomeWindow::new().unwrap().show().unwrap();
    EditorWindow::new().unwrap().show().unwrap();
    GraphWindow::new().unwrap().show().unwrap();
    AdvancedOutputWindow::new().unwrap().show().unwrap();
}

/// How many elements of the window show `text`.
fn shown(window: &WelcomeWindow, text: &str) -> usize {
    ElementHandle::find_by_accessible_label(window, text).count()
}

#[test]
fn the_language_should_follow_the_selected_catalogue() {
    i_slint_backend_testing::init_no_event_loop();
    let welcome = WelcomeWindow::new().unwrap();
    welcome.show().unwrap();
    assert_eq!(shown(&welcome, "Welcome to Xhape"), 1);

    language::select(Some(Locale::Es));
    assert_eq!(shown(&welcome, "Bienvenido a Xhape"), 1);

    language::select(None);
    assert_eq!(shown(&welcome, "Welcome to Xhape"), 1);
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
