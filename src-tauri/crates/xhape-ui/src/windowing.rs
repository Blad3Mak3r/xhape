//! The windowing `xhape_app` asks of its front end for the output windows: plain winit windows, made on the event loop
//! of Slint, that the compositor draws on with wgpu. Slint never draws on them, so there is no second surface on a
//! window. The winit event loop is Slint's: it hands the events of a window it does not know to
//! [`OutputEvents`], which tells the backend of a resize or a close.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use slint::winit_030::winit::dpi::{LogicalPosition, LogicalSize};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::winit::monitor::MonitorHandle;
use slint::winit_030::winit::window::{Fullscreen, Window, WindowAttributes, WindowId};
use slint::winit_030::{CustomApplicationHandler, EventResult, invoke_from_active_event_loop};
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

/// The display whose top left is where `spec` puts a window that covers it.
fn display_at(event_loop: &ActiveEventLoop, (x, y): (f64, f64)) -> Option<MonitorHandle> {
    event_loop.available_monitors().find(|monitor| {
        let scale = monitor.scale_factor();
        let at = monitor.position();
        (f64::from(at.x) / scale - x).abs() < 1.0 && (f64::from(at.y) / scale - y).abs() < 1.0
    })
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

fn create(
    event_loop: &ActiveEventLoop,
    spec: &WindowSpec,
    shared: &Shared,
) -> Result<Arc<Window>, String> {
    let mut attributes: WindowAttributes = Window::default_attributes()
        .with_title(spec.title.as_str())
        .with_position(LogicalPosition::new(spec.position.0, spec.position.1))
        .with_inner_size(LogicalSize::new(spec.size.0, spec.size.1))
        .with_active(false);
    #[cfg(target_os = "windows")]
    {
        attributes = with_app_icon(attributes);
    }
    if spec.fullscreen {
        attributes =
            attributes
                .with_decorations(false)
                .with_fullscreen(Some(Fullscreen::Borderless(display_at(
                    event_loop,
                    spec.position,
                ))));
    }
    let window = event_loop
        .create_window(attributes)
        .map_err(|err| err.to_string())?;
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
