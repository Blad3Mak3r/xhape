//! Tauri commands of the VJ screen's dock layout, kept per machine. The logic is
//! `xhape_app::vj::layout`; every command answers with the whole state so the UI only draws it.

use xhape_project::Result;
use xhape_project::vj_layout::{ClipSize, MonitorKind, State, Target};

#[tauri::command]
pub fn vj_layout_get(core: crate::Core<'_>) -> Result<State> {
    core.vj_layout_get()
}

#[tauri::command]
pub fn vj_layout_move(core: crate::Core<'_>, panel: String, target: Target) -> Result<State> {
    core.vj_layout_move(&panel, &target)
}

#[tauri::command]
pub fn vj_layout_reorder(
    core: crate::Core<'_>,
    group: String,
    from: usize,
    to: usize,
) -> Result<State> {
    core.vj_layout_reorder(&group, from, to)
}

#[tauri::command]
pub fn vj_layout_activate(core: crate::Core<'_>, group: String, index: usize) -> Result<State> {
    core.vj_layout_activate(&group, index)
}

#[tauri::command]
pub fn vj_layout_close(core: crate::Core<'_>, panel: String) -> Result<State> {
    core.vj_layout_close(&panel)
}

/// Opens a closed fixed panel, or a new monitor when `panel` is `"monitor"`.
#[tauri::command]
pub fn vj_layout_open(
    core: crate::Core<'_>,
    panel: String,
    monitor: Option<MonitorKind>,
) -> Result<State> {
    core.vj_layout_open(&panel, monitor)
}

#[tauri::command]
pub fn vj_layout_resize(core: crate::Core<'_>, split: String, sizes: Vec<f32>) -> Result<State> {
    core.vj_layout_resize(&split, sizes)
}

#[tauri::command]
pub fn vj_layout_equalize(core: crate::Core<'_>, split: String) -> Result<State> {
    core.vj_layout_equalize(&split)
}

#[tauri::command]
pub fn vj_layout_set_monitor(
    core: crate::Core<'_>,
    id: String,
    kind: MonitorKind,
) -> Result<State> {
    core.vj_layout_set_monitor(&id, kind)
}

/// Makes a built-in (`default`, `performance`, `monitors`) or saved layout the current one.
#[tauri::command]
pub fn vj_layout_apply(core: crate::Core<'_>, id: String) -> Result<State> {
    core.vj_layout_apply(&id)
}

/// Keeps the current layout under `name`; the same name is overwritten.
#[tauri::command]
pub fn vj_layout_save(core: crate::Core<'_>, name: String) -> Result<State> {
    core.vj_layout_save(&name)
}

#[tauri::command]
pub fn vj_layout_rename(core: crate::Core<'_>, id: String, name: String) -> Result<State> {
    core.vj_layout_rename(&id, &name)
}

#[tauri::command]
pub fn vj_layout_delete(core: crate::Core<'_>, id: String) -> Result<State> {
    core.vj_layout_delete(&id)
}

/// Puts the default layout back as the current one.
#[tauri::command]
pub fn vj_layout_reset(core: crate::Core<'_>) -> Result<State> {
    core.vj_layout_reset()
}

/// Sets how big the grid's clips are drawn; it is kept with the layouts, per machine.
#[tauri::command]
pub fn vj_layout_set_clip_size(core: crate::Core<'_>, size: ClipSize) -> Result<State> {
    core.vj_layout_set_clip_size(size)
}
