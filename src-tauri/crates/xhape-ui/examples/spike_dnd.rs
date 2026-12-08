//! Spikes 4-6, headless: a clip dragged between cells with `DragArea` / `DropArea` inside the window (driven with
//! synthetic pointer events on the software renderer), a field that selects all on focus, accepts on Enter and
//! reverts on Escape, and a sketch (compiled, not run) of how OS file drops reach us through the winit hook.

mod spike_common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::winit_030::winit::event::WindowEvent as WinitEvent;
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::winit::window::{Window as WinitWindow, WindowId};
use slint::winit_030::{CustomApplicationHandler, EventResult};
use slint::{DataTransfer, LogicalPosition, ModelRc, VecModel};

slint::slint! {
    #[edition = "1.19"]
    export { Dnd } from "ui/spike/dnd.slint";
}

/// Spike 6: winit hands the files of an OS drop to `CustomApplicationHandler::window_event` as
/// `DroppedFile`, before Slint sees it (Slint's winit backend does not turn them into a `DropArea` drop in 1.19).
#[allow(dead_code)]
struct FileDrops(std::sync::mpsc::Sender<PathBuf>);

impl CustomApplicationHandler for FileDrops {
    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _winit_window: Option<&WinitWindow>,
        _slint_window: Option<&slint::Window>,
        event: &WinitEvent,
    ) -> EventResult {
        match event {
            // also `HoveredFile` / `HoveredFileCancelled`, to light up a drop target while the file is over
            WinitEvent::DroppedFile(path) => {
                let _ = self.0.send(path.clone());
                slint::invoke_from_event_loop(|| { /* wake the UI: ask the backend to open it */ })
                    .ok();
                EventResult::PreventDefault
            }
            _ => EventResult::Propagate,
        }
    }
}

/// How `main` of the app would install it.
#[allow(dead_code)]
fn install(tx: std::sync::mpsc::Sender<PathBuf>) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .with_winit_custom_application_handler(FileDrops(tx))
        .select()
}

fn main() {
    // The software platform has no native drag, so the drag is armed in the window, as on the winit backend.
    spike_common::init();
    let win = Dnd::new().unwrap();
    win.set_names(ModelRc::new(VecModel::from(
        ["A", "B", "C", "D"].map(slint::SharedString::from).to_vec(),
    )));
    win.on_to_transfer(|i| {
        let mut data = DataTransfer::default();
        data.set_plain_text(i.to_string().into());
        data
    });
    win.on_source_of(|data| {
        data.plain_text()
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(-1)
    });
    let moved: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
    let log = moved.clone();
    win.on_moved(move |from, to| log.borrow_mut().push((from, to)));
    win.show().unwrap();
    let surface = spike_common::headless_window();
    surface.set_size(slint::PhysicalSize::new(400, 140));
    let w = win.window();
    let at = |x: f32, y: f32| LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(30.0, 30.0),
        button: PointerEventButton::Left,
    });
    for step in 1..=10 {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: at(30.0 + step as f32 * 20.0, 30.0),
        });
    }
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(230.0, 30.0),
        button: PointerEventButton::Left,
    });
    println!(
        "drop cell 0 on cell 2 inside the window: moved = {:?}",
        moved.borrow()
    );

    // the field: focus, Escape
    win.invoke_focus_it();
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    println!("after Escape: {}", win.get_field_state());
    win.invoke_focus_it();
    w.dispatch_event(WindowEvent::KeyPressed { text: "9".into() });
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    println!(
        "after typing 9 + Enter (\"accepted 9\" = the text was selected on focus and replaced): {}",
        win.get_field_state()
    );
}
