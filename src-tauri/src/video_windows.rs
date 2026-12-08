//! The Tauri side of the output windows (`xhape_app::video::windowing`): the displays come from the
//! app's monitors, and each window is a Tauri window with no webview, which the output draws on.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Window, WindowEvent};
use xhape_app::video::{LABEL_PREFIX, Monitor, OutputWindow, WindowSpec, Windowing};
use xhape_render::rwh::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

pub(crate) struct TauriWindowing {
    pub(crate) app: AppHandle,
}

/// The display identifier the project saves: the name the system gives it, else where it starts.
fn display_id(monitor: &tauri::Monitor) -> String {
    monitor.name().cloned().unwrap_or_else(|| {
        let at = monitor.position();
        format!("{},{}", at.x, at.y)
    })
}

impl Windowing for TauriWindowing {
    fn monitors(&self) -> Vec<Monitor> {
        // The displays Xhape's own windows (the editor, the welcome window) are on.
        let main: Vec<String> = self
            .app
            .webview_windows()
            .values()
            .filter_map(|window| window.current_monitor().ok().flatten())
            .map(|monitor| display_id(&monitor))
            .collect();
        self.app
            .available_monitors()
            .unwrap_or_default()
            .into_iter()
            .map(|monitor| {
                let id = display_id(&monitor);
                Monitor {
                    main: main.contains(&id),
                    x: monitor.position().x,
                    y: monitor.position().y,
                    width: monitor.size().width,
                    height: monitor.size().height,
                    scale: monitor.scale_factor(),
                    id,
                }
            })
            .collect()
    }

    fn open(&self, spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String> {
        let mut builder = Window::builder(&self.app, spec.label.as_str())
            .title(spec.title.as_str())
            .visible(true)
            .focused(false);
        if let Some(icon) = self.app.default_window_icon().cloned() {
            builder = builder.icon(icon).map_err(|err| err.to_string())?;
        }
        let builder = builder
            .position(spec.position.0, spec.position.1)
            .inner_size(spec.size.0, spec.size.1);
        let window = if spec.fullscreen {
            builder.decorations(false).fullscreen(true).build()
        } else {
            builder.build()
        }
        .map_err(|err| err.to_string())?;
        Ok(Arc::new(OutputTauriWindow(window)))
    }

    fn run_on_main(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        self.app
            .run_on_main_thread(job)
            .map_err(|err| err.to_string())
    }

    fn output_frame_latency(&self) -> u32 {
        crate::graphics::output_frame_latency()
    }
}

struct OutputTauriWindow(Window);

impl HasWindowHandle for OutputTauriWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for OutputTauriWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

impl OutputWindow for OutputTauriWindow {
    fn label(&self) -> &str {
        self.0.label()
    }

    fn set_title(&self, title: &str) {
        let _ = self.0.set_title(title);
    }

    fn size(&self) -> (u32, u32) {
        let size = self.0.inner_size().unwrap_or_default();
        (size.width, size.height)
    }

    fn close(&self) {
        let _ = self.0.destroy();
    }
}

/// Tells the app what happened to an output window, and closes the app with its last editor window:
/// a window without a webview would otherwise keep it running with nothing to bring the editor
/// back.
pub(crate) fn window_event(app: &AppHandle, label: &str, event: &WindowEvent) {
    let core = crate::core(app);
    let output = label.starts_with(LABEL_PREFIX);
    match event {
        WindowEvent::Resized(size) if output => {
            core.output_window_resized(label, (size.width, size.height));
        }
        WindowEvent::Destroyed if output => core.output_window_gone(label),
        WindowEvent::Destroyed if app.webview_windows().is_empty() => {
            core.video_close_all();
            app.exit(0);
        }
        _ => {}
    }
}
