//! The windowing `xhape_app` asks of its front end for the output windows: plain winit windows, made on the event loop
//! of Slint, that the compositor draws on with wgpu. Slint never draws on them, so there is no second surface on a
//! window. The winit event loop is Slint's: it hands the events of a window it does not know to
//! [`OutputEvents`], which tells the backend of a resize or a close.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use slint::winit_030::winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::winit::keyboard::{KeyCode, PhysicalKey};
use slint::winit_030::winit::monitor::MonitorHandle;
use slint::winit_030::winit::window::{
    Fullscreen, Window, WindowAttributes, WindowId, WindowLevel,
};
use slint::winit_030::{
    CustomApplicationHandler, EventResult, WinitWindowAccessor, invoke_from_active_event_loop,
};
use xhape_app::App;
use xhape_app::video::{Monitor, OutputWindow, WindowSpec, Windowing};
use xhape_render::rwh::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

/// How long the event loop has to answer a request for a display list or a window.
const ANSWER: Duration = Duration::from_secs(10);

/// What the windowing and the events of the windows share.
#[derive(Default)]
struct Shared {
    /// The displays as the event loop last listed them, for a caller on the loop's own thread.
    monitors: Mutex<Vec<Monitor>>,
    /// The output windows that are open, by id, with their labels.
    windows: Mutex<HashMap<WindowId, String>>,
}

/// The output windows of the Slint app.
pub struct SlintWindowing {
    /// The thread of the event loop, which cannot wait for itself.
    main: ThreadId,
    shared: Arc<Shared>,
}

impl SlintWindowing {
    /// To be made on the thread that runs the event loop.
    pub fn new() -> Self {
        Self {
            main: thread::current().id(),
            shared: Arc::default(),
        }
    }

    /// The handler to give to the backend selector, so that the events of the output windows reach the backend.
    pub fn events(&self, app: Arc<App>) -> OutputEvents {
        OutputEvents {
            app,
            shared: Arc::clone(&self.shared),
        }
    }

    /// Runs `job` on the event loop and waits for what it answers.
    fn on_loop<T: Send + 'static>(
        &self,
        job: impl FnOnce(&ActiveEventLoop) -> T + Send + 'static,
    ) -> Result<T, String> {
        if thread::current().id() == self.main {
            return Err("the event loop cannot answer itself".into());
        }
        let (tx, rx) = mpsc::channel();
        invoke_from_active_event_loop(move |event_loop| {
            let _ = tx.send(job(event_loop));
        })
        .map_err(|err| err.to_string())?;
        rx.recv_timeout(ANSWER)
            .map_err(|_| "the window system did not answer".to_owned())
    }
}

impl Default for SlintWindowing {
    fn default() -> Self {
        Self::new()
    }
}

// GTK ignores rfd's set_parent. Lower topmost windows until the picker closes.
#[cfg(target_os = "linux")]
pub(crate) fn set_gtk_picker_open(window: &slint::Window, open: bool) {
    window.with_winit_window(|native| {
        native.set_window_level(if open {
            WindowLevel::Normal
        } else {
            WindowLevel::AlwaysOnTop
        });
    });
}

#[cfg(target_os = "linux")]
fn keep_above_on_map(window: &slint::Window) {
    // X11 may discard the initial request before the window manager maps the window.
    let mut mapped = false;
    window.on_winit_window_event(move |window, event| {
        if !mapped && matches!(event, WindowEvent::Occluded(_) | WindowEvent::Focused(true)) {
            mapped = true;
            window.with_winit_window(|native| native.set_window_level(WindowLevel::AlwaysOnTop));
        }
        EventResult::Propagate
    });
}

/// The digit of the row over the letters that `key` is, whatever the layout and the modifiers make it write.
pub(crate) fn digit(key: PhysicalKey) -> Option<u8> {
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    let at = DIGITS.iter().position(|digit| key == *digit)?;
    u8::try_from(at).ok()
}

pub(crate) enum WindowPresentation {
    Normal,
    Above,
    Maximized,
}

