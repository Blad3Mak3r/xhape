//! Keeps the computer's display on, and the computer awake, while a screen is open or sent.

/// The hold on the system. It belongs to one thread: Windows keeps the request by thread and drops
/// it when that thread ends.
#[derive(Default)]
pub(super) struct Awake {
    held: bool,
    /// The desktop lets go of a request when the connection that made it closes.
    #[cfg(target_os = "linux")]
    bus: Option<zbus::blocking::Connection>,
}

impl Awake {
    /// Takes or releases the hold when `wanted` changes. A refusal is logged and not asked again
    /// until the next output opens.
    pub(super) fn keep(&mut self, wanted: bool) {
        if self.held == wanted {
            return;
        }
        self.held = wanted;
        match self.set(wanted) {
            Ok(()) if wanted => log::info!("video output: the display is kept on"),
            Ok(()) => log::info!("video output: the display may turn off again"),
            Err(err) => log::warn!("video output: could not keep the display on: {err}"),
        }
    }

    #[cfg(windows)]
    fn set(&mut self, on: bool) -> Result<(), String> {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let state = if on {
            ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        // SAFETY: it only takes flags, and 0 is its failure.
        match unsafe { SetThreadExecutionState(state) } {
            0 => Err("Windows refused".into()),
            _ => Ok(()),
        }
    }

    #[cfg(target_os = "linux")]
    fn set(&mut self, on: bool) -> Result<(), String> {
        if let Some(bus) = self.bus.take() {
            let _ = bus.close();
        }
        if on {
            self.bus = Some(inhibit().map_err(|err| err.to_string())?);
        }
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn set(&mut self, _on: bool) -> Result<(), String> {
        Ok(())
    }
}

/// Asks the desktop's session manager (GNOME, Cinnamon, MATE), or else its screen saver (KDE, Xfce).
#[cfg(target_os = "linux")]
fn inhibit() -> zbus::Result<zbus::blocking::Connection> {
    const REASON: &str = "A video output is open";
    /// Suspending (4) and going idle (8), which is what turns the display off.
    const SUSPEND_AND_IDLE: u32 = 4 | 8;
    let bus = zbus::blocking::connection::Builder::session()?
        .method_timeout(std::time::Duration::from_secs(2))
        .build()?;
    bus.call_method(
        Some("org.gnome.SessionManager"),
        "/org/gnome/SessionManager",
        Some("org.gnome.SessionManager"),
        "Inhibit",
        &("app.xhape.desktop", 0_u32, REASON, SUSPEND_AND_IDLE),
    )
    .or_else(|_| {
        bus.call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &("Xhape", REASON),
        )
    })?;
    Ok(bus)
}
