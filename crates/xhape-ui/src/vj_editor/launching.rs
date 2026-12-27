//! The cells of the grid: selecting, launching and dropping on them.

use super::*;

impl VjEditor {
    /// The clip the keys of the grid act on, as the project has it now.
    pub(super) fn selected_clip(&self) -> Option<Clip> {
        let state = self.state.borrow();
        let id = state.selection.clip.as_ref()?;
        let (_, clip) = state.document.project().vj.find_clip(id)?;
        Some(clip.clone())
    }

    /// The clips the keys and the menus of the grid act on, as many as are selected.
    pub(super) fn selected_clips(&self) -> Vec<String> {
        self.state
            .borrow()
            .selection
            .clips(&self.view.borrow().grid)
    }

    /// Puts the selected clips on the clipboard; whether there was any.
    pub(super) fn copy_clips(&self) -> bool {
        let clips = self.selected_clips();
        let copied = cells::copy(&self.state.borrow().document.project().vj, &clips);
        if copied.is_empty() {
            return false;
        }
        self.state.borrow_mut().clipboard = copied;
        self.refresh_menus();
        true
    }

    /// Selects the clips from the one selected to the cell at `row` and `column`.
    pub(super) fn select_to(&self, row: i32, column: i32) {
        let (Some(from), Ok(row_at), Ok(column_at)) = (
            self.selected_cell(),
            usize::try_from(row),
            usize::try_from(column),
        ) else {
            return self.select(row, column);
        };
        let range = Selection::range(&self.view.borrow().grid, from, (row_at, column_at));
        if range.clip.is_none() {
            return self.select(row, column);
        }
        self.state.borrow_mut().selection = range;
        self.show_inspector(Tab::Clip, false);
        self.refresh();
    }

    pub(super) fn drop_on_grid(
        self: &Rc<Self>,
        dragged: &library::Dragged,
        layer: &str,
        at: DropAt,
        over: Option<&str>,
    ) {
        let op = match dragged {
            library::Dragged::Clip(id) => self.state.borrow().selection.drop_clips(
                &self.view.borrow().grid,
                id,
                layer,
                at,
                over,
            ),
            library::Dragged::File(path) => {
                // The file joins the show's media where it lands.
                self.drop_library_file(path.clone(), layer, at);
                return;
            }
            _ => library::drop_op(dragged, layer, at, over),
        };
        if let Some(op) = op {
            self.edit(op);
        }
    }

    /// The row and the column of the cell the keys act on, when it is on the deck shown.
    pub(super) fn selected_cell(&self) -> Option<(usize, usize)> {
        let state = self.state.borrow();
        let (layer, column) = state.selection.target(&state.document.project().vj)?;
        self.view.borrow().place(&layer, &column)
    }

    /// Launches the clip of a cell, or stops the layer of an empty one.
    pub(super) fn launch_cell(self: &Rc<Self>, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        let media = target
            .clip
            .as_ref()
            .and_then(|clip| clip.asset.as_deref())
            .map_or(cells::Media::Ready, |asset| {
                self.state.borrow().library.media(asset)
            });
        match cells::press(target.clip.as_ref(), media) {
            Press::Launch(clip) => {
                if !self.state.borrow().selection.contains(&clip) {
                    self.select(row, column);
                }
                self.play_answer(|app| app.vj_launch(&clip));
            }
            Press::Stop => self.play_answer(|app| app.vj_stop(Some(&target.layer))),
            Press::Select(clip) => {
                if !self.state.borrow().selection.contains(&clip) {
                    self.select(row, column);
                }
            }
        }
    }

    /// Lets go of the clip of a cell that plays while it is held.
    pub(super) fn release_cell(self: &Rc<Self>, row: i32, column: i32) {
        let clip = self
            .view
            .borrow()
            .target(row, column)
            .and_then(|target| target.clip)
            .filter(|clip| clip.trigger == Trigger::Piano);
        if let Some(clip) = clip {
            self.play_answer(|app| app.vj_release(&clip.id));
        }
    }

    /// Makes the cell at `row` and `column` the one the keys act on, and its layer the one the Layer menu acts on.
    pub(super) fn select(&self, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        {
            let mut state = self.state.borrow_mut();
            state.selection = match &target.clip {
                Some(clip) => Selection::clip(&clip.id),
                None => Selection::slot(&target.layer, &target.column),
            };
            state.selected = Some(target.layer.clone());
        }
        self.show_inspector(Tab::Clip, false);
        self.refresh();
    }
}
