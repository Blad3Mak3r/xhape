//! What happens when Windows really removes a D3D12 device, on whatever adapter there is (a runner has a software one).

use std::ffi::c_void;

use wgpu::rwh::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE, WS_POPUP,
    WS_VISIBLE,
};
use windows::core::{Interface, w};

use super::{Post, Screen, SharedGpu, fitted_quad};

/// A window of Windows' own `STATIC` class, which goes with the thread that made it.
struct TestWindow {
    hwnd: isize,
    thread: std::thread::ThreadId,
}

impl HasWindowHandle for TestWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // As winit does.
        if std::thread::current().id() != self.thread {
            return Err(HandleError::Unavailable);
        }
        let hwnd = std::num::NonZeroIsize::new(self.hwnd).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the window lives as long as the test's thread.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for TestWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

fn window() -> TestWindow {
    // SAFETY: a system class and no pointers of ours.
    let hwnd: HWND = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("xhape"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            64,
            64,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window");
    TestWindow {
        hwnd: hwnd.0.cast::<c_void>() as isize,
        thread: std::thread::current().id(),
    }
}

/// Answers the messages of this thread's windows until `drawing` ends, as an interface does.
fn attend(drawing: &std::thread::ScopedJoinHandle<'_, ()>) {
    let mut message = MSG::default();
    while !drawing.is_finished() {
        // SAFETY: `message` is ours.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn remove(device: &wgpu::Device) {
    // A removed device says that all its work is done, so what it draws with is freed at once, and the threads of the
    // software adapter still write to it.
    let idle = device.poll(wgpu::PollType::wait_indefinitely());
    idle.expect("the device finishes its work");
    // SAFETY: the device is only told to be removed, which any thread may do.
    unsafe {
        let device = device.as_hal::<wgpu::hal::api::Dx12>().expect("D3D12");
        let device: ID3D12Device5 = device.raw_device().cast().expect("Windows 10 1809");
        device.RemoveDevice();
    }
}

fn draws(screen: &mut Screen) -> bool {
    let quads = [fitted_quad((64, 64), (64, 64))];
    // The first refreshes after a loss may only find it out.
    (0..5).any(|_| {
        let drawn = screen.draw(&[], (64, 64), &quads, &[], &Post::default());
        matches!(drawn, Ok(true)) && !screen.device_lost()
    })
}

#[test]
fn a_window_should_draw_again_after_windows_removed_its_device_with_the_ui_still_open() {
    // The device it removes is the one of every screen that shares.
    let _alone = crate::compositor::tests::alone();
    let Ok(ui) = SharedGpu::request() else {
        return;
    };
    if !xhape_core::independent_devices() {
        eprintln!("not tested: this Windows has one D3D12 device for the whole process");
        return;
    }
    let target = Screen::target(window()).expect("a surface");
    // On a thread that is not the window's, as the app draws.
    std::thread::scope(|scope| {
        let ui = &ui;
        let drawing = scope.spawn(move || {
            let mut screen = Screen::new(target, 64, 64, 1).expect("a screen");
            assert!(draws(&mut screen));

            remove(&screen.device);
            // The present that meets the loss may still answer that it drew.
            draws(&mut screen);
            assert!(screen.device_lost(), "the loss is noticed");
            assert!(screen.removed_reason().is_some());
            let others = super::shared::removed_reason(&ui.device);
            assert_eq!(others, None, "the UI's is another one");

            screen.recover().expect("a new device");
            assert!(draws(&mut screen));
        });
        attend(&drawing);
        drawing.join().expect("the drawing thread");
    });
}

#[test]
fn a_window_that_takes_no_other_device_should_be_an_error_and_not_a_panic() {
    let _alone = crate::compositor::tests::alone();
    if SharedGpu::request().is_err() || super::shared::backend().is_none() {
        return;
    }
    let window = std::sync::Arc::new(window());
    let target = || Screen::target(Same(std::sync::Arc::clone(&window))).expect("a surface");
    let first = Screen::new(target(), 64, 64, 1).expect("a screen");
    // Its swap chain is still there, and a window takes one.
    let second = Screen::new(target(), 64, 64, 1);
    assert!(matches!(second, Err(super::RenderError::Refused(_))));
    drop(first);
    Screen::new(target(), 64, 64, 1).expect("the window is free again");
}

/// The same window, for a second surface of it.
struct Same(std::sync::Arc<TestWindow>);

impl HasWindowHandle for Same {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for Same {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}
