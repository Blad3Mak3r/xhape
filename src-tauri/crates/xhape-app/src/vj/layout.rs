//! Where the VJ screen's dock layout is kept (one `vj-layout.json` in the app data folder, per
//! machine) and the methods that edit it. Every method answers with the whole state so the UI
//! only draws it. The rules are in `xhape_project::vj_layout`.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use xhape_project::Result;
use xhape_project::vj_layout::{ClipSize, Layout, MonitorKind, State, Store, Target};

use crate::App;

/// Commands read and rewrite the whole file, and windows can ask at the same time.
static STORE: Mutex<()> = Mutex::new(());

impl App {
    fn vj_layout_file(&self) -> PathBuf {
        self.paths().data.join("vj-layout.json")
    }

    /// Reads the store, lets `edit` change it and writes it back (only when `edit` succeeds);
    /// answers with what the UI shows plus whatever `edit` returned.
    fn vj_layout_edit<T>(&self, edit: impl FnOnce(&mut Store) -> Result<T>) -> Result<(State, T)> {
        let _guard = STORE.lock().unwrap_or_else(PoisonError::into_inner);
        let file = self.vj_layout_file();
        let mut store = Store::load(&file)?;
        let out = edit(&mut store)?;
        store.save(&file)?;
        Ok((store.state(), out))
    }

    fn vj_layout_on_current(&self, op: impl FnOnce(&mut Layout) -> Result<()>) -> Result<State> {
        self.vj_layout_edit(|store| op(&mut store.current))
            .map(|(state, ())| state)
    }

    pub fn vj_layout_get(&self) -> Result<State> {
        self.vj_layout_on_current(|_| Ok(()))
    }

    pub fn vj_layout_move(&self, panel: &str, target: &Target) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.move_panel(panel, target))
    }

    pub fn vj_layout_reorder(&self, group: &str, from: usize, to: usize) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.reorder_tab(group, from, to))
    }

    pub fn vj_layout_activate(&self, group: &str, index: usize) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.activate(group, index))
    }

    pub fn vj_layout_close(&self, panel: &str) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.close_panel(panel))
    }

    /// Opens a closed fixed panel, or a new monitor when `panel` is `"monitor"` (with its
    /// `monitor` kind, preview by default).
    pub fn vj_layout_open(&self, panel: &str, monitor: Option<MonitorKind>) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.open_panel(panel, monitor).map(drop))
    }

    pub fn vj_layout_resize(&self, split: &str, sizes: Vec<f32>) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.resize(split, sizes))
    }

    pub fn vj_layout_equalize(&self, split: &str) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.equalize(split))
    }

    pub fn vj_layout_set_monitor(&self, id: &str, kind: MonitorKind) -> Result<State> {
        self.vj_layout_on_current(|layout| layout.set_monitor(id, kind))
    }

    /// Makes a built-in (`default`, `performance`, `monitors`) or saved layout the current one.
    pub fn vj_layout_apply(&self, id: &str) -> Result<State> {
        self.vj_layout_edit(|store| store.apply(id))
            .map(|(state, ())| state)
    }

    /// Keeps the current layout under `name`; the same name is overwritten.
    pub fn vj_layout_save(&self, name: &str) -> Result<State> {
        self.vj_layout_edit(|store| store.save_as(name))
            .map(|(state, ())| state)
    }

    pub fn vj_layout_rename(&self, id: &str, name: &str) -> Result<State> {
        self.vj_layout_edit(|store| store.rename(id, name))
            .map(|(state, ())| state)
    }

    pub fn vj_layout_delete(&self, id: &str) -> Result<State> {
        self.vj_layout_edit(|store| store.delete(id))
            .map(|(state, ())| state)
    }

    /// Puts the default layout back as the current one.
    pub fn vj_layout_reset(&self) -> Result<State> {
        self.vj_layout_edit(|store| {
            store.reset();
            Ok(())
        })
        .map(|(state, ())| state)
    }

    /// Sets how big the grid's clips are drawn; it is kept with the layouts, per machine.
    pub fn vj_layout_set_clip_size(&self, size: ClipSize) -> Result<State> {
        self.vj_layout_edit(|store| {
            store.clip_size = size;
            Ok(())
        })
        .map(|(state, ())| state)
    }
}
