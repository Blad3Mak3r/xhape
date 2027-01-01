//! The Advanced Output (plan item V6b): the screens with their slices and masks, the composition or one screen in
//! the middle, and the properties of what is picked. This is what the window keeps (what the middle shows, what
//! is picked, the tool, a drag in progress) and what it makes of the project; the window draws it and says what
//! the user did. The maths of a drag is the backend's (`xhape_project::mapping`); the selection rules, the
//! hit-testing and the rows are here, with no toolkit.

use xhape_project::mapping::{
    Fixture, MAIN_SCREEN, MappingOp, MappingTransform, MaskOp, Point, Size, VideoScreen,
};

use crate::video::VideoOutputStatus;

pub mod canvas;
pub mod fixture;
pub mod gesture;
pub mod points;
pub mod props;
pub mod select;
pub mod tools;
mod viewport;
pub mod words;

pub use canvas::{Canvas, Handle, Hit};
use gesture::{Draft, Gesture};
pub use points::Pointer;
pub use props::{Added, After, Body, Context, Key, LibraryOp, Outcome, Request, Row, images, rows};
pub use select::{Kind, Selection, Surface};
pub use tools::{Mode, Number, Stage, Switch, Tools};
pub use viewport::Navigation;
pub use words::{Arg, Word};

/// What a row of the tree of screens is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Screen,
    Slice,
    Mask,
    /// The keys that add a slice or a mask to the current screen.
    Adds,
    Fixture,
}

/// A row of the tree: a screen, then its slices and masks, and the keys that add to the current one.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    pub kind: RowKind,
    pub screen: String,
    pub id: String,
    pub name: String,
    pub hidden: bool,
    pub selected: bool,
    /// A screen that outputs.
    pub on: bool,
    /// A screen whose window is open.
    pub open: bool,
}

/// What a release of a drag asks of the backend.
pub struct Commit {
    pub screen: String,
    pub transform: MappingTransform,
}

pub struct Advanced {
    pub stage: Stage,
    pub screen: String,
    /// The fixture the fixtures stage shows, by id.
    pub fixture: String,
    pub selection: Selection,
    pub mode: Mode,
    pub tools: Tools,
    gesture: Option<Gesture>,
    draft: Option<Draft>,
    /// The test pattern shows on the outputs where there is no picture.
    pub pattern: bool,
}

impl Default for Advanced {
    fn default() -> Self {
        Self {
            stage: Stage::Input,
            screen: MAIN_SCREEN.into(),
            fixture: String::new(),
            selection: Selection::default(),
            mode: Mode::Move,
            tools: Tools::default(),
            gesture: None,
            draft: None,
            pattern: false,
        }
    }
}

