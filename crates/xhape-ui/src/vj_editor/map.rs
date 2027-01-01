//! Map mode and the keyboard as a source on the VJ screen (plan item V7a): the marks over the controls, the click that
//! waits for a source, Escape, the keys sent to the backend, and what a controller did to the show. The backend keeps
//! the mappings and does the learning; what the marks say is `xhape_app::vj_view::map`. This forwards the intent.

use std::collections::HashMap;
use std::rc::Rc;

use i_slint_core::window::WindowInner;
use slint::ComponentHandle;
use slint::platform::Key;
use slint::winit_030::winit::keyboard::PhysicalKey;
use xhape_app::control::LinkState;
use xhape_app::vj::control::{Change, Controlled};
use xhape_app::vj_view::map::{self, Escaped, MapMode, Marks, Picked};
use xhape_engine::control::KeyMsg;
use xhape_project::vj::{Scope, Vj};
use xhape_project::vj_mapping::Source;
use xhape_project::{Project, ProjectState, VjOp};

use super::VjEditor;
use crate::MapState;
use crate::advanced::Host;
use crate::windowing::place_code;

/// What map mode keeps: the mode, the marks of the show's mappings (while it is on) and the keys that were sent as
/// down, with the modifiers they went down with, so that their release says the same.
#[derive(Default)]
pub(super) struct MapView {
    mode: MapMode,
    marks: Marks,
    down: HashMap<String, [bool; 4]>,
}

impl MapView {
    pub(super) fn on(&self) -> bool {
        self.mode.on
    }
}

/// `KeyboardEvent.code` of the key Slint reports by its text, which is how the mappings name a key: the place of
/// the key whatever the layout. A sign (`ñ`, `<`, the `!` of Shift and 1) tells no place by itself: it is `place`, where
/// the key that wrote it is.
fn code_of(text: &str, place: Option<PhysicalKey>) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    if c.is_ascii_alphabetic() {
        return Some(format!("Key{}", c.to_ascii_uppercase()));
    }
    if c.is_ascii_digit() {
        return Some(format!("Digit{c}"));
    }
    const NAMED: [(Key, &str); 13] = [
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Delete, "Delete"),
        (Key::Backspace, "Backspace"),
        (Key::Return, "Enter"),
        (Key::Tab, "Tab"),
        (Key::Insert, "Insert"),
    ];
    const FUNCTION: [Key; 12] = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    if c == ' ' {
        return Some("Space".to_owned());
    }
    NAMED
        .iter()
        .find(|(key, _)| char::from(*key) == c)
        .map(|(_, name)| (*name).to_owned())
        .or_else(|| {
            FUNCTION
                .iter()
                .position(|key| char::from(*key) == c)
                .map(|at| format!("F{}", at + 1))
        })
        // Slint names the keys that write nothing with control characters and the private use area.
        .or_else(|| {
            let sign = !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c);
            place.filter(|_| sign).and_then(place_code)
        })
}

