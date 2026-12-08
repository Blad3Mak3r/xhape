//! The graphics settings the window reaches, and the one step that must come before the webview:
//! the environment variables WebKitGTK and WebView2 read once when they start. The detection, the
//! saved choice and the state are `xhape_app::graphics`.

use tauri::AppHandle;
use xhape_app::graphics::{GraphicsPrefs, GraphicsState};

/// What to set `name` to given what it is already, or `None` to leave it. Arguments for WebView2
/// are added to those a user already set; any other variable the user set is theirs.
fn merged(existing: Option<&str>, name: &str, value: &str) -> Option<String> {
    match existing.filter(|existing| !existing.trim().is_empty()) {
        None => Some(value.to_owned()),
        Some(existing) if name == "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS" => {
            Some(format!("{existing} {value}"))
        }
        Some(_) => None,
    }
}

/// Sets the webview up from the saved preferences. Call it first thing in `run`, before any thread
/// or window exists: the environment can only be changed safely then, and the webview reads it
/// once, when it is created.
pub fn apply_early() {
    let vars = xhape_app::graphics::startup(
        std::env::args_os().skip(1),
        std::env::var_os("XHAPE_SAFE_GRAPHICS"),
    );
    for (name, value) in vars {
        let existing = std::env::var(name).ok();
        if let Some(next) = merged(existing.as_deref(), name, &value) {
            // SAFETY: called first thing in `run`, before any thread exists.
            unsafe { std::env::set_var(name, next) };
        }
    }
}

#[tauri::command]
pub fn graphics_get() -> GraphicsState {
    xhape_app::graphics::state()
}

/// Saves the preferences. They take effect when the app is restarted.
#[tauri::command]
pub fn graphics_set(prefs: GraphicsPrefs) -> Result<GraphicsState, String> {
    xhape_app::graphics::set(prefs)
}

/// Restarts the app, so the webview starts with the saved preferences.
#[tauri::command]
pub async fn graphics_restart(app: AppHandle, core: crate::Core<'_>) -> Result<(), String> {
    let _voice_transition = core.voice_transition().map_err(|e| e.to_string())?;
    crate::commands::on_core(&core, |app| {
        app.recovery_transition(|s| {
            s.clear();
            Ok(())
        })
    })
    .await
    .map_err(|err| err.to_string())?;
    log::info!("graphics: restarting to apply the preferences");
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview2_arguments_should_add_to_a_users_and_other_variables_should_be_left_alone() {
        let name = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
        assert_eq!(
            merged(None, name, "--disable-gpu"),
            Some("--disable-gpu".into())
        );
        assert_eq!(
            merged(Some("  "), name, "--disable-gpu"),
            Some("--disable-gpu".into())
        );
        assert_eq!(
            merged(Some("--foo"), name, "--disable-gpu"),
            Some("--foo --disable-gpu".into())
        );
        assert_eq!(merged(None, "LIBGL_ALWAYS_SOFTWARE", "1"), Some("1".into()));
        assert_eq!(merged(Some("0"), "LIBGL_ALWAYS_SOFTWARE", "1"), None);
    }
}
