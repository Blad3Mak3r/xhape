//! Moving a number by hand: the value goes to the backend and to the project on screen while the hand moves,
//! without a step of undo for each move, and the step is made when the hand lets go.

use xhape_project::vj::{self, VjOp};

use crate::App;
use crate::history::Document;

/// A move of the hand: the backend draws the value now and the document holds it, outside the history. An edit
/// that cannot be previewed is left for [`commit`]; whether it was shown.
pub fn drag(app: &App, document: &mut Document, op: VjOp) -> xhape_project::Result<bool> {
    if !op.is_preview() {
        return Ok(false);
    }
    app.vj_preview(op.clone())?;
    let mut project = document.project().clone();
    vj::apply(&mut project, op, String::new)?;
    let active = document.active().to_owned();
    document.controlled(project, active, false);
    Ok(true)
}

/// The hand let go (or the value was typed): the edit is made and the history takes the whole gesture as one step.
pub fn commit(
    app: &App,
    document: &mut Document,
    op: VjOp,
    gesture: bool,
) -> xhape_project::Result<()> {
    let state = app.vj_edit(Some(document.project().clone()), op)?;
    if gesture {
        document.controlled(state.project, state.active, true);
    } else {
        document.apply(state.project, state.active);
    }
    Ok(())
}
