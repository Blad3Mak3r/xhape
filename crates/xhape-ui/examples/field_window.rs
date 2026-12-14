//! U6 native-window regression check. Replay IME events at the winit boundary so CI
//! exercises Slint's composition path without depending on an installed input method.
use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent, update_timers_and_animations};
use slint::winit_030::winit::event::{Ime, WindowEvent as WinitEvent};
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::{WinitWindowAccessor, invoke_from_active_event_loop};
use slint::{ComponentHandle, SharedString};
use xhape_ui::WidgetBench;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    let bench = WidgetBench::new()?;
    let commits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&commits);
    bench.on_committed(move |s| seen.borrow_mut().push(s.to_string()));
    bench.show()?;
    let weak = bench.as_weak();
    // show() may defer native window creation until the event loop starts.
    slint::spawn_local(async move {
        weak.unwrap().window().winit_window().await.unwrap();
        invoke_from_active_event_loop(move |event_loop| {
            exercise(&weak.unwrap(), event_loop);
            slint::quit_event_loop().unwrap();
        })
        .unwrap();
    })?;
    slint::run_event_loop()?;
    assert_eq!(commits.take(), ["仮名한글é"]);
    Ok(())
}

fn exercise(bench: &WidgetBench, event_loop: &ActiveEventLoop) {
    let window = bench.window();
    let field = ElementHandle::find_by_element_type_name(bench, "TextField")
        .next()
        .unwrap();
    let mut position = field.absolute_position();
    position.x += field.size().width / 2.;
    position.y += field.size().height / 2.;
    let focus = || {
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        update_timers_and_animations();
    };
    let ime = |event| {
        window
            .dispatch_winit_window_event(event_loop, &WinitEvent::Ime(event))
            .unwrap();
    };
    let key = |text: SharedString| {
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        update_timers_and_animations();
    };
    focus();
    ime(Ime::Enabled);
    ime(Ime::Preedit("ni".into(), Some((2, 2))));
    ime(Ime::Preedit("nihao".into(), Some((5, 5))));
    assert_eq!(field.accessible_value().as_deref(), Some("Cue 1"));
    ime(Ime::Preedit(String::new(), None));
    ime(Ime::Commit("你好".into()));
    assert_eq!(field.accessible_value().as_deref(), Some("你好"));
    key(Key::Escape.into());
    assert_eq!(field.accessible_value().as_deref(), Some("Cue 1"));

    focus();
    ime(Ime::Enabled);
    ime(Ime::Preedit("かな".into(), Some((6, 6))));
    ime(Ime::Preedit(String::new(), None));
    ime(Ime::Commit("仮名".into()));
    ime(Ime::Commit("한글".into()));
    ime(Ime::Disabled);
    #[cfg(windows)]
    key(dead_key_text());
    #[cfg(not(windows))]
    key("é".into());
    key(Key::Return.into());
    key(Key::Escape.into());
}

// Translate the two keystrokes with the Windows US-International layout. Keep
// the runner's active layout and keyboard focus untouched.
#[cfg(windows)]
fn dead_key_text() -> SharedString {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        LoadKeyboardLayoutW, MAPVK_VK_TO_VSC, MapVirtualKeyExW, ToUnicodeEx, VK_E, VK_OEM_7,
    };

    let name = windows_sys::core::w!("00020409");
    // SAFETY: name is NUL-terminated. No activation or layout substitution flags.
    let layout = unsafe { LoadKeyboardLayoutW(name, 0) };
    assert!(!layout.is_null(), "US-International keyboard layout");
    let state = [0u8; 256];
    let mut buffer = [0u16; 8];
    let mut translate = |key: u16| {
        let vk = u32::from(key);
        // SAFETY: the layout is loaded, state covers all virtual keys and the
        // UTF-16 output capacity is passed in code units.
        unsafe {
            ToUnicodeEx(
                vk,
                MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, layout),
                state.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len() as i32,
                0,
                layout,
            )
        }
    };
    assert!(translate(VK_OEM_7) < 0, "acute accent must be a dead key");
    assert_eq!(translate(VK_E), 1);
    String::from_utf16(&buffer[..1]).unwrap().into()
}