impl VjEditor {
    fn map_global(&self) -> MapState<'_> {
        self.window.global::<MapState>()
    }

    /// Hooks the callbacks of the marks and of the bar.
    pub(super) fn wire_map(self: &Rc<Self>) {
        let state = self.map_global();
        let weak = Rc::downgrade(self);
        state.on_mark_state(move |kind, target| {
            weak.upgrade().map_or(0, |editor| {
                map::target_of(&kind, &target).map_or(0, |target| {
                    let view = editor.map.borrow();
                    view.mode.state(&view.marks, &target) as i32
                })
            })
        });
        let weak = Rc::downgrade(self);
        state.on_mark_tag(move |kind, target, wide| {
            let Some(editor) = weak.upgrade() else {
                return Default::default();
            };
            let say = |key: &str| editor.say(key);
            let with = |key: &str, value: &str| editor.say1(key, value);
            let view = editor.map.borrow();
            map::target_of(&kind, &target)
                .map(|target| view.mode.tag(&view.marks, &target, wide, &say, &with))
                .unwrap_or_default()
                .into()
        });
        let weak = Rc::downgrade(self);
        state.on_pick(move |kind, target| {
            if let (Some(editor), Some(target)) = (weak.upgrade(), map::target_of(&kind, &target)) {
                let picked = editor.map.borrow_mut().mode.pick(target);
                match picked {
                    Picked::Learn => {
                        editor.map_sync();
                        // A box of the inspector that was typed in would take the key that is being waited for.
                        editor.window.invoke_focus_keys();
                    }
                    // The knob goes on being linked: the marks show the new link once the show is drawn.
                    Picked::Link(op) => editor.edit(*op),
                    Picked::Nothing => {}
                }
            }
        });
        let weak = Rc::downgrade(self);
        state.on_clear(move |kind, target| {
            if let (Some(editor), Some(target)) = (weak.upgrade(), map::target_of(&kind, &target)) {
                editor.edit(VjOp::ClearMapping { target });
            }
        });
        let weak = Rc::downgrade(self);
        state.on_exit(move || {
            if let Some(editor) = weak.upgrade() {
                editor.map_set(false);
            }
        });
        let weak = Rc::downgrade(self);
        state.on_link_done(move || {
            if let Some(editor) = weak.upgrade() {
                editor.map.borrow_mut().mode.linking = None;
                editor.map_sync();
                editor.refresh();
            }
        });
    }

    pub(super) fn map_toggle(&self) {
        let on = self.map.borrow().mode.on;
        self.map_set(!on);
    }

    fn map_set(&self, on: bool) {
        if !self.map.borrow_mut().mode.set(on) {
            return;
        }
        if on {
            self.map_lamps();
        }
        self.map_sync();
        self.refresh();
    }

    /// Starts linking the knob `knob` of the dashboard of `scope` to the numbers that are picked, or stops it; map mode
    /// turns on.
    pub(super) fn map_link(&self, scope: Scope, knob: usize) {
        let was_on = self.map.borrow().mode.on;
        self.map.borrow_mut().mode.link(scope, knob);
        if !was_on {
            self.map_lamps();
        }
        self.map_sync();
        self.refresh();
    }

    /// Goes on linking, with the knob `knob` of `scope`.
    pub(super) fn map_link_to(&self, scope: Scope, knob: usize) {
        self.map.borrow_mut().mode.linking = Some((scope, knob));
        self.map_sync();
        self.refresh();
    }

    /// Whether a knob of the dashboard of `scope` is being linked.
    pub(super) fn map_linking(&self, scope: &Scope) -> bool {
        self.map
            .borrow()
            .mode
            .linking
            .as_ref()
            .is_some_and(|(linking, _)| linking == scope)
    }

    /// Escape leaves the wait for a source, then the mode; `false` when the mode is off and it means something else.
    fn map_escape(&self) -> bool {
        let escaped = self.map.borrow_mut().mode.escape();
        if escaped == Escaped::Nothing {
            return false;
        }
        self.map_sync();
        self.refresh();
        true
    }

    /// Takes the marks from the show's mappings again, and shows them when they differ; called as the screen is
    /// drawn, with the project it draws.
    pub(super) fn map_marks(&self, vj: &Vj) {
        let changed = {
            let mut view = self.map.borrow_mut();
            let marks = Marks::of_show(vj, view.mode.linking.as_ref());
            view.mode.on && view.marks != marks && {
                view.marks = marks;
                true
            }
        };
        if changed {
            self.map_draw(vj);
        }
    }

    /// Shows the mode, the line of the bar and the marks, and tells the backend what to learn.
    fn map_sync(&self) {
        let state = self.state.borrow();
        let vj = &state.document.project().vj;
        {
            let mut view = self.map.borrow_mut();
            view.marks = Marks::of_show(vj, view.mode.linking.as_ref());
        }
        self.map_draw(vj);
        self.app.vj_learn_set(self.map.borrow().mode.learn.clone());
        // The switch of the Mappings panel shows the mode, and the key of a dashboard knob whether it is linked.
        let (on, linking) = {
            let view = self.map.borrow();
            (view.mode.on, view.mode.linking.clone())
        };
        let mut inspector = self.inspector.borrow_mut();
        if inspector.state.map_on != on || inspector.state.linking != linking {
            inspector.state.map_on = on;
            inspector.state.linking = linking;
            inspector.changed();
        }
    }

    fn map_draw(&self, vj: &Vj) {
        let view = self.map.borrow();
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        let status = view.mode.status(vj, &say, &with);
        let global = self.map_global();
        global.set_on(view.mode.on);
        global.set_linking(view.mode.linking.is_some());
        // The head of the grid may have no room for the line: the status bar says it too.
        if view.mode.on {
            self.data().set_message(status.clone().into());
        }
        global.set_status(status.into());
        global.set_revision(global.get_revision().wrapping_add(1));
    }

    /// How the inputs of the controllers are doing, for the lamps of the bar: asked once as the mode turns on.
    fn map_lamps(&self) {
        self.background(
            |app| app.control_view(),
            |editor, view| {
                let lamp = |state: &LinkState| match state {
                    LinkState::Off => 0,
                    LinkState::Listening(_) => 1,
                    LinkState::Missing => 2,
                    LinkState::Error(_) => 3,
                };
                let global = editor.map_global();
                global.set_midi(lamp(&view.midi));
                global.set_osc(lamp(&view.osc));
                global.set_dmx(lamp(&view.artnet));
            },
        );
    }

    /// The backend learned `source` for the control that waited.
    pub fn map_learned(&self, source: Source) {
        self.map.borrow_mut().mode.heard(source);
        self.map_sync();
    }

    /// The backend refused a key the app uses: the control goes on waiting.
    pub fn map_refused(&self, source: Source) {
        self.map.borrow_mut().mode.refuse(source);
        self.map_sync();
    }

    /// What was touched could not be mapped: the control stops waiting and the status bar says why.
    pub fn map_failed(&self, why: &str) {
        self.map.borrow_mut().mode.learn = None;
        self.map_sync();
        self.data().set_message(self.told(why).into());
    }

    /// A controller changed the show: what it did is the project from now on, as one step of undo once it is over.
    pub fn controlled(self: &Rc<Self>, controlled: Controlled) {
        if controlled.document != self.document_id || !self.project_work.active() {
            return;
        }
        match controlled.change {
            Change::Moves { ops, upto } => {
                {
                    let document = &mut self.state.borrow_mut().document;
                    for op in ops {
                        if let Err(err) = document.moved(op) {
                            log::warn!("a move of a controller was refused: {err}");
                        }
                    }
                }
                self.app.vj_moves_seen(upto);
                // Drawn once by the next tick: moves that come faster than they are drawn must not queue up.
                self.moved.set(true);
            }
            Change::Rest => {
                self.state.borrow_mut().document.rest();
                self.moved.set(true);
                self.advanced_changed();
            }
            Change::Edit(edited) => {
                let ProjectState {
                    mut project,
                    active,
                    ..
                } = *edited;
                {
                    let mut state = self.state.borrow_mut();
                    let shown: &Project = state.document.project();
                    // The graphs are edited in their own window: a snapshot of the grid does not take them back.
                    if shown.meta.id == project.meta.id && shown.vj.graphs != project.vj.graphs {
                        project.vj.graphs = shown.vj.graphs.clone();
                    }
                    state.document.controlled(project, active, true);
                }
                self.after_edit();
            }
        }
    }

    // ---- Keys ----

    /// Gives the keys back to the screen when no control has the focus, or Slint would drop them: a typed value leaves
    /// it nowhere, and a control that goes away takes it along. The window calls it before each key.
    pub fn keep_keys(&self) {
        let held = WindowInner::from_pub(self.window.window())
            .focus_item
            .borrow()
            .upgrade()
            .is_some();
        if !held && !self.window.get_dialog_open() {
            self.window.invoke_focus_keys();
        }
    }

    /// A key went down. In map mode, while a control waits for a source, every key but Escape goes to the backend and
    /// is taken; outside it the keys go to the backend only when a mapping has a key as its source, and also run the
    /// app's shortcuts. `true` when the key was taken.
    pub(super) fn map_key(&self, text: &str, mods: [bool; 4], repeat: bool) -> bool {
        if text == char::from(Key::Escape).to_string() {
            return self.map_escape();
        }
        let Some(code) = code_of(text, self.place.get()) else {
            return false;
        };
        let (on, learning) = {
            let view = self.map.borrow();
            (view.mode.on, view.mode.learn.is_some())
        };
        let forward = learning
            || (!on && map::uses_keys(&self.state.borrow().document.project().vj.mappings));
        if repeat || !forward {
            return false;
        }
        self.map.borrow_mut().down.insert(code.clone(), mods);
        self.send_key(code, mods, true);
        learning
    }

    /// A key came up: it is let go with the modifiers it went down with, wherever the focus is by now.
    pub(super) fn key_released(&self, text: &str, _mods: [bool; 4]) {
        let Some(code) = code_of(text, self.place.get()) else {
            return;
        };
        let down = self.map.borrow_mut().down.remove(&code);
        if let Some(mods) = down {
            self.send_key(code, mods, false);
        }
    }

    /// The window lost the focus: every key that went down is let go, as the release would not come.
    pub(super) fn release_keys(&self) {
        let down: Vec<(String, [bool; 4])> = self.map.borrow_mut().down.drain().collect();
        for (code, mods) in down {
            self.send_key(code, mods, false);
        }
    }

    fn send_key(&self, code: String, [ctrl, alt, shift, meta]: [bool; 4], down: bool) {
        self.app.control_key(KeyMsg {
            code,
            ctrl,
            alt,
            shift,
            meta,
            down,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::winit_030::winit::keyboard::KeyCode;

    #[test]
    fn a_key_should_be_named_by_its_place() {
        assert_eq!(code_of("q", None).as_deref(), Some("KeyQ"));
        assert_eq!(code_of("Q", None).as_deref(), Some("KeyQ"));
        assert_eq!(code_of("7", None).as_deref(), Some("Digit7"));
        assert_eq!(code_of(" ", None).as_deref(), Some("Space"));
        assert_eq!(
            code_of(&char::from(Key::UpArrow).to_string(), None).as_deref(),
            Some("ArrowUp")
        );
        assert_eq!(
            code_of(&char::from(Key::F11).to_string(), None).as_deref(),
            Some("F11")
        );
        let at = |place| Some(PhysicalKey::Code(place));
        assert_eq!(
            code_of("ñ", at(KeyCode::Semicolon)).as_deref(),
            Some("Semicolon")
        );
        assert_eq!(code_of("!", at(KeyCode::Digit1)).as_deref(), Some("Digit1"));
        let shift = char::from(Key::Shift).to_string();
        assert_eq!(code_of(&shift, at(KeyCode::ShiftLeft)), None);
        assert_eq!(code_of("ñ", None), None);
        assert_eq!(code_of("ab", None), None);
        assert_eq!(code_of("", None), None);
    }
}
