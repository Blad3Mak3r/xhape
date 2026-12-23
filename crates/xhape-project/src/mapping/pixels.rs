//! Pixel mapping: a slice whose part of the picture is also sent to LEDs over DMX, a pixel for each cell of a grid
//! laid over it. This module is the setting, which DMX channel each pixel takes and the colour it is given; the
//! thread that sends them is the app's (`xhape-app/src/video/pixels.rs`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::*;
use crate::{DmxProtocol, MAX_UNIVERSE, ProjectError, Result, UNIVERSE_SIZE};

/// Most pixels across or down a slice, and most in all.
pub const MAX_PIXEL_SIDE: u16 = 512;
pub const MAX_PIXELS: usize = 8192;
/// The most the colours can be bent, see [`PixelMap::gamma`].
pub const MAX_PIXEL_GAMMA: f32 = 3.0;

/// The order the lamps of a pixel take their channels in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PixelOrder {
    #[default]
    Rgb,
    Rbg,
    Grb,
    Gbr,
    Brg,
    Bgr,
    /// With a white lamp, which takes the light the three colours share.
    Rgbw,
    Grbw,
}

impl PixelOrder {
    /// The channels of a pixel.
    pub fn channels(self) -> u16 {
        match self {
            Self::Rgbw | Self::Grbw => 4,
            _ => 3,
        }
    }

    /// `[r, g, b]` as the values of the pixel's channels, of which the first [`Self::channels`] count.
    fn values(self, [r, g, b]: [u8; 3]) -> [u8; 4] {
        let white = r.min(g).min(b);
        match self {
            Self::Rgb => [r, g, b, 0],
            Self::Rbg => [r, b, g, 0],
            Self::Grb => [g, r, b, 0],
            Self::Gbr => [g, b, r, 0],
            Self::Brg => [b, r, g, 0],
            Self::Bgr => [b, g, r, 0],
            Self::Rgbw => [r - white, g - white, b - white, white],
            Self::Grbw => [g - white, r - white, b - white, white],
        }
    }
}

/// The corner of the slice the first pixel is in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PixelStart {
    #[default]
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

/// How the line of pixels runs from its first corner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PixelWiring {
    /// Row after row, each from the same side.
    #[default]
    Rows,
    /// Row after row, there and back.
    RowsZigzag,
    Columns,
    ColumnsZigzag,
}

/// The LEDs a slice lights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PixelMap {
    /// Pixels across and down.
    pub columns: u16,
    pub rows: u16,
    pub order: PixelOrder,
    pub start: PixelStart,
    pub wiring: PixelWiring,
    pub protocol: DmxProtocol,
    /// The address or name of the receiver; nothing is sent while it is empty.
    pub host: String,
    /// The channel of the first pixel: the universe from 0, as Art-Net numbers them, and the channel from 1.
    pub universe: u16,
    pub channel: u16,
    /// How bright the LEDs are, 0 to 1 of the picture.
    pub level: f32,
    /// The power the colours are raised to, for LEDs that take light and not picture values: 1 sends them as they are.
    pub gamma: f32,
}

impl Default for PixelMap {
    fn default() -> Self {
        Self {
            columns: 16,
            rows: 1,
            order: PixelOrder::default(),
            start: PixelStart::default(),
            wiring: PixelWiring::default(),
            protocol: DmxProtocol::Artnet,
            host: String::new(),
            universe: 0,
            channel: 1,
            level: 1.0,
            gamma: 1.0,
        }
    }
}

/// The 512 values of each universe.
pub type PixelFrames = BTreeMap<u16, [u8; UNIVERSE_SIZE as usize]>;

/// A picture of RGBA pixels, and its width and height.
pub type Rgba<'a> = (&'a [u8], (usize, usize));

impl PixelMap {
    pub fn count(&self) -> usize {
        usize::from(self.columns) * usize::from(self.rows)
    }

    /// The universe and the first channel of pixel `index`. A pixel is never split: one that does not fit in what is
    /// left of a universe starts the next.
    fn address(&self, index: usize) -> (usize, usize) {
        let size = usize::from(UNIVERSE_SIZE);
        let width = usize::from(self.order.channels());
        let offset = usize::from(self.channel) - 1;
        let first = (size - offset) / width;
        let universe = usize::from(self.universe);
        if index < first {
            return (universe, offset + index * width);
        }
        let whole = size / width;
        let left = index - first;
        (universe + 1 + left / whole, left % whole * width)
    }

    /// The last universe and channel (from 1) it takes.
    pub fn end(&self) -> (usize, usize) {
        let (universe, first) = self.address(self.count().saturating_sub(1));
        (universe, first + usize::from(self.order.channels()))
    }