impl Advanced {
    /// The screen the window is on, or the first when it is gone.
    pub fn current<'a>(&self, screens: &'a [VideoScreen]) -> Option<&'a VideoScreen> {
        screens
            .iter()
            .find(|s| s.id == self.screen)
            .or_else(|| screens.first())
    }

    /// The fixture of the fixtures stage, or the first when it is gone.
    pub fn current_fixture<'a>(&self, fixtures: &'a [Fixture]) -> Option<&'a Fixture> {
        fixtures
            .iter()
            .find(|f| f.id == self.fixture)
            .or_else(|| fixtures.first())
    }

    /// Shows a fixture in the fixtures stage.
    pub fn show_fixture(&mut self, id: &str) {
        self.set_stage(Stage::Fixtures);
        self.fixture = id.into();
    }

    /// The list of the fixtures, which takes the place of the screens in the fixtures stage.
    pub fn fixture_rows(&self, fixtures: &[Fixture]) -> Vec<TreeRow> {
        let current = self.current_fixture(fixtures).map(|f| f.id.as_str());
        fixtures
            .iter()
            .map(|fixture| TreeRow {
                kind: RowKind::Fixture,
                screen: String::new(),
                id: fixture.id.clone(),
                name: fixture.name.clone(),
                hidden: false,
                selected: current == Some(fixture.id.as_str()),
                on: true,
                open: false,
            })
            .collect()
    }

    /// Takes in a project that changed: what is picked that is gone is let go, as is the drag of a shape that is.
    pub fn normalize(&mut self, screens: &[VideoScreen]) {
        let Some(screen) = self.current(screens) else {
            return;
        };
        if screen.id != self.screen {
            self.screen = screen.id.clone();
            self.selection = Selection::default();
        }
        let stage = self.stage;
        self.selection
            .surfaces
            .retain(|surface| match surface.kind {
                Kind::Slice => screen.slices.iter().any(|s| s.id == surface.id),
                Kind::Mask => {
                    stage != Stage::Input && screen.masks.iter().any(|m| m.id == surface.id)
                }
            });
        let count = match self.selection.single() {
            Some(s) if s.kind == Kind::Mask => screen
                .masks
                .iter()
                .find(|m| m.id == s.id)
                .map_or(0, |m| m.points.len()),
            Some(s) => screen
                .slices
                .iter()
                .find(|x| x.id == s.id)
                // On the picture only a shape has points to pick.
                .filter(|slice| stage != Stage::Input || slice.shape.is_some())
                .map_or(0, |slice| slice.output_points().len()),
            None => 0,
        };
        self.selection.points.retain(|p| *p < count);
    }

    /// The middle shows the other stage.
    pub fn set_stage(&mut self, stage: Stage) {
        self.cancel();
        self.stage = stage;
        if stage == Stage::Input {
            self.selection.surfaces.retain(|s| s.kind == Kind::Slice);
        }
        self.selection.points.clear();
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Rotate && self.selection.points.len() == 1 {
            // A point has nothing to turn: the shape does.
            self.selection.points.clear();
        }
    }

    /// A click in the tree: `surface` of screen `screen`, or the screen alone.
    pub fn select(&mut self, screen: &str, surface: Option<Surface>, extend: bool) {
        self.cancel();
        let same = self.screen == screen;
        self.screen = screen.into();
        self.selection = match surface {
            Some(surface) => {
                if surface.kind == Kind::Mask {
                    self.stage = Stage::Output;
                }
                let base = if same {
                    self.selection.clone()
                } else {
                    Selection::default()
                };
                base.pick_surface(&surface, extend, false)
            }
            None => Selection::default(),
        };
    }

    /// The tree of the screens, with what is picked marked.
    pub fn tree(
        &self,
        screens: &[VideoScreen],
        status: Option<&VideoOutputStatus>,
    ) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        let current = self.current(screens).map(|s| s.id.as_str());
        for screen in screens {
            let on = Some(screen.id.as_str()) == current;
            let open = status
                .and_then(|s| s.screens.iter().find(|x| x.id == screen.id))
                .is_some_and(|s| s.open);
            let row = |kind, id: &str, name: &str, hidden, selected| TreeRow {
                kind,
                screen: screen.id.clone(),
                id: id.into(),
                name: name.into(),
                hidden,
                selected,
                on: screen.enabled,
                open,
            };
            rows.push(row(
                RowKind::Screen,
                &screen.id,
                &screen.name,
                !screen.enabled,
                on && self.selection.surfaces.is_empty(),
            ));
            for slice in &screen.slices {
                let selected = on && self.selection.has(&Surface::slice(&slice.id));
                rows.push(row(
                    RowKind::Slice,
                    &slice.id,
                    &slice.name,
                    slice.hidden,
                    selected,
                ));
            }
            for mask in &screen.masks {
                let selected = on && self.selection.has(&Surface::mask(&mask.id));
                rows.push(row(
                    RowKind::Mask,
                    &mask.id,
                    &mask.name,
                    mask.hidden,
                    selected,
                ));
            }
            if on {
                rows.push(row(RowKind::Adds, "", "", false, false));
            }
        }
        rows
    }

    /// What the eye of a slice or a mask asks.
    pub fn hide(row: &TreeRow) -> Option<Request> {
        match row.kind {
            RowKind::Slice => Some(Request::Mapping {
                screen: row.screen.clone(),
                op: MappingOp::SetHidden {
                    id: row.id.clone(),
                    hidden: !row.hidden,
                },
            }),
            RowKind::Mask => Some(Request::Mask {
                screen: row.screen.clone(),
                op: MaskOp::SetHidden {
                    id: row.id.clone(),
                    hidden: !row.hidden,
                },
            }),
            _ => None,
        }
    }

    /// Picks what an edit added or took away, as the edit's [`After`] says.
    pub fn after(&mut self, after: &After, screens: &[VideoScreen]) {
        match after {
            After::Nothing => {}
            After::Screen(id) => self.select(id, None, false),
            After::Clear => self.selection = Selection::default(),
            After::Points(points) => self.selection.points.clone_from(points),
            After::Last(Added::Screen) => {
                if let Some(last) = screens.last() {
                    self.select(&last.id.clone(), None, false);
                }
            }
            // The window shows it, see `show_fixture`.
            After::Last(Added::Fixture) => {}
            After::Last(added) => {
                let Some(screen) = self.current(screens) else {
                    return;
                };
                let id = screen.id.clone();
                let surface = match added {
                    Added::Slice => screen.slices.last().map(|s| Surface::slice(&s.id)),
                    _ => screen.masks.last().map(|m| Surface::mask(&m.id)),
                };
                if let Some(surface) = surface {
                    self.select(&id, Some(surface), false);
                }
            }
        }
    }

    /// The canvas of the current screen at `size` pixels, with the drag's draft in it.
    pub fn canvas(&self, screens: &[VideoScreen], size: Size) -> Option<Canvas> {
        if self.stage == Stage::Fixtures {
            return None;
        }
        let screen = self.current(screens)?;
        Some(Canvas::of(
            screen,
            self.stage,
            &self.selection,
            &self.tools,
            self.mode,
            (size.width, size.height),
            self.draft.as_ref(),
        ))
    }

    /// The rows of the properties of what is picked.
    pub fn rows(&self, ctx: &Context<'_>) -> Vec<Row> {
        if self.stage == Stage::Fixtures {
            return props::fixture_rows(self.current_fixture(ctx.fixtures), ctx);
        }
        props::rows(&self.selection, ctx)
    }

    pub fn dragging(&self) -> bool {
        self.gesture.is_some()
    }

    /// A press at `at` (0 to 1 over the picture, drawn `viewport` pixels large). Whether the drawing changed.
    pub fn press(
        &mut self,
        screens: &[VideoScreen],
        size: Size,
        at: Point,
        viewport: (f32, f32),
        shift: bool,
    ) -> bool {
        if self.gesture.is_some() {
            return false;
        }
        let Some(canvas) = self.canvas(screens, size) else {
            return false;
        };
        let screen = self
            .current(screens)
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let mut tool = self.mode;
        let mut handle = None;
        let mut grip = false;
        match canvas.hit(at, viewport) {
            // Beside the picture (the margin that lets its handles be taken) there is nothing to let go of.
            Hit::Nothing if !(0.0..=1.0).contains(&at.x) || !(0.0..=1.0).contains(&at.y) => {
                return false;
            }
            Hit::Nothing => {
                let changed = !self.selection.surfaces.is_empty();
                self.selection = Selection::default();
                return changed;
            }
            Hit::Surface(surface) => {
                self.selection = self.selection.pick_surface(&surface, shift, true);
            }
            Hit::Point(surface, index) => {
                let picked = self.selection.pick_point(&surface, index, shift);
                // Turning one point about the middle would bend the shape: it is the whole that turns.
                self.selection = if tool == Mode::Rotate && !shift && picked.points.len() == 1 {
                    self.selection.pick_surface(&surface, false, true)
                } else {
                    picked
                };
            }
            Hit::Grip(which, from, anchor) => {
                grip = true;
                tool = if matches!(which, Handle::Rotate(_)) {
                    Mode::Rotate
                } else {
                    Mode::Scale
                };
                handle = anchor.map(|anchor| (from, anchor));
            }
        }
        if shift && !grip {
            return true;
        }
        let mut gesture = Gesture::begin(
            &screen,
            self.stage,
            &self.selection,
            tool,
            viewport,
            at,
            handle,
        );
        gesture.linked = self.tools.linked;
        self.gesture = Some(gesture);
        true
    }

    /// The pointer moved to `at`. Whether the drawing changed.
    pub fn drag(&mut self, screens: &[VideoScreen], size: Size, at: Point, alt: bool) -> bool {
        let Some(gesture) = self.gesture.as_mut() else {
            return false;
        };
        if !gesture.follow(at) {
            return false;
        }
        let Some(screen) = screens.iter().find(|s| s.id == gesture.screen) else {
            return false;
        };
        let transform = gesture.transform(at, &self.tools, alt, (size.width, size.height));
        self.draft =
            transform.and_then(|t| Draft::of(screen, &t, size.width / size.height.max(1.0)));
        true
    }

    /// The pointer was let go at `at`: what to ask of the backend when it was a drag.
    pub fn release(&mut self, size: Size, at: Point, alt: bool) -> Option<Commit> {
        let gesture = self.gesture.take()?;
        self.draft = None;
        if !gesture.moved {
            return None;
        }
        let transform = gesture.transform(at, &self.tools, alt, (size.width, size.height))?;
        Some(Commit {
            screen: gesture.screen,
            transform,
        })
    }

    /// Puts a drag back. Whether there was one.
    pub fn cancel(&mut self) -> bool {
        self.draft = None;
        self.gesture.take().is_some()
    }

    /// Escape: puts a drag back, else lets go of what is picked. Whether anything changed.
    pub fn escape(&mut self) -> bool {
        if self.cancel() {
            return true;
        }
        let picked = !self.selection.surfaces.is_empty();
        self.selection = Selection::default();
        picked
    }
}

#[cfg(test)]
mod tests;
