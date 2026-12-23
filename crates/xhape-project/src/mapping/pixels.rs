//! Pixel mapping: a slice whose part of the picture is also sent to LEDs over DMX, a pixel for each cell of a grid
//! laid over it. This module is the setting, which DMX channel each pixel takes and the colour it is given; the
//! thread that sends them is the app's (`xhape-app/src/video/pixels.rs`). What a fixture is, its [`PixelShape`], can
//! be kept by name and used by many slices (see [`super::Fixture`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::*;
use crate::{DmxProtocol, MAX_UNIVERSE, ProjectError, Result, UNIVERSE_SIZE};

/// Most pixels across or down a slice, and most in all.
pub const MAX_PIXEL_SIDE: u16 = 512;
pub const MAX_PIXELS: usize = 8192;
/// The most the colours can be bent, see [`PixelMap::gamma`].
pub const MAX_PIXEL_GAMMA: f32 = 3.0;
/// Most channels with a fixed value before the pixels, and as many after them.
pub const MAX_EXTRAS: usize = 32;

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
    /// With an amber lamp, which takes the light red and green share as amber does.
    Rgba,
    Rgbwa,
    /// One white lamp, as bright as the colour is.
    White,
}

impl PixelOrder {
    /// The channels of a pixel.
    pub fn channels(self) -> u16 {
        match self {
            Self::Rgbwa => 5,
            Self::Rgbw | Self::Grbw | Self::Rgba => 4,
            Self::White => 1,
            _ => 3,
        }
    }

    /// `[r, g, b]` as the values of the pixel's channels, of which the first [`Self::channels`] count.
    fn values(self, [r, g, b]: [u8; 3]) -> [u8; 5] {
        let white = r.min(g).min(b);
        match self {
            Self::Rgb => [r, g, b, 0, 0],
            Self::Rbg => [r, b, g, 0, 0],
            Self::Grb => [g, r, b, 0, 0],
            Self::Gbr => [g, b, r, 0, 0],
            Self::Brg => [b, r, g, 0, 0],
            Self::Bgr => [b, g, r, 0, 0],
            Self::Rgbw => [r - white, g - white, b - white, white, 0],
            Self::Grbw => [g - white, r - white, b - white, white, 0],
            Self::Rgba => {
                let ([r, g, b], amber) = without_amber([r, g, b]);
                [r, g, b, amber, 0]
            }
            Self::Rgbwa => {
                let ([r, g, b], amber) = without_amber([r - white, g - white, b - white]);
                [r, g, b, white, amber]
            }
            Self::White => [brightness([r, g, b]), 0, 0, 0, 0],
        }
    }

    /// The colour the lamps show when they are sent `colour`.
    fn lit(self, colour: [u8; 3]) -> [u8; 3] {
        match self {
            Self::White => [brightness(colour); 3],
            _ => colour,
        }
    }
}

/// Takes from a colour the light of an amber lamp, which is red with half as much green.
fn without_amber([r, g, b]: [u8; 3]) -> ([u8; 3], u8) {
    let amber = r.min(g.saturating_mul(2));
    ([r - amber, g - amber / 2, b], amber)
}

fn brightness([r, g, b]: [u8; 3]) -> u8 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)).round() as u8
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

/// A channel that is always sent the same value, as the dimmer of a fixture that has one beside its pixels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtraChannel {
    pub name: String,
    pub value: u8,
}

/// What a fixture is, wherever it hangs: its pixels, how they are wired and the channels around them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PixelShape {
    /// Pixels across and down.
    pub columns: u16,
    pub rows: u16,
    pub order: PixelOrder,
    pub start: PixelStart,
    pub wiring: PixelWiring,
    /// The power the colours are raised to, for LEDs that take light and not picture values: 1 sends them as they are.
    pub gamma: f32,
    /// The fixed channels before the first pixel and after the last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<ExtraChannel>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<ExtraChannel>,
}

impl Default for PixelShape {
    fn default() -> Self {
        Self {
            columns: 16,
            rows: 1,
            order: PixelOrder::default(),
            start: PixelStart::default(),
            wiring: PixelWiring::default(),
            gamma: 1.0,
            before: Vec::new(),
            after: Vec::new(),
        }
    }
}

/// The LEDs a slice lights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PixelMap {
    /// The project's fixture `shape` is a copy of, by id; with none the shape is the slice's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<String>,
    #[serde(flatten)]
    pub shape: PixelShape,
    pub protocol: DmxProtocol,
    /// The address or name of the receiver; nothing is sent while it is empty.
    pub host: String,
    /// The first channel it takes: the universe from 0, as Art-Net numbers them, and the channel from 1.
    pub universe: u16,
    pub channel: u16,
    /// How bright the LEDs are, 0 to 1 of the picture.
    pub level: f32,
}

