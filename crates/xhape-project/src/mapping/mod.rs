//! How the video reaches the screen, like the advanced output of a media server: the picture of
//! the timeline (the composition) is cut into slices, and each slice is a rectangle of it placed on
//! the output by its four corners, which can lean it to fit a surface seen at an angle. No slices
//! is the plain output: the whole picture fitted to the screen. A slice can also have a mesh, a grid of points
//! that bends it to a curved or uneven surface, or a shape of its own: a polygon whose lines can be curved.
//!
//! A slice can fade to black towards its edges (a soft edge), so two projectors whose pictures
//! overlap blend into one; a screen's masks black out shapes of it, or everything but them.
//!
//! The output has one or more screens, each a window on a display of its own with its own slices.
//! An open project always has a main screen, even when the project does not list it. Each screen
//! remembers its display in the project.
//!
//! Every number is a fraction of a width or height, from the top left corner, so a mapping keeps
//! its shape on a screen of another resolution.

mod apply;
mod card;
mod fixture;
mod mask;
mod mesh;
mod pixels;
mod preset;
mod screen;
mod shape;
mod slice;
#[cfg(test)]
mod support;
mod transform;

pub use apply::*;
pub use card::*;
pub use fixture::*;
pub use mask::*;
pub use mesh::*;
pub use pixels::*;
pub use preset::OutputPreset;
pub use screen::*;
pub use shape::{ShapePoint, ShapeVertex, SliceShape, nearest_line};
pub use slice::*;
#[cfg(test)]
use support::added;
pub use transform::*;

/// Most slices a screen has.
pub const MAX_SLICES: usize = 64;
/// Most screens an output has.
pub const MAX_SCREENS: usize = 8;
/// Most masks a screen has, and most points of one.
pub const MAX_MASKS: usize = 8;
pub const MAX_MASK_POINTS: usize = 64;
/// The id of the screen every project has.
pub const MAIN_SCREEN: &str = "main";
/// Longest slice name, in characters.
const MAX_NAME: usize = 80;
/// Smallest side of a slice's rectangle, so it never vanishes.
const MIN_SIDE: f32 = 0.005;
/// Where a point may be, as a fraction of the picture it is on: a slice or a mask can hang off the composition and off
/// the screen, by as much as their size.
const REACH: std::ops::RangeInclusive<f32> = -1.0..=2.0;