/// `KeyboardEvent.code` of the place `key` is in, which winit names its keys by.
pub(crate) fn place_code(key: PhysicalKey) -> Option<String> {
    match key {
        PhysicalKey::Code(code) => Some(format!("{code:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Places the normal-size window before applying its native window state.
pub(crate) fn place<W: slint::ComponentHandle + 'static>(
    window: &W,
    target: Option<MonitorHandle>,
    presentation: WindowPresentation,
) {
    #[cfg(target_os = "linux")]
    if matches!(presentation, WindowPresentation::Above) {
        keep_above_on_map(window.window());
    }

    let weak = window.as_weak();
    if let Err(err) = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else {
            return;
        };
        let Ok(native) = window.window().winit_window().await else {
            return;
        };
        if let Some(monitor) = target.or_else(|| native.current_monitor()) {
            let origin = monitor.position();
            let size = monitor.size();
            let bounds = [
                origin.x,
                origin.y,
                origin.x + size.width as i32,
                origin.y + size.height as i32,
            ];
            let work = work_area(&native, bounds).unwrap_or(bounds);
            let size = native
                .inner_size()
                .to_logical::<f64>(native.scale_factor())
                .to_physical(monitor.scale_factor());
            native.set_outer_position(centered_position(work, size));
        }
        match presentation {
            WindowPresentation::Normal => {}
            WindowPresentation::Above => native.set_window_level(WindowLevel::AlwaysOnTop),
            WindowPresentation::Maximized => window.window().set_maximized(true),
        }
    }) {
        log::warn!("the window could not be positioned: {err}");
    }
}

fn centered_position(
    [left, top, right, bottom]: [i32; 4],
    size: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    PhysicalPosition::new(
        left + (right - left - size.width as i32).max(0) / 2,
        top + (bottom - top - size.height as i32).max(0) / 2,
    )
}

#[cfg(target_os = "windows")]
fn work_area(_: &Window, [left, top, right, bottom]: [i32; 4]) -> Option<[i32; 4]> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };

    let point = POINT {
        x: left + (right - left) / 2,
        y: top + (bottom - top) / 2,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // A monitor handle is borrowed from the OS, and info points to a correctly sized MONITORINFO.
    let ok =
        unsafe { GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info) };
    (ok != 0).then(|| {
        let work = info.rcWork;
        [work.left, work.top, work.right, work.bottom]
    })
}

#[cfg(target_os = "linux")]
fn work_area(native: &Window, [left, top, right, bottom]: [i32; 4]) -> Option<[i32; 4]> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    let display = native.display_handle().ok()?.as_raw();
    if !matches!(
        display,
        xhape_render::rwh::RawDisplayHandle::Xlib(_) | xhape_render::rwh::RawDisplayHandle::Xcb(_)
    ) {
        return None;
    }

    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let cardinals = |name: &[u8], offset, count| {
        let atom = connection.intern_atom(true, name).ok()?.reply().ok()?.atom;
        let reply = connection
            .get_property(false, root, atom, AtomEnum::CARDINAL, offset, count)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect::<Vec<_>>())
    };
    let desktop = *cardinals(b"_NET_CURRENT_DESKTOP", 0, 1)?.first()?;
    let rect = cardinals(b"_NET_WORKAREA", desktop.checked_mul(4)?, 4)?;
    let &[x, y, width, height] = rect.as_slice() else {
        return None;
    };
    // EWMH gives one workspace rectangle. Its intersection gives the work area on this monitor.
    let x = x as i32;
    let y = y as i32;
    let rect = [
        left.max(x),
        top.max(y),
        right.min(x.saturating_add(width as i32)),
        bottom.min(y.saturating_add(height as i32)),
    ];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn work_area(_: &Window, _: [i32; 4]) -> Option<[i32; 4]> {
    None
}

/// The display identifier the project saves: the name the system gives it, else where it starts.
fn display_id(monitor: &MonitorHandle) -> String {
    monitor.name().unwrap_or_else(|| {
        let at = monitor.position();
        format!("{},{}", at.x, at.y)
    })
}

