//! Sends the slices with pixel mapping to their LEDs over Art-Net or sACN (`docs/video-output.md`, Pixel mapping). One
//! thread draws the composition as the monitors do, some forty times a second and only while a visible slice of an
//! enabled screen has a receiver, and sends the universes that changed; one that has not is repeated each second, so a
//! node that lost it recovers. LEDs that are no longer mapped are put out.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use xhape_engine::dmx::DmxSink;
use xhape_project::mapping::{PixelFrames, PixelMap, Point, Rgba, Slice, SliceSource};
use xhape_project::{DmxDestination, DmxProtocol};

use super::output::{Scope, composition_size};
use crate::App;

const TICK: Duration = Duration::from_millis(25);
/// How long to wait when nothing is mapped.
const IDLE: Duration = Duration::from_millis(250);
const KEEPALIVE: Duration = Duration::from_secs(1);
/// How long to wait before trying a receiver that failed again.
const RETRY: Duration = Duration::from_secs(2);

/// A receiver: how it is spoken to, and where it is.
type Address = (DmxProtocol, String);

/// The mapped slices of the open project, and whether the video output is on.
fn mapped(app: &App) -> Vec<Slice> {
    app.session()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .video_screens()
        .into_iter()
        .filter(|screen| screen.enabled)
        .flat_map(|screen| screen.slices)
        .filter(|slice| !slice.hidden && slice.pixels.as_ref().is_some_and(|p| !p.host.is_empty()))
        .collect()
}

/// The picture a slice cuts, as the monitors draw it: its size as two little-endian u16, then RGBA.
fn picture(app: &App, source: &SliceSource) -> Option<Vec<u8>> {
    let output = app.video_output();
    if output.is_disabled() {
        return None;
    }
    let scope = match source {
        SliceSource::Composition => None,
        SliceSource::Layer(id) => Some(Scope::Layer(id.clone())),
        SliceSource::Group(id) => Some(Scope::Group(id.clone())),
    };
    let alone = scope.and_then(|scope| output.scoped(app, &scope).ok());
    // A source that is gone cuts the composition, as on the screens.
    alone
        .filter(|frame| frame.len() > 4)
        .or_else(|| output.composition(app).ok().flatten())
        .filter(|frame| frame.len() > 4)
}

/// A packed picture as its pixels and its size.
fn unpack(frame: &[u8]) -> Rgba<'_> {
    let side = |i: usize| usize::from(u16::from_le_bytes([frame[i], frame[i + 1]]));
    (&frame[4..], (side(0), side(2)))
}

/// The longer side of the picture of [`leds`].
const LEDS_SIDE: f32 = 1280.0;
/// A cell as narrow as this is drawn whole; a wider one keeps a dark gap around it, a part of its side.
const SOLID: f32 = 4.0;
const GAP: f32 = 0.12;

/// The LEDs of the visible slices of `screen` in the colours they are sent, each where it takes its colour from the
/// composition: a picture as the monitors pack them, clear outside the slices. For setting up, it does not ask for a
/// receiver or for the screen to be on.
pub(crate) fn leds(app: &App, screen: &str) -> Vec<u8> {
    let slices: Vec<Slice> = app
        .session()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .video_screens()
        .into_iter()
        .filter(|s| s.id == screen)
        .flat_map(|s| s.slices)
        .filter(|slice| !slice.hidden && slice.pixels.is_some())
        .collect();
    if slices.is_empty() {
        return Vec::new();
    }
    let (width, height) = composition_size(app.session(), app.video_probes());
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = LEDS_SIDE / width.max(height);
    let size = [width, height].map(|side| ((side * scale).round() as usize).max(1));
    let mut rgba = vec![0; size[0] * size[1] * 4];
    for slice in &slices {
        let Some(map) = &slice.pixels else { continue };
        let corners = slice.input.turned_corners(slice.rotation, width / height);
        let frame = picture(app, &slice.source);
        let colours = match frame.as_deref() {
            Some(frame) => map.colours(unpack(frame), corners),
            None => vec![[0; 3]; map.shape.count()],
        };
        paint(&mut rgba, size, map, corners, &colours);
    }
    let mut packed = Vec::with_capacity(rgba.len() + 4);
    for side in size {
        packed.extend_from_slice(&(side as u16).to_le_bytes());
    }
    packed.extend_from_slice(&rgba);
    packed
}