    /// The column and row of pixel `index` along the wire.
    fn cell(&self, index: usize) -> (usize, usize) {
        let (columns, rows) = (usize::from(self.columns), usize::from(self.rows));
        let by_rows = matches!(self.wiring, PixelWiring::Rows | PixelWiring::RowsZigzag);
        let length = if by_rows { columns } else { rows };
        let (line, mut along) = (index / length, index % length);
        let zigzag = matches!(
            self.wiring,
            PixelWiring::RowsZigzag | PixelWiring::ColumnsZigzag
        );
        if zigzag && line % 2 == 1 {
            along = length - 1 - along;
        }
        let (mut column, mut row) = if by_rows {
            (along, line)
        } else {
            (line, along)
        };
        if matches!(self.start, PixelStart::TopRight | PixelStart::BottomRight) {
            column = columns - 1 - column;
        }
        if matches!(self.start, PixelStart::BottomLeft | PixelStart::BottomRight) {
            row = rows - 1 - row;
        }
        (column, row)
    }

    /// The colour of every cell, row after row from the slice's top left, as its LED is sent it (see [`Self::write`]).
    pub fn colours(&self, picture: Rgba<'_>, corners: [Point; 4]) -> Vec<[u8; 3]> {
        let columns = usize::from(self.columns);
        (0..self.count())
            .map(|at| self.colour(picture, corners, (at % columns, at / columns)))
            .collect()
    }

    /// Writes the colours of the part of `picture` between `corners` (its top left, top right, bottom right and
    /// bottom left) into `frames`; where two maps share a channel the higher value wins. No picture is black.
    pub fn write(&self, picture: Option<Rgba<'_>>, corners: [Point; 4], frames: &mut PixelFrames) {
        let width = usize::from(self.order.channels());
        for index in 0..self.count() {
            let colour = picture.map_or([0; 3], |picture| {
                self.colour(picture, corners, self.cell(index))
            });
            let (universe, first) = self.address(index);
            let Ok(universe) = u16::try_from(universe) else {
                return;
            };
            let slots = frames
                .entry(universe)
                .or_insert([0; UNIVERSE_SIZE as usize]);
            let values = self.order.values(colour);
            for (slot, value) in slots[first..first + width].iter_mut().zip(values) {
                *slot = (*slot).max(value);
            }
        }
    }

    /// The mean colour of a cell, bent by the map's gamma and at its level.
    fn colour(
        &self,
        (rgba, (width, height)): Rgba<'_>,
        [origin, right, _, below]: [Point; 4],
        (column, row): (usize, usize),
    ) -> [u8; 3] {
        if width == 0 || height == 0 || rgba.len() < width * height * 4 {
            return [0; 3];
        }
        let (columns, rows) = (f32::from(self.columns), f32::from(self.rows));
        // A tap for each pixel of the picture under the cell, up to 8 each way.
        let taps = |to: Point, cells: f32| {
            let across = (to.x - origin.x) * width as f32;
            let down = (to.y - origin.y) * height as f32;
            ((across.hypot(down) / cells).ceil() as usize).clamp(1, 8)
        };
        let (nu, nv) = (taps(right, columns), taps(below, rows));
        let mut sum = [0.0f32; 3];
        for j in 0..nv {
            for i in 0..nu {
                let u = (column as f32 + (i as f32 + 0.5) / nu as f32) / columns;
                let v = (row as f32 + (j as f32 + 0.5) / nv as f32) / rows;
                let x = origin.x + u * (right.x - origin.x) + v * (below.x - origin.x);
                let y = origin.y + u * (right.y - origin.y) + v * (below.y - origin.y);
                // Past the picture's edges there is nothing to show.
                if !((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)) {
                    continue;
                }
                let x = ((x * width as f32) as usize).min(width - 1);
                let y = ((y * height as f32) as usize).min(height - 1);
                let at = (y * width + x) * 4;
                // A layer or group cut alone is transparent where it draws nothing.
                let alpha = f32::from(rgba[at + 3]) / 255.0;
                for (sum, value) in sum.iter_mut().zip(&rgba[at..at + 3]) {
                    *sum += f32::from(*value) * alpha;
                }
            }
        }
        sum.map(|v| {
            let mean = v / (nu * nv) as f32 / 255.0;
            (mean.powf(self.gamma) * self.level * 255.0).round() as u8
        })
    }

