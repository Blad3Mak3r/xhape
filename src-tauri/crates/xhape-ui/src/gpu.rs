//! The wgpu device Slint renders with.
//!
//! The video monitors and the output preview of the VJ views (V3) are made by `xhape-render` on
//! this same device, so a frame becomes a `slint::Image` through `slint::Image::try_from` on a
//! `wgpu::Texture` with no copy to the CPU. Slint only gives the device while it sets a window up,
//! so every window is watched and the first device is kept.

use std::sync::OnceLock;

use slint::wgpu_30::wgpu;
use slint::{ComponentHandle, GraphicsAPI, PlatformError, RenderingState};

/// The device and queue of the UI. Clones share the same GPU objects.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

static GPU: OnceLock<Gpu> = OnceLock::new();

/// The UI's device, once a window has been shown with the GPU renderer.
pub fn gpu() -> Option<&'static Gpu> {
    GPU.get()
}

/// Keeps the device Slint sets `window` up with. Call it before the window is first shown.
pub fn watch(window: &impl ComponentHandle) -> Result<(), PlatformError> {
    window
        .window()
        .set_rendering_notifier(|state, api| {
            if let (RenderingState::RenderingSetup, GraphicsAPI::WGPU30 { device, queue, .. }) =
                (state, api)
                && GPU
                    .set(Gpu {
                        device: device.clone(),
                        queue: queue.clone(),
                    })
                    .is_ok()
            {
                log::info!("the UI renders on a wgpu device");
            }
        })
        .map_err(|err| PlatformError::Other(err.to_string()))
}
