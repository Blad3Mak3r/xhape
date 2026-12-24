//! The view model of the timeline (plan item C6): what the editor window draws of a timeline at a zoom
//! and a scroll, worked out here and only handed to the toolkit. Nothing in this module knows Slint.
//!
//! - [`blocks`]: the fades, the envelope and the handles drawn over a clip.
//! - [`scale`]: time to pixels, the ticks of the ruler and the graticule.
//! - [`lanes`]: the tracks with their items sorted, and the pool of slots of the items in view.
//! - [`tiles`]: the waveforms and thumbnails over clip blocks, drawn on the CPU.
//! - [`marks`]: markers, regions, tempo changes, loops and waits.
//! - [`rails`]: editing the marks, loops and waits with the pointer, their popovers and menus.
//! - [`context`]: the right-click menus of the clips, lanes, headers and tabs, and where a dragged tab lands.
//! - [`edit`]: what a press hits, the picks of a box, and the magnet of a drag.
//! - [`inspector`]: the rows of the SELECTION panel, what a typed or picked value means, and the edit it asks of.
//! - [`follow`]: the scroll that keeps the playhead in view while playing.
//! - [`meter`]: the fader taper and the segments of a level meter.

pub mod blocks;
pub mod clipboard;
pub mod context;
pub mod edit;
pub mod follow;
pub mod inspector;
pub mod lanes;
pub mod marks;
mod media;
pub mod meter;
pub mod rails;
pub mod scale;
pub mod tiles;
