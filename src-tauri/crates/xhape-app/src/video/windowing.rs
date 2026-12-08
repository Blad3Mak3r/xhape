//! What the output windows ask of the platform: the displays, a window to draw on and the main
//! thread. The front end implements it and gives it to [`crate::App::set_windowing`]; the platform
//! tells the app of a window that was resized or closed with [`crate::App::output_window_resized`]
//! and [`crate::App::output_window_gone`]. With none set there are no displays and no window opens.

use std::sync::Arc;

use xhape_render::rwh::{HasDisplayHandle, HasWindowHandle};

/// Every output window's label starts with it; the screen's id follows.
pub const LABEL_PREFIX: &str = "video-output-";

/// A display the platform lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// The identifier the project saves: the display's name, else its position.
    pub id: String,
    /// A window of the app (the editor, the welcome window) is on it.
    pub main: bool,
    /// Where it starts, in physical pixels.
    pub x: i32,
    pub y: i32,
    /// Its size, in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Physical pixels to a logical one.
    pub scale: f64,
}

/// How a window is opened. Sizes and positions are logical.
#[derive(Debug, Clone)]
pub struct WindowSpec {
    /// Begins with [`LABEL_PREFIX`]; the platform names the window by it.
    pub label: String,
    pub title: String,
    pub position: (f64, f64),
    pub size: (f64, f64),
    /// Covers its display, without a frame.
    pub fullscreen: bool,
}

/// A window the output draws on.
pub trait OutputWindow: HasWindowHandle + HasDisplayHandle + Send + Sync {
    fn label(&self) -> &str;
    fn set_title(&self, title: &str);
    /// The size of its inside, in physical pixels.
    fn size(&self) -> (u32, u32);
    fn close(&self);
}

pub trait Windowing: Send + Sync {
    /// The displays that are connected, in the order the system lists them.
    fn monitors(&self) -> Vec<Monitor>;

    fn open(&self, spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String>;

    /// Runs `job` on the main thread, which the platform wants for making a window's surface.
    fn run_on_main(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), String>;

    /// How many frames the output surface may queue (1 or 2), which the graphics settings choose.
    fn output_frame_latency(&self) -> u32 {
        1
    }
}

/// The windowing of an app that set none.
pub(crate) struct NoWindowing;

impl Windowing for NoWindowing {
    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }

    fn open(&self, _spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String> {
        Err("there is no window system".into())
    }

    fn run_on_main(&self, _job: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        Err("there is no window system".into())
    }
}
