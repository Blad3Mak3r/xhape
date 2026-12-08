//! The words the editor's glue asks of `ui/words.slint`, on the testing backend (no display).

use slint::ComponentHandle;
use xhape_ui::editor::{self, Label, MenuState};
use xhape_ui::{EditorWindow, Words};

#[test]
fn every_word_the_menus_use_should_have_its_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    let words = window.global::<Words>();
    let menus = editor::menus(&MenuState {
        timelines: vec![("Main".into(), true)],
        ..MenuState::default()
    });
    let mut keys: Vec<&str> = Vec::new();
    for menu in &menus {
        keys.push(menu.title);
        for row in &menu.rows {
            for row in std::iter::once(row).chain(&row.sub) {
                if let Label::Key(key) = row.label
                    && !key.is_empty()
                {
                    keys.push(key);
                }
            }
        }
    }
    for key in [
        "transport.state.stopped",
        "frameRate.fps2997Drop",
        "output.clock",
        "output.state.fast",
        "setup.unassigned",
        "setup.title",
        "project.untitled",
        "view.lockedPlaying",
        "live.lock.blocked",
    ] {
        keys.push(key);
    }
    assert!(keys.len() > 80);
    for key in keys {
        let text = words.invoke_label(key.into());
        assert!(
            !text.is_empty() && text != key,
            "{key} has no text in ui/words.slint"
        );
    }
    assert_eq!(
        words.invoke_label1("output.count".into(), "3".into()),
        "3 outputs"
    );
}