/// Draws the cells of `map` between `corners` on `rgba`, in their `colours`.
fn paint(
    rgba: &mut [u8],
    [width, height]: [usize; 2],
    map: &PixelMap,
    corners: [Point; 4],
    colours: &[[u8; 3]],
) {
    let at = corners.map(|p| (p.x * width as f32, p.y * height as f32));
    let [origin, right, _, below] = at;
    let (across, down) = (
        (right.0 - origin.0, right.1 - origin.1),
        (below.0 - origin.0, below.1 - origin.1),
    );
    let (long, tall) = (across.0.hypot(across.1), down.0.hypot(down.1));
    if long < 1.0 || tall < 1.0 {
        return;
    }
    let (columns, rows) = (f32::from(map.shape.columns), f32::from(map.shape.rows));
    // How far along `axis` a place is, in cells, and whether it is in the gap at the side of one.
    let cell = |d: (f32, f32), axis: (f32, f32), length: f32, cells: f32| {
        let along = (d.0 * axis.0 + d.1 * axis.1) / (length * length);
        (0.0..1.0).contains(&along).then(|| {
            let place = along * cells;
            let inside = place.fract();
            let gap = length / cells > SOLID && !(GAP..=1.0 - GAP).contains(&inside);
            (place as usize, gap)
        })
    };
    let span = |side: fn(&(f32, f32)) -> f32, limit: usize| {
        let low = at.iter().map(side).fold(f32::INFINITY, f32::min);
        let high = at.iter().map(side).fold(f32::NEG_INFINITY, f32::max);
        (low.max(0.0) as usize).min(limit)..(high.max(0.0).ceil() as usize).min(limit)
    };
    for y in span(|p| p.1, height) {
        for x in span(|p| p.0, width) {
            let d = (x as f32 + 0.5 - origin.0, y as f32 + 0.5 - origin.1);
            let (Some((column, side)), Some((row, end))) =
                (cell(d, across, long, columns), cell(d, down, tall, rows))
            else {
                continue;
            };
            let index = row.min(usize::from(map.shape.rows) - 1) * usize::from(map.shape.columns)
                + column.min(usize::from(map.shape.columns) - 1);
            let [r, g, b] = if side || end { [16; 3] } else { colours[index] };
            let to = (y * width + x) * 4;
            rgba[to..to + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
}

/// What every receiver is to show now.
fn frames(app: &App, slices: &[Slice]) -> BTreeMap<Address, PixelFrames> {
    let (width, height) = composition_size(app.session(), app.video_probes());
    let aspect = width as f32 / height.max(1) as f32;
    let mut pictures: Vec<(&SliceSource, Option<Vec<u8>>)> = Vec::new();
    let mut all: BTreeMap<Address, PixelFrames> = BTreeMap::new();
    for slice in slices {
        let Some(map) = &slice.pixels else { continue };
        let at = pictures
            .iter()
            .position(|(source, _)| **source == slice.source)
            .unwrap_or_else(|| {
                pictures.push((&slice.source, picture(app, &slice.source)));
                pictures.len() - 1
            });
        let rgba = pictures[at].1.as_deref().map(unpack);
        map.write(
            rgba,
            slice.input.turned_corners(slice.rotation, aspect),
            all.entry((map.protocol, map.host.clone())).or_default(),
        );
    }
    all
}

/// A receiver with its socket and what it was last sent.
#[derive(Default)]
struct Target {
    sink: Option<DmxSink>,
    retry_at: Option<Instant>,
    sent: BTreeMap<u16, ([u8; 512], Instant)>,
}

/// The universes of `sent` and `now` to send: those that changed or are due again, and those that are gone, black.
fn due(
    sent: &BTreeMap<u16, ([u8; 512], Instant)>,
    now: &PixelFrames,
    at: Instant,
) -> Vec<(u16, [u8; 512])> {
    let changed = now
        .iter()
        .filter(|(universe, values)| {
            sent.get(universe)
                .is_none_or(|(last, when)| last != *values || at - *when >= KEEPALIVE)
        })
        .map(|(universe, values)| (*universe, *values));
    let gone = sent
        .keys()
        .filter(|universe| !now.contains_key(universe))
        .map(|universe| (*universe, [0; 512]));
    changed.chain(gone).collect()
}

impl Target {
    fn show(&mut self, (protocol, host): &Address, now: &PixelFrames) {
        if self.sink.is_none() {
            if self.retry_at.is_some_and(|at| Instant::now() < at) || now.is_empty() {
                return;
            }
            let destination = DmxDestination {
                id: host.clone(),
                name: host.clone(),
                protocol: *protocol,
                host: host.clone(),
            };
            match DmxSink::connect(&destination) {
                Ok(sink) => {
                    log::info!("pixel mapping: sending to {host}");
                    self.sent.clear();
                    self.sink = Some(sink);
                }
                Err(err) => {
                    log::warn!("pixel mapping: cannot reach {err}");
                    self.retry_at = Some(Instant::now() + RETRY);
                    return;
                }
            }
        }
        let Some(sink) = self.sink.as_mut() else {
            return;
        };
        let at = Instant::now();
        let due = due(&self.sent, now, at);
        if due
            .iter()
            .any(|(universe, values)| !sink.send(*universe, values))
        {
            log::warn!("pixel mapping: a universe to {host} was not sent");
            self.sink = None;
            self.retry_at = Some(at + RETRY);
            return;
        }
        self.sent.retain(|universe, _| now.contains_key(universe));
        self.sent.extend(
            due.into_iter()
                .filter(|(universe, _)| now.contains_key(universe))
                .map(|(universe, values)| (universe, (values, at))),
        );
    }
}

/// Starts the thread, which runs for as long as the app does.
pub(crate) fn start(app: &Arc<App>) {
    let weak = Arc::downgrade(app);
    let _ = thread::Builder::new()
        .name("xhape-pixels".into())
        .spawn(move || {
            let mut targets: HashMap<Address, Target> = HashMap::new();
            loop {
                let started = Instant::now();
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let slices = mapped(&app);
                let mut now = if slices.is_empty() {
                    BTreeMap::new()
                } else {
                    frames(&app, &slices)
                };
                drop(app);
                for address in now.keys() {
                    if !targets.contains_key(address) {
                        targets.insert(address.clone(), Target::default());
                    }
                }
                targets.retain(|address, target| {
                    let frames = now.remove(address);
                    target.show(address, frames.as_ref().unwrap_or(&PixelFrames::new()));
                    frames.is_some()
                });
                let every = if slices.is_empty() { IDLE } else { TICK };
                thread::sleep(
                    every
                        .saturating_sub(started.elapsed())
                        .max(Duration::from_millis(5)),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::mapping::{PixelShape, Rect};

    #[test]
    fn the_leds_should_be_painted_where_their_cells_are_with_a_gap_between_them() {
        let map = PixelMap {
            shape: PixelShape {
                columns: 2,
                rows: 1,
                ..PixelShape::default()
            },
            ..PixelMap::default()
        };
        let corners = Rect {
            x: 0.5,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        }
        .turned_corners(0.0, 4.0);
        let mut rgba = vec![0; 40 * 10 * 4];
        paint(
            &mut rgba,
            [40, 10],
            &map,
            corners,
            &[[255, 0, 0], [0, 0, 255]],
        );
        let at = |x: usize| <[u8; 4]>::try_from(&rgba[(5 * 40 + x) * 4..][..4]).unwrap();
        assert_eq!(at(10), [0; 4], "clear outside the slice");
        assert_eq!(at(25), [255, 0, 0, 255]);
        assert_eq!(at(30), [16, 16, 16, 255], "the gap");
        assert_eq!(at(35), [0, 0, 255, 255]);
    }

    #[test]
    fn a_universe_is_sent_when_it_changes_or_is_due_and_put_out_when_it_goes() {
        let start = Instant::now();
        let mut now = PixelFrames::new();
        now.insert(0, [1; 512]);
        now.insert(1, [2; 512]);
        assert_eq!(due(&BTreeMap::new(), &now, start).len(), 2);
        let sent: BTreeMap<_, _> = [(0, ([1; 512], start)), (1, ([9; 512], start))].into();
        let next = |now: &PixelFrames, after| {
            due(&sent, now, start + after)
                .into_iter()
                .map(|(universe, values)| (universe, values[0]))
                .collect::<Vec<_>>()
        };
        assert_eq!(next(&now, TICK), [(1, 2)]);
        assert_eq!(next(&now, KEEPALIVE), [(0, 1), (1, 2)]);
        now.remove(&1);
        assert_eq!(next(&now, TICK), [(1, 0)]);
    }
}