/// The displays the event loop lists. The main one is the primary display, else the first.
fn describe(event_loop: &ActiveEventLoop) -> Vec<Monitor> {
    let primary = event_loop.primary_monitor().map(|m| m.position());
    event_loop
        .available_monitors()
        .enumerate()
        .map(|(at, monitor)| {
            let position = monitor.position();
            let size = monitor.size();
            Monitor {
                id: display_id(&monitor),
                main: primary.map_or(at == 0, |primary| primary == position),
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
                scale: monitor.scale_factor(),
            }
        })
        .collect()
}

/// Apply the icon embedded in the native executable to both Windows icon slots.
#[cfg(target_os = "windows")]
pub fn with_app_icon(attributes: WindowAttributes) -> WindowAttributes {
    use slint::winit_030::winit::dpi::PhysicalSize;
    use slint::winit_030::winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    use slint::winit_030::winit::window::Icon;

    // Keep this ordinal in sync with windows-icon.rc.
    const APP_ICON: u16 = 1;
    let load = |size| match Icon::from_resource(APP_ICON, size) {
        Ok(icon) => Some(icon),
        Err(error) => {
            log::warn!("could not load the Xhape window icon: {error}");
            None
        }
    };
    attributes
        .with_window_icon(load(Some(PhysicalSize::new(16, 16))))
        .with_taskbar_icon(load(None))
}

/// The window with the keyboard, unless it is on `monitor`. winit gives the keyboard to a window made at full screen
/// although it is asked not to, so it is given back; one that the output covers is not, or it would come in front.
#[cfg(target_os = "windows")]
fn in_front_elsewhere(monitor: &MonitorHandle) -> Option<windows_sys::Win32::Foundation::HWND> {
    use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // SAFETY: plain queries; a window that is gone is answered with the nearest display.
    unsafe {
        let window = GetForegroundWindow();
        let on = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        (!window.is_null() && on as isize != monitor.hmonitor() as isize).then_some(window)
    }
}

fn create(
    event_loop: &ActiveEventLoop,
    spec: &WindowSpec,
    shared: &Shared,
) -> Result<Arc<Window>, String> {
    // A logical desktop origin converted with the primary DPI can put a window
    // on the wrong screen. Resolve both modes against the saved monitor ID.
    let monitor = event_loop
        .available_monitors()
        .find(|monitor| display_id(monitor) == spec.display)
        .ok_or_else(|| format!("display {} disconnected", spec.display))?;
    let position: PhysicalPosition<i32> =
        LogicalPosition::new(spec.position.0, spec.position.1).to_physical(monitor.scale_factor());
    let mut attributes: WindowAttributes = Window::default_attributes()
        .with_title(spec.title.as_str())
        .with_position(position)
        .with_inner_size(LogicalSize::new(spec.size.0, spec.size.1))
        .with_active(false);
    #[cfg(target_os = "windows")]
    {
        attributes = with_app_icon(attributes);
    }
    #[cfg(target_os = "windows")]
    let in_front = spec
        .fullscreen
        .then(|| in_front_elsewhere(&monitor))
        .flatten();
    if spec.fullscreen {
        attributes = attributes
            .with_decorations(false)
            .with_fullscreen(Some(Fullscreen::Borderless(Some(monitor))));
    }
    let window = event_loop
        .create_window(attributes)
        .map_err(|err| err.to_string())?;
    #[cfg(target_os = "windows")]
    if let Some(in_front) = in_front {
        // SAFETY: a window that is gone by now is refused.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(in_front) };
    }
    shared
        .windows
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(window.id(), spec.label.clone());
    Ok(Arc::new(window))
}