impl Default for PixelMap {
    fn default() -> Self {
        Self {
            fixture: None,
            shape: PixelShape::default(),
            protocol: DmxProtocol::Artnet,
            host: String::new(),
            universe: 0,
            channel: 1,
            level: 1.0,
        }
    }
}

/// The 512 values of each universe.
pub type PixelFrames = BTreeMap<u16, [u8; UNIVERSE_SIZE as usize]>;

/// A picture of RGBA pixels, and its width and height.
pub type Rgba<'a> = (&'a [u8], (usize, usize));

/// The channels of a universe.
const SIZE: usize = UNIVERSE_SIZE as usize;

impl PixelShape {
    pub fn count(&self) -> usize {
        usize::from(self.columns) * usize::from(self.rows)
    }

    /// The channels it takes when none is skipped at the end of a universe.
    pub fn channels(&self) -> usize {
        self.count() * usize::from(self.order.channels()) + self.before.len() + self.after.len()
    }

    /// The channels that must fit in the universe it starts in: its first fixed channel, or its first pixel.
    fn first(&self) -> u16 {
        if self.before.is_empty() {
            self.order.channels()
        } else {
            1
        }
    }

    /// The column and row of pixel `index` along the wire.
    pub fn cell(&self, index: usize) -> (usize, usize) {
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

    /// Keeps the numbers in range.
    pub(super) fn tidy(&mut self) {
        self.columns = self.columns.clamp(1, MAX_PIXEL_SIDE);
        self.rows = self.rows.clamp(1, MAX_PIXEL_SIDE);
        self.gamma = if self.gamma.is_finite() {
            self.gamma.clamp(1.0, MAX_PIXEL_GAMMA)
        } else {
            1.0
        };
        for extra in self.before.iter_mut().chain(&mut self.after) {
            extra.name = extra.name.trim().chars().take(MAX_NAME).collect();
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        let invalid = |why: &str| Err(ProjectError::Invalid(format!("pixel mapping: {why}")));
        let sides = 1..=MAX_PIXEL_SIDE;
        if !(sides.contains(&self.columns) && sides.contains(&self.rows))
            || self.count() > MAX_PIXELS
        {
            return invalid("too many pixels, or none");
        }
        if !(1.0..=MAX_PIXEL_GAMMA).contains(&self.gamma) {
            return invalid("the gamma is out of range");
        }
        if self.before.len().max(self.after.len()) > MAX_EXTRAS {
            return invalid("too many fixed channels");
        }
        if self
            .before
            .iter()
            .chain(&self.after)
            .any(|extra| extra.name.chars().count() > MAX_NAME)
        {
            return invalid("the name of a fixed channel is too long");
        }
        Ok(())
    }
}

impl PixelMap {
    /// Its first channel, counted from the first of universe 0.
    fn begin(&self) -> usize {
        usize::from(self.universe) * SIZE + usize::from(self.channel) - 1
    }

    /// The first channel of pixel `index`, counted from the first of universe 0. A pixel is never split: one that does
    /// not fit in what is left of a universe starts the next.
    fn address(&self, index: usize) -> usize {
        let width = usize::from(self.shape.order.channels());
        let at = self.begin() + self.shape.before.len();
        let (universe, offset) = (at / SIZE, at % SIZE);
        let first = (SIZE - offset) / width;
        if index < first {
            return at + index * width;
        }
        let whole = SIZE / width;
        let left = index - first;
        (universe + 1 + left / whole) * SIZE + left % whole * width
    }

    /// The channel after the last pixel.
    fn after_pixels(&self) -> usize {
        self.address(self.shape.count().saturating_sub(1))
            + usize::from(self.shape.order.channels())
    }

    /// The channels it takes, counted from the first of universe 0.
    fn span(&self) -> std::ops::Range<usize> {
        self.begin()..self.after_pixels() + self.shape.after.len()
    }

    /// The last universe and channel (from 1) it takes.
    pub fn end(&self) -> (usize, usize) {
        let last = self.span().end - 1;
        (last / SIZE, last % SIZE + 1)
    }

    /// Whether both are sent to the same receiver and take some channel in common.
    fn clashes(&self, other: &Self) -> bool {
        let (a, b) = (self.span(), other.span());
        !self.host.is_empty()
            && self.protocol == other.protocol
            && self.host.eq_ignore_ascii_case(&other.host)
            && a.start < b.end
            && b.start < a.end
    }

    /// The colour of every cell, row after row from the slice's top left, as its LED is sent it (see [`Self::write`]).
    pub fn colours(&self, picture: Rgba<'_>, corners: [Point; 4]) -> Vec<[u8; 3]> {
        let columns = usize::from(self.shape.columns);
        (0..self.shape.count())
            .map(|at| {
                let colour = self.colour(picture, corners, (at % columns, at / columns));
                self.shape.order.lit(colour)
            })
            .collect()
    }

    /// Writes the colours of the part of `picture` between `corners` (its top left, top right, bottom right and
    /// bottom left) and the fixed channels into `frames`; where two maps share a channel the higher value wins. No
    /// picture is black.
    pub fn write(&self, picture: Option<Rgba<'_>>, corners: [Point; 4], frames: &mut PixelFrames) {
        let shape = &self.shape;
        let mut put = |at: usize, values: &mut dyn Iterator<Item = u8>| {
            for (at, value) in (at..).zip(values) {
                let Ok(universe) = u16::try_from(at / SIZE) else {
                    return;
                };
                let slot = &mut frames.entry(universe).or_insert([0; SIZE])[at % SIZE];
                *slot = (*slot).max(value);
            }
        };
        put(self.begin(), &mut shape.before.iter().map(|e| e.value));
        let width = usize::from(shape.order.channels());
        for index in 0..shape.count() {
            let colour = picture.map_or([0; 3], |picture| {
                self.colour(picture, corners, shape.cell(index))
            });
            let values = shape.order.values(colour);
            put(self.address(index), &mut values.into_iter().take(width));
        }
        put(
            self.after_pixels(),
            &mut shape.after.iter().map(|e| e.value),
        );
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
        let (columns, rows) = (f32::from(self.shape.columns), f32::from(self.shape.rows));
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
            (mean.powf(self.shape.gamma) * self.level * 255.0).round() as u8
        })
    }