    /// Keeps the numbers in range; a map that runs past the last universe is left to [`Self::validate`].
    pub(super) fn tidy(&mut self) {
        self.columns = self.columns.clamp(1, MAX_PIXEL_SIDE);
        self.rows = self.rows.clamp(1, MAX_PIXEL_SIDE);
        self.universe = self.universe.min(MAX_UNIVERSE);
        // Room for the first pixel in the universe it starts in.
        self.channel = self
            .channel
            .clamp(1, UNIVERSE_SIZE + 1 - self.order.channels());
        self.level = if self.level.is_finite() {
            self.level.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.gamma = if self.gamma.is_finite() {
            self.gamma.clamp(1.0, MAX_PIXEL_GAMMA)
        } else {
            1.0
        };
        self.host = self.host.trim().to_owned();
    }

    pub(super) fn validate(&self) -> Result<()> {
        let invalid = |why: &str| Err(ProjectError::Invalid(format!("pixel mapping: {why}")));
        let sides = 1..=MAX_PIXEL_SIDE;
        if !(sides.contains(&self.columns) && sides.contains(&self.rows))
            || self.count() > MAX_PIXELS
        {
            return invalid("too many pixels, or none");
        }
        if !(1..=UNIVERSE_SIZE + 1 - self.order.channels()).contains(&self.channel) {
            return invalid("the first channel does not fit in a universe");
        }
        if self.end().0 > usize::from(MAX_UNIVERSE) {
            return invalid("the pixels run past the last universe");
        }
        if !(0.0..=1.0).contains(&self.level) {
            return invalid("the level is out of range");
        }
        if !(1.0..=MAX_PIXEL_GAMMA).contains(&self.gamma) {
            return invalid("the gamma is out of range");
        }
        if self.host.chars().any(char::is_whitespace) {
            return invalid("a host has no spaces");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(columns: u16, rows: u16) -> PixelMap {
        PixelMap {
            columns,
            rows,
            ..PixelMap::default()
        }
    }

    #[test]
    fn a_pixel_that_does_not_fit_should_start_the_next_universe() {
        let mut long = map(200, 1);
        assert_eq!(long.address(169), (0, 507));
        assert_eq!(long.address(170), (1, 0));
        assert_eq!(long.end(), (1, 90));
        // From channel 511 there is room for no pixel of three, which `tidy` puts right.
        long.channel = 511;
        assert!(long.validate().is_err());
        long.tidy();
        assert_eq!(long.channel, 510);
        assert_eq!((long.address(0), long.address(1)), ((0, 509), (1, 0)));
        long.order = PixelOrder::Rgbw;
        long.channel = 1;
        assert_eq!(long.address(128), (1, 0));
        long.universe = MAX_UNIVERSE;
        assert!(long.validate().is_err());
    }

    #[test]
    fn the_wire_should_run_from_its_corner_as_it_is_laid() {
        let path = |start, wiring| {
            let map = PixelMap {
                start,
                wiring,
                ..map(3, 2)
            };
            (0..map.count()).map(|i| map.cell(i)).collect::<Vec<_>>()
        };
        assert_eq!(
            path(PixelStart::TopLeft, PixelWiring::Rows),
            [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]
        );
        assert_eq!(
            path(PixelStart::BottomRight, PixelWiring::RowsZigzag),
            [(2, 1), (1, 1), (0, 1), (0, 0), (1, 0), (2, 0)]
        );
        assert_eq!(
            path(PixelStart::TopRight, PixelWiring::ColumnsZigzag),
            [(2, 0), (2, 1), (1, 1), (1, 0), (0, 0), (0, 1)]
        );
    }

    #[test]
    fn each_pixel_should_take_the_mean_of_its_cell_in_the_lamps_order() {
        // Four pixels across: red, black, white, white.
        let picture: Vec<u8> = [[255, 0, 0, 255], [0, 0, 0, 255], [255; 4], [255; 4]].concat();
        let mut two = map(2, 1);
        two.order = PixelOrder::Grb;
        two.level = 0.5;
        two.channel = 4;
        let mut frames = PixelFrames::new();
        two.write(Some((&picture, (4, 1))), FULL_CORNERS, &mut frames);
        assert_eq!(&frames[&0][..10], [0, 0, 0, 0, 64, 0, 128, 128, 128, 0]);
        // Another map on the same channels keeps the higher value, and no picture is black.
        two.write(None, FULL_CORNERS, &mut frames);
        assert_eq!(frames[&0][4], 64);
        assert_eq!(PixelOrder::Rgbw.values([200, 120, 100]), [100, 20, 0, 100]);
        assert_eq!(PixelOrder::Grbw.values([200, 120, 100]), [20, 100, 0, 100]);
    }

    #[test]
    fn the_colours_should_be_what_the_leds_are_sent_whatever_the_wiring() {
        // Half red, then white.
        let picture: Vec<u8> = [[128, 0, 0, 255], [255; 4]].concat();
        let mut two = map(2, 1);
        two.start = PixelStart::TopRight;
        two.order = PixelOrder::Bgr;
        two.gamma = 2.0;
        two.level = 0.5;
        assert_eq!(
            two.colours((&picture, (2, 1)), FULL_CORNERS),
            [[32, 0, 0], [128; 3]]
        );
        let mut frames = PixelFrames::new();
        two.write(Some((&picture, (2, 1))), FULL_CORNERS, &mut frames);
        assert_eq!(frames[&0][..6], [128, 128, 128, 0, 0, 32]);
    }

    #[test]
    fn what_is_past_the_picture_should_be_dark() {
        let picture = [255u8; 4 * 4];
        let mut two = map(2, 1);
        two.level = 1.0;
        let corners = Rect {
            x: 0.5,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
        .turned_corners(0.0, 1.0);
        let mut frames = PixelFrames::new();
        two.write(Some((&picture, (2, 2))), corners, &mut frames);
        assert_eq!(frames[&two.universe][..6], [255, 255, 255, 0, 0, 0]);
    }
}
