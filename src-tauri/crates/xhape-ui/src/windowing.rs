//! The windowing `xhape_app` asks of its front end for the output windows.

use std::sync::Arc;

use xhape_app::video::{Monitor, OutputWindow, WindowSpec, Windowing};

/// No output windows yet: they are plain wgpu surfaces on winit windows, which arrive in V6. The
/// main thread is the one of the Slint event loop.
pub struct SlintWindowing;

impl Windowing for SlintWindowing {
    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }

    fn open(&self, _spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String> {
        Err("output windows arrive in V6".into())
    }

    fn run_on_main(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        slint::invoke_from_event_loop(job).map_err(|err| err.to_string())
    }
}
