// A release build on Windows is a window app: without this the system opens a console beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use slint::wgpu_30::WGPUConfiguration;
use xhape_app::{App, Paths};
use xhape_render::SharedGpu;
use xhape_ui::shell::Shell;
use xhape_ui::{
    events,
    updater::PackagerUpdater,
    windowing::{OutputEvents, SlintWindowing},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    xhape_app::memory::limit_heaps();
    // Before there are other threads: it writes the environment.
    xhape_app::turn_cutout_telemetry_off();
    // The saved graphics choices, read before any thread or window exists. Nothing here starts a webview.
    let _ = xhape_app::graphics::startup(
        std::env::args_os().skip(1),
        std::env::var_os("XHAPE_SAFE_GRAPHICS"),
    );
    let paths = Paths::system().ok_or("the system has no data folder for Xhape")?;
    let app = Arc::new(App::new(paths));
    let windowing = Arc::new(SlintWindowing::new());
    app.set_windowing(windowing.clone());
    app.set_updater(Arc::new(PackagerUpdater::default()));
    app.pending_open()
        .set_from_args(std::env::args_os().skip(1));
    events::bridge(&app);
    app.start_recovery()?;
    app.start_background();
    xhape_app::diagnostics::start(&app.paths().logs);
    log::info!("{}", xhape_app::graphics::describe());
    // The fonts a text block can use, read before the first one is drawn.
    xhape_text::warm();
    let control = Arc::clone(&app);
    std::thread::Builder::new()
        .name("xhape-control-start".into())
        .spawn(move || {
            control.control_start();
            control.web_start();
        })?;

    select_backend(windowing.events(Arc::clone(&app)))?;
    xhape_app::vj_view::sketch::start();
    let shell = Shell::install(Arc::clone(&app));
    shell.start()?;
    slint::run_event_loop()?;
    app.quit();
    xhape_ui::end()
}

/// wgpu 30, as `xhape-render`: the compositor opens the device and the UI renders on it, so the monitors are textures
/// of it that need no copy through the CPU. When that device cannot be had or the UI refuses it, the UI picks its own
/// and the monitors are pictures from the CPU.
fn select_backend(events: OutputEvents) -> Result<(), Box<dyn std::error::Error>> {
    let select = |config| {
        let selector = slint::BackendSelector::new()
            .backend_name("winit".into())
            .with_winit_custom_application_handler(events.clone())
            .require_wgpu_30(config);
        #[cfg(target_os = "windows")]
        let selector = selector.with_winit_window_attributes_hook(|attributes| {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;

            // Slint sets decorations from no-frame. Winit draws the shadow only on undecorated windows.
            xhape_ui::windowing::with_app_icon(attributes).with_undecorated_shadow(true)
        });
        selector.select()
    };
    match SharedGpu::request() {
        Ok(gpu) => {
            let config = WGPUConfiguration::Manual {
                instance: gpu.instance.clone(),
                adapter: gpu.adapter.clone(),
                device: gpu.device.clone(),
                queue: gpu.queue.clone(),
            };
            match select(config) {
                Ok(()) => {
                    xhape_app::video::share_gpu(gpu);
                    return Ok(());
                }
                Err(error) => log::warn!("the UI did not take the shared GPU device: {error}"),
            }
        }
        Err(error) => log::warn!("no GPU device to share with the UI: {error}"),
    }
    Ok(select(WGPUConfiguration::default())?)
}
