//! The windows build and show with no display.

use slint::ComponentHandle;
use xhape_ui::{AdvancedOutputWindow, EditorWindow, GraphWindow, LauncherWindow, WelcomeWindow};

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
