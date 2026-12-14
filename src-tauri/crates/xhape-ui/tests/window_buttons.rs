//! Window chrome follows the Slint window state, including changes made outside its title bar.

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use slint::platform::update_timers_and_animations;
use xhape_ui::{
    AdvancedOutputWindow, EditorWindow, GraphWindow, PreferencesWindow, VjWindow, WelcomeWindow,
};

fn assert_maximize_button(window: &impl ComponentHandle) {
    window.show().unwrap();
    let shown = |label: &str| {
        ElementHandle::find_by_accessible_label(window, label)
            .next()
            .is_some()
    };
    for maximized in [false, true, false] {
        window.window().set_maximized(maximized);
        update_timers_and_animations();
        assert_eq!(shown("Maximize"), !maximized);
        assert_eq!(shown("Restore"), maximized);
    }
    window.hide().unwrap();
}

#[test]
fn the_window_buttons_follow_the_maximized_state() {
    i_slint_backend_testing::init_no_event_loop();
    assert_maximize_button(&EditorWindow::new().unwrap());
    assert_maximize_button(&VjWindow::new().unwrap());
    assert_maximize_button(&GraphWindow::new().unwrap());
    assert_maximize_button(&WelcomeWindow::new().unwrap());
    assert_maximize_button(&PreferencesWindow::new().unwrap());
    assert_maximize_button(&AdvancedOutputWindow::new().unwrap());
}