impl Windowing for SlintWindowing {
    fn monitors(&self) -> Vec<Monitor> {
        match self.on_loop(describe) {
            Ok(list) => {
                *self
                    .shared
                    .monitors
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = list.clone();
                list
            }
            Err(_) => self
                .shared
                .monitors
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    fn open(&self, spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String> {
        let (spec, shared) = (spec.clone(), Arc::clone(&self.shared));
        let label = spec.label.clone();
        let window = self.on_loop(move |event_loop| create(event_loop, &spec, &shared))??;
        Ok(Arc::new(OutputSurface {
            label,
            window,
            shared: Arc::clone(&self.shared),
        }))
    }

    fn run_on_main(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        slint::invoke_from_event_loop(job).map_err(|err| err.to_string())
    }
}

/// A window the output draws on.
struct OutputSurface {
    label: String,
    window: Arc<Window>,
    shared: Arc<Shared>,
}

impl HasWindowHandle for OutputSurface {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.window.window_handle()
    }
}

impl HasDisplayHandle for OutputSurface {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.window.display_handle()
    }
}

impl OutputWindow for OutputSurface {
    fn label(&self) -> &str {
        &self.label
    }

    fn set_title(&self, title: &str) {
        self.window.set_title(title);
    }

    fn size(&self) -> (u32, u32) {
        let size = self.window.inner_size();
        (size.width, size.height)
    }

    fn close(&self) {
        self.shared
            .windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.window.id());
        self.window.set_visible(false);
    }
}

/// What the event loop tells of the output windows: Slint hands it the events of every window it did not make.
#[derive(Clone)]
pub struct OutputEvents {
    app: Arc<App>,
    shared: Arc<Shared>,
}

impl CustomApplicationHandler for OutputEvents {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) -> EventResult {
        *self
            .shared
            .monitors
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = describe(event_loop);
        EventResult::Propagate
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        _winit_window: Option<&Window>,
        slint_window: Option<&slint::Window>,
        event: &WindowEvent,
    ) -> EventResult {
        if slint_window.is_some() {
            return EventResult::Propagate;
        }
        let mut windows = self
            .shared
            .windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(label) = windows.get(&window_id).cloned() else {
            return EventResult::Propagate;
        };
        match event {
            WindowEvent::Resized(size) => {
                drop(windows);
                self.app
                    .output_window_resized(&label, (size.width, size.height));
            }
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                windows.remove(&window_id);
                drop(windows);
                self.app.output_window_gone(&label);
            }
            _ => {}
        }
        EventResult::PreventDefault
    }
}

pub(crate) fn cursor(window: &slint::Window) -> Option<(f32, f32)> {
    window
        .with_winit_window(|native| {
            let origin = native.inner_position().ok()?;
            let (x, y) = screen_cursor()?;
            let scale = window.scale_factor();
            Some(((x - origin.x) as f32 / scale, (y - origin.y) as f32 / scale))
        })
        .flatten()
}

#[cfg(target_os = "windows")]
fn screen_cursor() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes a POINT to the valid pointer for the duration of this call.
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(target_os = "linux")]
fn screen_cursor() -> Option<(i32, i32)> {
    use std::cell::OnceCell;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    // Winit 0.30 only delivers these file events on X11, not native Wayland.
    thread_local! {
        static X11: OnceCell<Option<(RustConnection, u32)>> = const { OnceCell::new() };
    }
    X11.with(|slot| {
        let (connection, root) = slot
            .get_or_init(|| {
                let (connection, screen) = x11rb::connect(None).ok()?;
                let root = connection.setup().roots.get(screen)?.root;
                Some((connection, root))
            })
            .as_ref()?;
        let pointer = connection.query_pointer(*root).ok()?.reply().ok()?;
        pointer
            .same_screen
            .then_some((i32::from(pointer.root_x), i32::from(pointer.root_y)))
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn screen_cursor() -> Option<(i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_on_the_work_area_of_a_monitor_left_of_the_primary_at_150_percent() {
        let size = LogicalSize::new(760, 520).to_physical(1.5);
        assert_eq!(
            centered_position([-1920, 48, 0, 1080], size),
            PhysicalPosition::new(-1530, 174),
        );
    }

    #[test]
    fn keeps_the_title_bar_inside_the_work_area_when_the_window_is_too_tall() {
        assert_eq!(
            centered_position([0, 32, 800, 600], PhysicalSize::new(760, 640)),
            PhysicalPosition::new(20, 32),
        );
    }
}
