//! Xhape's startup windows and the tools owned by an open VJ window. Which window comes next is
//! `xhape_app::windows`; here they are created and closed.
//!
//! Only the launcher is created from `tauri.conf.json`; the others are declared there with
//! `create: false` and built here, one after the other. The next window is always created before
//! the previous one closes, so the app never has zero windows and never exits in between.

use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use xhape_app::windows::AfterLauncher;
use xhape_project::ProjectMode;

const LAUNCHER: &str = "launcher";
const WELCOME: &str = "welcome";
const EDITOR: &str = "main";
const GRAPH: &str = "graph";
const ADVANCED_OUTPUT: &str = "advanced-video-output";

#[derive(Default)]
pub struct GraphWindow(tauri::async_runtime::Mutex<()>);

#[derive(Default)]
pub struct AdvancedOutputWindow(tauri::async_runtime::Mutex<()>);

fn build(app: &AppHandle, label: &str, url: &str) -> Result<WebviewWindow, String> {
    let mut config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == label)
        .cloned()
        .ok_or_else(|| format!("no window `{label}` in tauri.conf.json"))?;
    config.url = WebviewUrl::App(url.into());
    WebviewWindowBuilder::from_config(app, &config)
        .and_then(WebviewWindowBuilder::build)
        .map_err(|err| err.to_string())
}

fn close(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.destroy();
    }
}

pub fn window_gone(app: &AppHandle, label: &str) {
    if label == EDITOR {
        close(app, GRAPH);
        close(app, ADVANCED_OUTPUT);
    } else if label == GRAPH {
        let _ = app.emit_to(EDITOR, "graph-window-closed", ());
    } else if label == ADVANCED_OUTPUT {
        crate::core(app).video_output_pattern(false);
        let _ = app.emit_to(EDITOR, "advanced-output-closed", ());
    }
}

#[tauri::command]
pub async fn window_open_graph(
    app: AppHandle,
    core: crate::Core<'_>,
    graph: State<'_, GraphWindow>,
) -> Result<(), String> {
    let _opening = graph.0.lock().await;
    if !core.project_is_vj() || app.get_webview_window(EDITOR).is_none() {
        return Err("the graph editor requires an open VJ project".into());
    }
    let window = match app.get_webview_window(GRAPH) {
        Some(window) => window,
        None => build(&app, GRAPH, "/graph")?,
    };
    (|| {
        window.show()?;
        window.unminimize()?;
        window.set_focus()
    })()
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn window_close_graph(
    app: AppHandle,
    caller: WebviewWindow,
    graph: State<'_, GraphWindow>,
) -> Result<(), String> {
    if caller.label() != EDITOR {
        return Err("only the main editor can close its graph window".into());
    }
    let _closing = graph.0.lock().await;
    if let Some(window) = app.get_webview_window(GRAPH) {
        window.destroy().map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn window_open_advanced_output(
    app: AppHandle,
    core: crate::Core<'_>,
    tool: State<'_, AdvancedOutputWindow>,
) -> Result<(), String> {
    let _opening = tool.0.lock().await;
    if !core.project_is_vj() || app.get_webview_window(EDITOR).is_none() {
        return Err("advanced output requires an open VJ project".into());
    }
    let window = match app.get_webview_window(ADVANCED_OUTPUT) {
        Some(window) => window,
        None => build(&app, ADVANCED_OUTPUT, "/advanced-video-output")?,
    };
    (|| {
        window.show()?;
        window.unminimize()?;
        window.set_focus()
    })()
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn window_close_advanced_output(
    app: AppHandle,
    caller: WebviewWindow,
    tool: State<'_, AdvancedOutputWindow>,
) -> Result<(), String> {
    if caller.label() != EDITOR {
        return Err("only the main editor can close its advanced output window".into());
    }
    let _closing = tool.0.lock().await;
    if let Some(window) = app.get_webview_window(ADVANCED_OUTPUT) {
        window.destroy().map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// Runs a method of the application on the blocking pool.
async fn on_pool<T: Send + 'static>(
    core: &crate::Core<'_>,
    op: impl FnOnce(&xhape_app::App) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let core = std::sync::Arc::clone(core);
    tauri::async_runtime::spawn_blocking(move || op(&core))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn window_pending_path(core: crate::Core<'_>) -> Option<PathBuf> {
    core.pending_open().path()
}

/// Replaces the launcher with the welcome window, or straight with the editor when the OS asked
/// Xhape to open a file.
#[tauri::command]
pub async fn window_show_welcome(app: AppHandle, core: crate::Core<'_>) -> Result<(), String> {
    match on_pool(&core, |app| app.window_after_launcher()).await? {
        AfterLauncher::Welcome => {
            build(&app, WELCOME, "/")?;
        }
        AfterLauncher::Editor(url) => {
            build(&app, EDITOR, &url)?;
            core.pending_open().take();
        }
    }
    close(&app, LAUNCHER);
    Ok(())
}

/// Replaces the welcome window with the editor, which opens `path` or starts a new show of the
/// kind `mode` (a timeline show when absent), or from the VJ template `template`.
#[tauri::command]
pub async fn window_open_editor(
    app: AppHandle,
    core: crate::Core<'_>,
    path: Option<PathBuf>,
    use_pending: Option<bool>,
    mode: Option<ProjectMode>,
    template: Option<String>,
) -> Result<(), String> {
    if app.get_webview_window(EDITOR).is_some() {
        return Err("the editor is already open".into());
    }
    let url = on_pool(&core, move |app| {
        app.window_editor_open(path, use_pending == Some(true), mode, template.as_deref())
    })
    .await?;
    build(&app, EDITOR, &url)?;
    core.pending_open().take();
    close(&app, WELCOME);
    Ok(())
}

/// Replaces the editor with the welcome window after its frontend has resolved unsaved changes.
#[tauri::command]
pub async fn window_close_editor(app: AppHandle, core: crate::Core<'_>) -> Result<(), String> {
    let _closing = core.window_editor_closing()?;
    build(&app, WELCOME, "/")?;
    on_pool(&core, |app| app.window_editor_closed()).await?;
    close(&app, EDITOR);
    Ok(())
}

#[tauri::command]
pub async fn window_restore_recovery(
    app: AppHandle,
    core: crate::Core<'_>,
    id: String,
) -> Result<(), String> {
    if app.get_webview_window(EDITOR).is_some() {
        return Err("the editor is already open".into());
    }
    let url = on_pool(&core, move |app| app.window_restore_recovery(id)).await?;
    if let Err(err) = build(&app, EDITOR, &url) {
        core.recovery_abandon();
        return Err(err);
    }
    core.pending_open().take();
    close(&app, WELCOME);
    Ok(())
}

#[tauri::command]
pub async fn window_open_original(
    app: AppHandle,
    core: crate::Core<'_>,
    id: String,
) -> Result<(), String> {
    if app.get_webview_window(EDITOR).is_some() {
        return Err("the editor is already open".into());
    }
    let opening = on_pool(&core, move |app| app.window_open_original(id)).await?;
    build(&app, EDITOR, &opening.url)?;
    on_pool(&core, move |app| app.window_original_opened(opening)).await?;
    core.pending_open().take();
    close(&app, WELCOME);
    Ok(())
}
