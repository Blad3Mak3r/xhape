//! What the widgets of the kit say when they are used, on the testing backend (no display).

use std::cell::Cell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use xhape_ui::WidgetBench;

#[test]
fn widgets_should_report_what_the_user_did() {
    i_slint_backend_testing::init_no_event_loop();
    let bench = WidgetBench::new().unwrap();
    bench.show().unwrap();

    let count = Rc::new(Cell::new(0));
    let seen = Rc::clone(&count);
    bench.on_clicked(move || seen.set(seen.get() + 1));
    let picked = Rc::new(Cell::new(-1));
    let seen = Rc::clone(&picked);
    bench.on_picked(move |index| seen.set(index));
    let views = Rc::new(Cell::new(0));
    let seen = Rc::clone(&views);
    bench.on_view(move |_| seen.set(seen.get() + 1));

    let click = |label: &str, nth: usize| {
        ElementHandle::find_by_accessible_label(&bench, label)
            .nth(nth)
            .unwrap_or_else(|| panic!("{label} is on screen"))
            .invoke_accessible_default_action();
    };

    click("Save", 0);
    assert_eq!(count.get(), 1, "a button says it was clicked");
    click("Locked", 0);
    assert_eq!(count.get(), 1, "a disabled button does not");

    click("Fill", 0);
    assert_eq!(picked.get(), 1, "a segment says which one was picked");
    click("Fit", 0);
    assert_eq!(picked.get(), 1, "the chosen segment is not picked again");

    click("Release", 0);
    assert!(bench.get_checked(), "a checkbox flips");

    click("Live", 0);
    assert_eq!(views.get(), 1, "the view switch changes view");
    click("Live", 1);
    assert_eq!(views.get(), 1, "a locked view switch does not");
}

#[test]
fn fields_should_submit_each_edit_once_and_cancel_on_escape() {
    use slint::platform::{Key, PointerEventButton, WindowEvent, update_timers_and_animations};
    use std::cell::RefCell;

    i_slint_backend_testing::init_no_event_loop();
    let bench = WidgetBench::new().unwrap();
    bench.show().unwrap();
    update_timers_and_animations();

    // Leave the model unchanged to simulate a backend reply arriving after focus moves.
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&edits);
    bench.on_committed(move |s| seen.borrow_mut().push(("text", s.to_string())));
    let seen = Rc::clone(&edits);
    bench.on_typed(move |s| seen.borrow_mut().push(("number", s.to_string())));

    let focus = |name| {
        let field = ElementHandle::find_by_element_type_name(&bench, name)
            .next()
            .unwrap();
        let mut position = field.absolute_position();
        position.x += field.size().width / 2.;
        position.y += field.size().height / 2.;
        let button = PointerEventButton::Left;
        let window = bench.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        update_timers_and_animations();
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        update_timers_and_animations();
    };
    let key = |text: slint::SharedString| {
        let window = bench.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        update_timers_and_animations();
    };

    focus("TextField");
    key("é".into());
    key(Key::Return.into());
    focus("NumberField");
    key("7".into());
    key(Key::Return.into());
    assert_eq!(
        edits.take(),
        [("text", "é".to_owned()), ("number", "7".to_owned())]
    );

    for name in ["TextField", "NumberField"] {
        focus(name);
        key("9".into());
        key(Key::Escape.into());
    }
    assert!(edits.borrow().is_empty());

    focus("TextField");
    key("a".into());
    focus("NumberField");
    key("4".into());
    focus("TextField");
    assert_eq!(
        edits.take(),
        [("text", "a".to_owned()), ("number", "4".to_owned())]
    );
}