    /// Keeps the numbers in range; a map that runs past the last universe is left to [`Self::validate`].
    pub(super) fn tidy(&mut self) {
        self.shape.tidy();
        self.universe = self.universe.min(MAX_UNIVERSE);
        self.channel = self
            .channel
            .clamp(1, UNIVERSE_SIZE + 1 - self.shape.first());
        self.level = if self.level.is_finite() {
            self.level.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.host = self.host.trim().to_owned();
    }

    pub(super) fn validate(&self) -> Result<()> {
        let invalid = |why: &str| Err(ProjectError::Invalid(format!("pixel mapping: {why}")));
        self.shape.validate()?;
        if !(1..=UNIVERSE_SIZE + 1 - self.shape.first()).contains(&self.channel) {
            return invalid("the first channel does not fit in a universe");
        }
        if self.end().0 > usize::from(MAX_UNIVERSE) {
            return invalid("the pixels run past the last universe");
        }
        if !(0.0..=1.0).contains(&self.level) {
            return invalid("the level is out of range");
        }
        if self.host.chars().any(char::is_whitespace) {
            return invalid("a host has no spaces");
        }
        Ok(())
    }
}

/// The names of the other slices that send to channels slice `id` sends to; hidden slices and screens that are off
/// send none.
pub fn channel_clashes(screens: &[VideoScreen], id: &str) -> Vec<String> {
    let sent: Vec<(&Slice, &PixelMap)> = screens
        .iter()
        .filter(|screen| screen.enabled)
        .flat_map(|screen| &screen.slices)
        .filter(|slice| !slice.hidden)
        .filter_map(|slice| Some((slice, slice.pixels.as_ref()?)))
        .collect();
    let Some((_, map)) = sent.iter().find(|(slice, _)| slice.id == id) else {
        return Vec::new();
    };
    sent.iter()
        .filter(|(slice, other)| slice.id != id && map.clashes(other))
        .map(|(slice, _)| slice.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(columns: u16, rows: u16) -> PixelMap {
        PixelMap {
            shape: PixelShape {
                columns,
                rows,
                ..PixelShape::default()
            },
            ..PixelMap::default()
        }
    }

    fn extra(value: u8) -> ExtraChannel {
        ExtraChannel {
            name: "Dimmer".into(),
            value,
        }
    }

    #[test]
    fn a_pixel_that_does_not_fit_should_start_the_next_universe() {
        let mut long = map(200, 1);
        assert_eq!(long.address(169), 507);
        assert_eq!(long.address(170), 512);
        assert_eq!(long.end(), (1, 90));
        // From channel 511 there is room for no pixel of three, which `tidy` puts right.
        long.channel = 511;
        assert!(long.validate().is_err());
        long.tidy();
        assert_eq!(long.channel, 510);
        assert_eq!((long.address(0), long.address(1)), (509, 512));
        long.shape.order = PixelOrder::Rgbw;
        long.channel = 1;
        assert_eq!(long.address(128), 512);
        long.universe = MAX_UNIVERSE;
        assert!(long.validate().is_err());
    }

    #[test]
    fn the_wire_should_run_from_its_corner_as_it_is_laid() {
        let path = |start, wiring| {
            let shape = PixelShape {
                start,
                wiring,
                ..map(3, 2).shape
            };
            (0..shape.count())
                .map(|i| shape.cell(i))
                .collect::<Vec<_>>()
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
        two.shape.order = PixelOrder::Grb;
        two.level = 0.5;
        two.channel = 4;
        let mut frames = PixelFrames::new();
        two.write(Some((&picture, (4, 1))), FULL_CORNERS, &mut frames);
        assert_eq!(&frames[&0][..10], [0, 0, 0, 0, 64, 0, 128, 128, 128, 0]);
        // Another map on the same channels keeps the higher value, and no picture is black.
        two.write(None, FULL_CORNERS, &mut frames);
        assert_eq!(frames[&0][4], 64);
        assert_eq!(
            PixelOrder::Rgbw.values([200, 120, 100]),
            [100, 20, 0, 100, 0]
        );
        assert_eq!(
            PixelOrder::Grbw.values([200, 120, 100]),
            [20, 100, 0, 100, 0]
        );
    }

    #[test]
    fn amber_and_white_lamps_should_take_the_light_they_can_give() {
        assert_eq!(PixelOrder::Rgba.values([200, 120, 10]), [0, 20, 10, 200, 0]);
        assert_eq!(
            PixelOrder::Rgbwa.values([255, 180, 80]),
            [0, 13, 0, 80, 175]
        );
        assert_eq!(PixelOrder::White.values([255; 3])[0], 255);
        assert_eq!(PixelOrder::White.lit([0, 255, 0]), [182; 3]);
    }

    #[test]
    fn fixed_channels_should_be_sent_around_the_pixels_with_or_without_a_picture() {
        let mut one = map(1, 1);
        one.channel = 510;
        one.shape.before = vec![extra(255), extra(7)];
        one.shape.after = vec![extra(9)];
        // One channel is left after the two, which a pixel does not fit in.
        assert_eq!(one.end(), (1, 4));
        assert!(one.validate().is_ok());
        let mut frames = PixelFrames::new();
        one.write(Some((&[1, 2, 3, 255], (1, 1))), FULL_CORNERS, &mut frames);
        assert_eq!(frames[&0][509..], [255, 7, 0]);
        assert_eq!(frames[&1][..5], [1, 2, 3, 9, 0]);
        let mut dark = PixelFrames::new();
        one.write(None, FULL_CORNERS, &mut dark);
        assert_eq!(
            (dark[&0][509], dark[&1][..4].to_vec()),
            (255, vec![0, 0, 0, 9])
        );
        // A fixed channel fits where a pixel would not.
        one.channel = 512;
        assert!(one.validate().is_ok());
        assert_eq!(one.end(), (1, 5));
    }

    #[test]
    fn slices_that_share_channels_of_a_receiver_should_be_told() {
        let slice = |id: &str, channel, host: &str| {
            let mut slice = support::added().remove(0);
            slice.id = id.into();
            slice.name = id.into();
            slice.pixels = Some(PixelMap {
                channel,
                host: host.into(),
                ..map(10, 1)
            });
            slice
        };
        let mut screens = screens(&[]);
        screens[0].slices = vec![
            slice("a", 1, "node"),
            slice("b", 30, "NODE"),
            slice("c", 31, "node"),
            slice("d", 1, "other"),
        ];
        assert_eq!(channel_clashes(&screens, "a"), ["b"]);
        assert_eq!(channel_clashes(&screens, "b"), ["a", "c"]);
        assert!(channel_clashes(&screens, "d").is_empty());
        screens[0].slices[0].hidden = true;
        assert_eq!(channel_clashes(&screens, "b"), ["c"]);
        assert!(channel_clashes(&screens, "a").is_empty());
    }

    #[test]
    fn the_colours_should_be_what_the_leds_are_sent_whatever_the_wiring() {
        // Half red, then white.
        let picture: Vec<u8> = [[128, 0, 0, 255], [255; 4]].concat();
        let mut two = map(2, 1);
        two.shape.start = PixelStart::TopRight;
        two.shape.order = PixelOrder::Bgr;
        two.shape.gamma = 2.0;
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
