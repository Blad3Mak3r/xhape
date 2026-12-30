// A release build on Windows is a window app: without this the system opens a console beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::Duration;

use slint::wgpu_30::WGPUConfiguration;
use xhape_app::{App, Paths};
use xhape_core::patience;
use xhape_render::SharedGpu;
use xhape_ui::shell::Shell;
use xhape_ui::{
    events,
    updater::PackagerUpdater,
    windowing::{OutputEvents, SlintWindowing},
};

/// How long the graphics driver is waited for before the first window.
const GPU_PATIENCE: Duration = Duration::from_secs(20);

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
    end_with_the_ui_thread();
    log::info!("{}", xhape_app::graphics::describe());
    // The fonts a text block can use, read before the first one is drawn.
    xhape_text::warm();
    let control = Arc::clone(&app);
    std::thread::Builder::new()
        .name("xhape-control-start".into())
        .spawn(move || {
            // First: the keyboard is heard through it.
            control.control_start();
            control.web_start();
        })?;

    select_backend(windowing.events(Arc::clone(&app)))?;
    #[cfg(target_os = "linux")]
    xhape_ui::theme::follow_reduced_motion();
    xhape_app::vj_view::sketch::start();
    let shell = Shell::install(Arc::clone(&app));
    shell.start()?;
    slint::run_event_loop()?;
    app.quit();
    xhape_ui::end()
}

/// Ends the process when the calling thread panics, once the panic is logged. The other threads outlive theirs, but the
/// app cannot go on without its UI, and unwinding it could leave the process running with no window (see
/// [`xhape_ui::end`]). The autosave stays, to be offered at the next start.
fn end_with_the_ui_thread() {
    let ui = std::thread::current().id();
    let logged = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        logged(info);
        if std::thread::current().id() == ui {
            xhape_app::diagnostics::crash::note_panic(info);
            std::process::abort();
        }
    }));
}

/// wgpu 30, as `xhape-render`: the compositor opens the device and the UI renders on it, so the monitors are textures
/// of it that need no copy through the CPU. When that device cannot be had or the UI refuses it, the UI picks its own
/// and the monitors are pictures from the CPU. On Linux it draws through OpenGL then, which any driver has: wgpu gives
/// OpenGL for a GPU whose Vulkan is incomplete (Intel of 2012 to 2014), and Slint cannot draw with that device.
fn select_backend(events: OutputEvents) -> Result<(), Box<dyn std::error::Error>> {
    let selector = || {
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .with_winit_custom_application_handler(events.clone())
    };
    let select = |config| {
        let selector = selector().require_wgpu_30(config);
        #[cfg(target_os = "windows")]
        let selector = selector.with_winit_window_attributes_hook(|attributes| {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;

            // Slint sets decorations from no-frame. Winit draws the shadow only on undecorated windows.
            xhape_ui::windowing::with_app_icon(attributes).with_undecorated_shadow(true)
        });
        selector.select()
    };
    // Before any window: a driver that does not answer must not keep Xhape from opening.
    match patience::ask("the graphics driver", GPU_PATIENCE, SharedGpu::request) {
        None => log::warn!("no GPU device to share with the UI: the driver does not answer"),
        Some(Ok(gpu)) if !gpu.draws_windows() => {
            log::info!("the UI draws through OpenGL: there is no other API for this GPU");
        }
        Some(Ok(gpu)) => {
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
        Some(Err(error)) => log::warn!("no GPU device to share with the UI: {error}"),
    }
    #[cfg(target_os = "linux")]
    return Ok(selector().renderer_name("femtovg".into()).select()?);
    #[cfg(not(target_os = "linux"))]
    Ok(select(WGPUConfiguration::default())?)
}
