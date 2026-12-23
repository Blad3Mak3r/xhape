//! Sends the slices with pixel mapping to their LEDs over Art-Net or sACN (`docs/video-output.md`, Pixel mapping). One
//! thread draws the composition as the monitors do, some forty times a second and only while a visible slice of an
//! enabled screen has a receiver, and sends the universes that changed; one that has not is repeated each second, so a
//! node that lost it recovers. LEDs that are no longer mapped are put out.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use xhape_engine::dmx::DmxSink;
use xhape_project::mapping::{PixelFrames, Slice, SliceSource};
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
        let rgba = pictures[at].1.as_deref().map(|frame| {
            let side = |i: usize| usize::from(u16::from_le_bytes([frame[i], frame[i + 1]]));
            (&frame[4..], (side(0), side(2)))
        });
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
