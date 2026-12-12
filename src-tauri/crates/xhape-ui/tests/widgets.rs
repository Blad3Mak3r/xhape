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
