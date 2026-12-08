use std::sync::Arc;

use slint::wgpu_30::WGPUConfiguration;
use xhape_app::{App, Paths};
use xhape_ui::shell::Shell;
use xhape_ui::{events, updater::StubUpdater, windowing::SlintWindowing};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = Paths::system().ok_or("the system has no data folder for Xhape")?;
    let app = Arc::new(App::new(paths));
    app.set_windowing(Arc::new(SlintWindowing));
    app.set_updater(Arc::new(StubUpdater));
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
        .spawn(move || control.control_start())?;

    // wgpu 30, as `xhape-render`: the UI and the compositor can then share one device (see `gpu`).
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(WGPUConfiguration::default())
        .select()?;
    let shell = Shell::install(app);
    shell.start()?;
    slint::run_event_loop()?;
    Ok(())
}
