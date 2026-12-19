//! A picture of one screen, for the colour dropper: the screen under a point is captured once and the user picks
//! a pixel of that still picture.

use xcap::Monitor;

/// A captured screen: `rgba` is `width * height` pixels of 4 bytes, row after row.
pub struct Shot {
    /// Where the screen starts on the desktop, in physical pixels.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The screen that holds the desktop point `(x, y)` (physical pixels), or none when it cannot be captured.
pub fn grab(x: i32, y: i32) -> Option<Shot> {
    let monitor = Monitor::from_point(x, y).ok()?;
    let image = monitor
        .capture_image()
        .map_err(|err| log::warn!("the screen could not be captured: {err}"))
        .ok()?;
    Some(Shot {
        x: monitor.x().ok()?,
        y: monitor.y().ok()?,
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}
