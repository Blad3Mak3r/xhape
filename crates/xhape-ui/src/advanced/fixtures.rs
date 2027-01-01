//! The fixtures stage of the Advanced Output window: the drawing of the LED fixture that is shown, and the fixtures
//! kept on this computer.

use std::rc::Rc;

use xhape_app::vj_view::advanced::fixture::Preview;
use xhape_app::vj_view::advanced::{Added, After, LibraryOp, Request};
use xhape_project::mapping::{Fixture, FixtureOp, PixelShape, SavedFixture, Size};

use super::{AdvancedOutput, AoData, AoGrip, AoMark, Host, Inner, grid_path, path};

/// The size of the drawing, a unit for each pixel; without a fixture it is that of a new one's picture.
pub(super) fn size(fixture: Option<&Fixture>) -> Size {
    fixture.map_or(
        Size {
            width: 16.0,
            height: 9.0,
        },
        |fixture| Size {
            width: f32::from(fixture.shape.columns),
            height: f32::from(fixture.shape.rows),
        },
    )
}

impl<E: Host> AdvancedOutput<E> {
    /// Draws the fixture in the place of the picture and of the shapes over it.
    pub(super) fn draw_fixture(&self, data: &AoData<'_>, fixture: Option<&Fixture>, aspect: f32) {
        self.models.blocks.set_vec(Vec::new());
        self.models.shapes.set_vec(Vec::new());
        self.models.marks.set_vec(Vec::new());
        data.set_frame_path(Default::default());
        data.set_guides_path(Default::default());
        let Some(preview) = fixture.map(|fixture| Preview::of(&fixture.shape)) else {
            self.models.grips.set_vec(Vec::new());
            self.models.labels.set_vec(Vec::new());
            data.set_grid_path(Default::default());
            data.set_wire_path(Default::default());
            return;
        };
        let cell = (
            1.0 / f32::from(preview.columns),
            1.0 / f32::from(preview.rows),
        );
        data.set_cell_w(cell.0);
        data.set_cell_h(cell.1);
        data.set_grid_path(grid_path(cell, aspect).into());
        data.set_wire_path(path(&preview.wire, false, aspect).into());
        // The square of the first point of a shape marks where the wire starts.
        let first = preview.wire.first().map(|at| AoGrip {
            x: at.x,
            y: at.y,
            side: 9.0,
            kind: 2,
            selected: false,
            first: true,
            curved: false,
        });
        self.models
            .grips
            .set_vec(first.into_iter().collect::<Vec<_>>());
        self.models.labels.set_vec(
            preview
                .labels
                .into_iter()
                .map(|(at, name)| AoMark {
                    x: at.x,
                    y: at.y,
                    name: name.into(),
                })
                .collect::<Vec<_>>(),
        );
    }

    pub(super) fn add_fixture(self: &Rc<Self>) {
        self.edit(
            Request::Fixture(FixtureOp::Add {
                name: None,
                shape: PixelShape::default(),
            }),
            After::Last(Added::Fixture),
        );
    }

    /// Reads the fixtures kept on this computer; one that cannot be read shows why.
    pub(super) fn load_library(&self) {
        let library = self.app.video_fixture_library();
        self.keep_library(&mut self.inner.borrow_mut(), library);
    }

    fn keep_library(
        &self,
        inner: &mut Inner,
        library: xhape_project::Result<xhape_project::mapping::FixtureLibrary>,
    ) {
        match library {
            Ok(library) => {
                inner.message.clear();
                inner.library = library.fixtures;
            }
            Err(err) => {
                log::warn!("the fixture library: {err}");
                inner.message = self.told(&err.to_string());
            }
        }
    }

    pub(super) fn edit_library(self: &Rc<Self>, op: LibraryOp) {
        let library = self.app.video_fixture_library_edit(|library| match op {
            LibraryOp::Save(fixture) => library.put(fixture),
            LibraryOp::Remove(name) => library.remove(&name),
        });
        self.keep_library(&mut self.inner.borrow_mut(), library);
        self.draw();
    }
}

/// The fixtures kept on this computer, as the window holds them.
pub(super) type Library = Vec<SavedFixture>;
