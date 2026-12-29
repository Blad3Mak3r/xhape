//! The Slint UI of Xhape: the components of `ui/` and the Rust glue that connects them to
//! `xhape_app`. Slint only draws; what to do is `xhape_app`'s answer.

mod advanced;
mod converter;
pub mod cue_editor;
pub mod editor;
mod errors;
pub mod events;
mod eyedropper;
pub mod gpu;
mod graph_editor;
pub mod language;
pub mod links;
pub mod live;
mod media;
pub mod menu;
pub mod monitors;
mod preferences;
pub mod shell;
pub mod show_screen;
pub mod theme;
pub mod timeline;
pub mod updater;
pub mod vj;
pub mod vj_editor;
pub mod vj_inspector;
pub mod vj_library;
#[cfg(target_os = "linux")]
mod wayland_drop;
pub mod welcome;
pub mod windowing;

slint::include_modules!();

/// Ends the process, with what matters already closed and saved.
pub fn end() -> ! {
    // First: what fails while the libraries close is no loss to the user.
    xhape_app::diagnostics::crash::ended();
    xhape_app::vj_view::sketch::stop();
    log::logger().flush();
    // Windows ends the other threads first and then tells every library, NDI's and the graphics card's among
    // them: one that waits for a thread of its own would keep the process, with no window, for ever.
    #[cfg(target_os = "windows")]
    // SAFETY: it ends this process; nothing runs after it.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}
