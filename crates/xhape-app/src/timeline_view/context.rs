//! The right-click menus of the clips, the lanes, the track headers, the empty track list and the timeline tabs,
//! and where a dragged tab lands. The rows of `src/components/menus.ts` (`audioMenu`, `noteMenu`,
//! `cueTrackMenu`, `emptyMenu`, `addTracksMenu`, `timelineMenu`) and the maths of `src/timeline/reorder.ts`;
//! the window only forwards the click and draws what this answers. The rows are the generic ones of
//! [`super::rails`], so the window shows them the way it shows the menus of the rails.

use xhape_project::{
    ClipCurve, CueTrackKind, CurvePoint, ENVELOPE_MIN_DB, ENVELOPE_TICKS_PER_FRAME, EnvCurve,
    ItemOp,
};

use super::clipboard::Pasteable;
use super::edit::{NewTrack, Request};
use super::lanes::{Item as Clip, Kind, Lane};
use super::rails::{Action, Item};

/// The switches of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Switches {
    pub muted: bool,
    pub solo: bool,
    pub locked: bool,
}

impl From<&Lane> for Switches {
    fn from(lane: &Lane) -> Self {
        Self {
            muted: lane.muted,
            solo: lane.solo,
            locked: lane.locked,
        }
    }
}

/// What a right click landed on. Frames count from the origin of the timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// A clip, note, event or order, which starts at `at`.
    Item {
        kind: Kind,
        track: String,
        id: String,
        at: u64,
        switches: Switches,
        unity: bool,
        snap: bool,
        /// What a clip can do there; none for the other items.
        clip: Option<ClipSpot>,
    },
    /// The empty part of a lane: `at` is the frame under the pointer.
    Lane {
        kind: Kind,
        track: String,
        switches: Switches,
        at: u64,
        playhead: u64,
        snap: bool,
    },
    /// A point of a curve of a clip: its value, its place, the curve to the next point, and removing it.
    Point {
        id: String,
        of: ClipCurve,
        index: usize,
        point: CurvePoint,
        /// Whether a point follows, for the curve to go to.
        next: bool,
        /// The playhead, in ticks of the file, when the point can go there: in the clip and between its neighbours.
        playhead: Option<u64>,
    },
    /// One of several points that are selected.
    Points,
    /// A track header; the rows that add something do it at the playhead.
    Header {
        kind: Kind,
        track: String,
        switches: Switches,
        collapsed: bool,
        unity: bool,
        playhead: u64,
        snap: bool,
    },
    /// The empty part of the clip area, under the last lane.
    Empty { playhead: u64, snap: bool },
    /// The empty part of the list of headers: where tracks are added.
    Tracks { playhead: u64 },
    /// A timeline tab. `locked` while the show plays.
    Tab {
        id: String,
        index: usize,
        count: usize,
        locked: bool,
    },
}

/// The place of a clip that was right-clicked, and what the clip has.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipSpot {
    /// The frame under the pointer, when a cut there leaves something on both sides.
    pub here: Option<u64>,
    /// Where the clip ends.
    pub end: u64,
    /// The curve of the part of the clip under the pointer.
    pub of: ClipCurve,
    /// The point it would get there: the tick of the file and the value. None where no curve is drawn.
    pub add: Option<(i64, f32)>,
    /// The curves that have points.
    pub curves: Vec<ClipCurve>,
    /// The curve drawn over the pictures.
    pub picture: ClipCurve,
}

/// The place `frame` of the clip `item`; `add` is the point it would get there.
pub fn clip_spot(
    item: &Clip,
    kind: Kind,
    frame: f64,
    add: Option<(ClipCurve, i64, f32)>,
    picture: ClipCurve,
) -> Option<ClipSpot> {
    let of = match (kind, add) {
        (_, Some((of, ..))) => of,
        (Kind::Audio, None) => ClipCurve::Volume,
        (Kind::Video, None) => picture,
        _ => return None,
    };
    let end = item.start + item.len;
    Some(ClipSpot {
        here: (frame > item.start && frame < end).then_some(frame as u64),
        end: end as u64,
        of,
        add: add.map(|(_, at, value)| (at, value)),
        curves: ClipCurve::PICTURE
            .into_iter()
            .chain([ClipCurve::Volume])
            .filter(|&of| !item.points(of).is_empty())
            .collect(),
        picture,
    })
}

fn row(key: &'static str, action: Action) -> Item {
    Item::Row {
        key,
        action,
        checked: false,
    }
}

fn on_or_off(key: &'static str, on: bool, action: Action) -> Item {
    if on {
        row(key, action)
    } else {
        Item::Off { key }
    }
}

/// Pasting what was copied, at the playhead.
fn paste_row(paste: Pasteable) -> Item {
    on_or_off("menu.paste", paste.items, Action::Key("paste"))
}

fn snap(on: bool) -> Item {
    Item::Row {
        key: "context.snap",
        action: Action::Key("toggleSnap"),
        checked: on,
    }
}

/// Mute, solo (notes have none) and lock.
fn switch_rows(kind: Kind, track: &str, on: Switches) -> Vec<Item> {
    let id = || track.to_owned();
    let mut rows = vec![row(
        if on.muted {
            "menu.unmuteTrack"
        } else {
            "menu.muteTrack"
        },
        Action::Edit(Request::ToggleMute { track: id() }),
    )];
    if kind != Kind::Notes {
        rows.push(Item::Row {
            key: "menu.soloTrack",
            action: Action::Edit(Request::Item(ItemOp::ToggleSolo { id: id() })),
            checked: on.solo,
        });
    }
    rows.push(Item::Row {
        key: "menu.lockTrack",
        action: Action::Edit(Request::Item(ItemOp::ToggleLock { id: id() })),
        checked: on.locked,
    });
    rows
}

/// A right click on an item or the lane of a locked track: what leaves it as it is.
fn locked_rows(spot: &Spot) -> Option<Vec<Item>> {
    let (kind, track, switches, snap_on, at) = match spot {
        Spot::Item {
            kind,
            track,
            switches,
            snap,
            at,
            ..
        } => (*kind, track, *switches, *snap, Some(*at)),
        Spot::Lane {
            kind,
            track,
            switches,
            snap,
            ..
        } => (*kind, track, *switches, *snap, None),
        _ => return None,
    };
    if !switches.locked {
        return None;
    }
    let mut rows = Vec::new();
    if let Some(at) = at {
        let go = match kind {
            Kind::Audio | Kind::Video => "context.goToStart",
            Kind::Notes => "context.goToNote",
            _ => "context.goToEvent",
        };
        rows.push(row(go, Action::GoTo(at)));
        if kind != Kind::Voice {
            rows.push(row("menu.copy", Action::Key("copy")));
        }
        rows.push(Item::Rule);
    }
    rows.extend(switch_rows(kind, track, switches));
    rows.extend([Item::Rule, snap(snap_on)]);
    Some(rows)
}

fn collapse(key: &'static str, track: Option<&str>, on: bool) -> Item {
    let track = track.map(str::to_owned);
    row(key, Action::Edit(Request::Collapse { track, on }))
}

/// Folding and unfolding every track of the timeline.
fn collapse_all() -> [Item; 2] {
    [
        collapse("menu.collapseAllTracks", None, true),
        collapse("menu.expandAllTracks", None, false),
    ]
}

fn reset_volume(track: &str, unity: bool) -> Item {
    if unity {
        return Item::Off {
            key: "context.resetVolume",
        };
    }
    row(
        "context.resetVolume",
        Action::Edit(Request::TrackGain {
            track: track.to_owned(),
            db: 0.0,
        }),
    )
}

fn delete_track(track: &str, key: &'static str) -> Item {
    row(
        key,
        Action::Edit(Request::RemoveTrack {
            id: track.to_owned(),
        }),
    )
}

fn cue_kind(kind: Kind) -> Option<CueTrackKind> {
    match kind {
        Kind::Midi => Some(CueTrackKind::Midi),
        Kind::Osc => Some(CueTrackKind::Osc),
        Kind::Dmx => Some(CueTrackKind::Dmx),
        _ => None,
    }
}

fn here_key(kind: CueTrackKind) -> &'static str {
    match kind {
        CueTrackKind::Midi => "context.addMidiHere",
        CueTrackKind::Osc => "context.addOscHere",
        CueTrackKind::Dmx => "context.addDmxHere",
    }
}

/// What adding to a lane of `kind` does on `track` at `at`: a note, a MIDI, OSC or DMX event, or a voice order.
/// On a video lane, a text. None for an audio lane, which holds clips.
pub fn add_action(kind: Kind, track: &str, at: u64) -> Option<Action> {
    let track = Some(track.to_owned());
    Some(match kind {
        Kind::Voice => Action::Edit(Request::AddOrder { track: track?, at }),
        Kind::Notes => Action::AddNote { track, at },
        Kind::Video => Action::AddText { track, at },
        kind => Action::AddEvent {
            kind: cue_kind(kind)?,
            track,
            at,
        },
    })
}

/// The row of [`add_action`].
fn add_here(kind: Kind, track: &str, at: u64) -> Option<Item> {
    let action = add_action(kind, track, at)?;
    let key = match &action {
        Action::Edit(_) => "voice.addOrder",
        Action::AddNote { .. } => "context.addNoteHere",
        Action::AddText { .. } => "context.addTextHere",
        Action::AddEvent { kind, .. } => here_key(*kind),
        _ => return None,
    };
    Some(row(key, action))
}

/// The words of a curve: its name, and removing it.
pub fn curve_keys(of: ClipCurve) -> (&'static str, &'static str) {
    match of {
        ClipCurve::Volume => ("envelope.title", "envelope.remove"),
        ClipCurve::Opacity => ("opacity.title", "opacity.remove"),
        ClipCurve::X => ("motion.x", "motion.x.remove"),
        ClipCurve::Y => ("motion.y", "motion.y.remove"),
        ClipCurve::Scale => ("motion.scale", "motion.scale.remove"),
        ClipCurve::Rotation => ("motion.rotation", "motion.rotation.remove"),
    }
}

/// The rows of what a clip can do where the pointer is, and with its curves.
fn clip_rows(id: &str, video: bool, clip: &ClipSpot, paste: Pasteable) -> Vec<Item> {
    let id = || id.to_owned();
    let of = clip.of;
    // Over the size or the place of the picture, the picture is what fades.
    let fading = if of.fades() { of } else { ClipCurve::Opacity };
    let here = |key: &'static str, request: &dyn Fn(u64) -> Request| match clip.here {
        Some(frame) => row(key, Action::Edit(request(frame))),
        None => Item::Off { key },
    };
    let trim = |end| {
        move |frame| Request::Trim {
            id: id(),
            video,
            end,
            frame,
        }
    };
    let fade = |out| {
        move |frame| Request::Fade {
            id: id(),
            video,
            of: fading,
            out,
            frame,
        }
    };
    let mut rows = vec![
        here("context.splitHere", &|frame| Request::Split {
            id: id(),
            video,
            frame,
        }),
        row("menu.split", Action::Key("split")),
        here("context.startHere", &trim(false)),
        here("context.endHere", &trim(true)),
        Item::Rule,
    ];
    if let Some((at, value)) = clip.add {
        let key = match of {
            ClipCurve::Volume => "envelope.addHere",
            ClipCurve::Opacity => "opacity.addHere",
            _ => "motion.addHere",
        };
        let id = id();
        rows.push(row(
            key,
            Action::Edit(Request::EnvelopeAdd { id, of, at, value }),
        ));
    }
    rows.push(here("context.fadeInHere", &fade(false)));
    rows.push(here("context.fadeOutHere", &fade(true)));
    for &of in &clip.curves {
        let key = curve_keys(of).1;
        let id = id();
        rows.push(row(
            key,
            Action::Edit(Request::Item(ItemOp::ClearCurve { id, of })),
        ));
    }
    if video {
        let shown = if of == ClipCurve::Volume {
            clip.picture
        } else {
            of
        };
        rows.push(Item::Sub {
            key: "curves.shown",
            rows: ClipCurve::PICTURE
                .map(|of| (curve_keys(of).0, Action::ShowCurve(of), of == shown))
                .to_vec(),
        });
    }
    let copy = Action::CopyCurves(id());
    rows.push(on_or_off("curves.copy", !clip.curves.is_empty(), copy));
    rows.push(on_or_off("curves.paste", paste.curves, Action::PasteCurves));
    rows.push(row("context.normalise", Action::Normalise));
    rows.push(Item::Rule);
    rows
}

/// What the track of a clip can do, in a submenu. `unity` is none for a track with no fader to reset.
fn track_rows(kind: Kind, track: &str, on: Switches, unity: Option<bool>) -> Item {
    let mut rows = vec![row(
        "menu.renameTrack",
        Action::RenameTrack(track.to_owned()),
    )];
    rows.extend(switch_rows(kind, track, on));
    if unity == Some(false) {
        rows.push(reset_volume(track, false));
    }
    let delete = if unity.is_some() {
        "context.deleteSong"
    } else {
        "menu.deleteTrack"
    };
    rows.push(delete_track(track, delete));
    Item::Sub {
        key: "menu.track",
        rows: rows
            .into_iter()
            .filter_map(|item| match item {
                Item::Row {
                    key,
                    action,
                    checked,
                } => Some((key, action, checked)),
                _ => None,
            })
            .collect(),
    }
}

/// A right click on the point `index` of a curve of `item`, with the playhead at the frame `playhead`.
pub fn point_spot(item: &Clip, of: ClipCurve, index: usize, playhead: u64) -> Option<Spot> {
    let points = item.points(of);
    let point = points.get(index)?.clone();
    let next = points.get(index + 1);
    let into = playhead as f64 - item.start;
    let tick = (into + item.offset_frames as f64) * ENVELOPE_TICKS_PER_FRAME as f64;
    let tick = tick.max(0.0) as u64;
    let after = index.checked_sub(1).is_none_or(|i| points[i].at < tick);
    let free = after && next.is_none_or(|next| tick < next.at) && tick != point.at;
    Some(Spot::Point {
        id: item.id.clone(),
        of,
        index,
        point,
        next: next.is_some(),
        playhead: (free && (0.0..=item.len).contains(&into)).then_some(tick),
    })
}

/// The rows of the menu for a right click on `spot`, with what there is to paste.
pub fn menu(spot: &Spot, paste: Pasteable) -> Vec<Item> {
    if let Some(rows) = locked_rows(spot) {
        return rows;
    }
    match spot {
        Spot::Item {
            kind,
            track,
            id,
            at,
            switches,
            unity,
            snap: on,
            clip,
        } => match kind {
            Kind::Audio | Kind::Video => {
                let audio = *kind == Kind::Audio;
                let mut rows = clip
                    .iter()
                    .flat_map(|clip| clip_rows(id, !audio, clip, paste))
                    .collect::<Vec<_>>();
                rows.push(row("context.goToStart", Action::GoTo(*at)));
                rows.push(row("context.renameClip", Action::RenameClip(id.clone())));
                rows.push(row("menu.cut", Action::Key("cut")));
                rows.push(row("menu.copy", Action::Key("copy")));
                rows.push(paste_row(paste));
                if let Some(clip) = clip {
                    let copy = ItemOp::DuplicateClip {
                        id: id.clone(),
                        at: clip.end,
                    };
                    rows.push(row(
                        "context.duplicateClip",
                        Action::Edit(Request::Item(copy)),
                    ));
                }
                rows.push(row("context.deleteClip", Action::Key("delete")));
                rows.push(Item::Rule);
                rows.push(track_rows(*kind, track, *switches, audio.then_some(*unity)));
                rows.push(snap(*on));
                rows
            }
            Kind::Voice => {
                let mut rows = vec![row(
                    "voice.duplicate",
                    Action::Edit(Request::DuplicateOrder { id: id.clone() }),
                )];
                rows.extend(switch_rows(*kind, track, *switches));
                rows.extend([
                    Item::Rule,
                    row(
                        "inspector.delete",
                        Action::Edit(Request::RemoveOrder { id: id.clone() }),
                    ),
                ]);
                rows
            }
            Kind::Notes | Kind::Midi | Kind::Osc | Kind::Dmx => {
                let (go, delete) = if *kind == Kind::Notes {
                    ("context.goToNote", "context.deleteNote")
                } else {
                    ("context.goToEvent", "context.deleteEvent")
                };
                let mut rows = vec![row(go, Action::GoTo(*at))];
                rows.extend(switch_rows(*kind, track, *switches));
                rows.extend([
                    Item::Rule,
                    row("menu.cut", Action::Key("cut")),
                    row("menu.copy", Action::Key("copy")),
                    row(delete, Action::Key("delete")),
                    Item::Rule,
                    snap(*on),
                ]);
                rows
            }
        },
        Spot::Lane {
            kind,
            track,
            at,
            playhead,
            snap: on,
            ..
        } => vec![
            add_here(*kind, track, *at).unwrap_or_else(|| {
                row(
                    "menu.addNote",
                    Action::AddNote {
                        track: None,
                        at: *playhead,
                    },
                )
            }),
            on_or_off(
                "context.pasteHere",
                paste.items,
                Action::Edit(Request::Paste { at: *at }),
            ),
            Item::Off {
                key: "menu.importAudio",
            },
            Item::Rule,
            snap(*on),
        ],
        Spot::Points => vec![row("envelope.removePoints", Action::Key("delete"))],
        Spot::Point {
            id,
            of,
            index,
            point,
            next,
            playhead,
        } => {
            let to = |at: u64, value: f32| {
                Action::Edit(Request::EnvelopeMove {
                    id: id.clone(),
                    of: *of,
                    index: *index,
                    at: at as i64,
                    value,
                })
            };
            let value_row = |key: &'static str, value: f32| Item::Row {
                key,
                action: to(point.at, value),
                checked: point.value == value,
            };
            let values = match of {
                ClipCurve::Volume => vec![
                    value_row("envelope.point.full", 0.0),
                    value_row("envelope.point.none", ENVELOPE_MIN_DB),
                ],
                ClipCurve::Opacity => vec![
                    value_row("opacity.point.full", 1.0),
                    value_row("opacity.point.none", 0.0),
                ],
                _ => vec![value_row("motion.point.untouched", of.untouched())],
            };
            let curve_row = |key: &'static str, this: EnvCurve| Item::Row {
                key,
                action: Action::Edit(Request::EnvelopeCurve {
                    id: id.clone(),
                    of: *of,
                    index: *index,
                    curve: this,
                }),
                checked: point.curve == this,
            };
            let mut rows = vec![row(
                "envelope.point.type",
                Action::TypePoint {
                    id: id.clone(),
                    of: *of,
                    index: *index,
                },
            )];
            rows.extend(values);
            rows.extend([
                match playhead {
                    Some(at) => row("envelope.point.playhead", to(*at, point.value)),
                    None => Item::Off {
                        key: "envelope.point.playhead",
                    },
                },
                Item::Rule,
            ]);
            if *next {
                rows.extend([
                    curve_row("envelope.curve.linear", EnvCurve::Linear),
                    curve_row("envelope.curve.smooth", EnvCurve::Smooth),
                    curve_row("envelope.curve.fast", EnvCurve::Fast),
                    curve_row("envelope.curve.slow", EnvCurve::Slow),
                    curve_row("envelope.curve.hold", EnvCurve::Hold),
                    Item::Rule,
                ]);
            }
            rows.push(row(
                "envelope.removePoint",
                Action::Edit(Request::EnvelopeRemove {
                    id: id.clone(),
                    of: *of,
                    index: *index,
                }),
            ));
            rows
        }
        Spot::Empty { playhead, snap: on } => vec![
            row(
                "menu.addNote",
                Action::AddNote {
                    track: None,
                    at: *playhead,
                },
            ),
            row(
                "menu.addText",
                Action::AddText {
                    track: None,
                    at: *playhead,
                },
            ),
            paste_row(paste),
            Item::Off {
                key: "menu.importAudio",
            },
            Item::Rule,
            snap(*on),
        ],
        Spot::Header {
            kind,
            track,
            switches,
            collapsed,
            unity,
            playhead,
            snap: on,
        } => {
            let rename = row("menu.renameTrack", Action::RenameTrack(track.clone()));
            let mut rows = Vec::new();
            match kind {
                Kind::Audio => {
                    rows.push(rename);
                    rows.extend(switch_rows(*kind, track, *switches));
                    rows.push(reset_volume(track, *unity));
                    rows.extend([
                        Item::Rule,
                        delete_track(track, "context.deleteSong"),
                        Item::Rule,
                        snap(*on),
                    ]);
                }
                Kind::Voice => {
                    rows.extend(add_here(*kind, track, *playhead));
                    rows.push(rename);
                    rows.extend(switch_rows(*kind, track, *switches));
                    rows.push(reset_volume(track, *unity));
                    rows.extend([
                        Item::Rule,
                        delete_track(track, "menu.deleteTrack"),
                        Item::Rule,
                        snap(*on),
                    ]);
                }
                _ => {
                    // A note or an event at the playhead, for a track that holds them.
                    if *kind == Kind::Notes {
                        rows.push(row(
                            "menu.addNote",
                            Action::AddNote {
                                track: Some(track.clone()),
                                at: *playhead,
                            },
                        ));
                    } else if *kind == Kind::Video {
                        rows.push(row(
                            "menu.addText",
                            Action::AddText {
                                track: Some(track.clone()),
                                at: *playhead,
                            },
                        ));
                    } else {
                        rows.extend(add_here(*kind, track, *playhead));
                    }
                    rows.push(rename);
                    rows.extend(switch_rows(*kind, track, *switches));
                    rows.extend([
                        Item::Rule,
                        delete_track(track, "menu.deleteTrack"),
                        Item::Rule,
                        snap(*on),
                    ]);
                }
            }
            if switches.locked {
                for item in &mut rows {
                    let Item::Row { key, action, .. } = item else {
                        continue;
                    };
                    let edits = matches!(
                        action,
                        Action::AddNote { .. }
                            | Action::AddText { .. }
                            | Action::AddEvent { .. }
                            | Action::Edit(Request::AddOrder { .. } | Request::RemoveTrack { .. })
                    );
                    if edits {
                        *item = Item::Off { key };
                    }
                }
            }
            let one = if *collapsed {
                "menu.expandTrack"
            } else {
                "menu.collapseTrack"
            };
            rows.extend([Item::Rule, collapse(one, Some(track), !collapsed)]);
            rows.extend(collapse_all());
            rows
        }
        Spot::Tracks { playhead } => [
            Item::Off {
                key: "menu.addSong",
            },
            row(
                "menu.addNote",
                Action::AddNote {
                    track: None,
                    at: *playhead,
                },
            ),
            row(
                "menu.addText",
                Action::AddText {
                    track: None,
                    at: *playhead,
                },
            ),
            row("voice.addTrack", Action::AddTrack(NewTrack::Voice)),
            row("menu.addMidiTrack", Action::AddTrack(NewTrack::Midi)),
            row("menu.addOscTrack", Action::AddTrack(NewTrack::Osc)),
            row("menu.addDmxTrack", Action::AddTrack(NewTrack::Dmx)),
            Item::Rule,
        ]
        .into_iter()
        .chain(collapse_all())
        .collect(),
        Spot::Tab {
            id,
            index,
            count,
            locked,
        } => {
            let step = |key: &'static str, to: Option<usize>| match to {
                Some(to) if !locked => row(
                    key,
                    Action::Edit(Request::MoveTimeline { id: id.clone(), to }),
                ),
                _ => Item::Off { key },
            };
            vec![
                row("timeline.rename", Action::RenameTimeline(id.clone())),
                step("timeline.moveLeft", index.checked_sub(1)),
                step(
                    "timeline.moveRight",
                    (index + 1 < *count).then_some(index + 1),
                ),
                Item::Rule,
                if *count < 2 || *locked {
                    Item::Off {
                        key: "timeline.delete",
                    }
                } else {
                    row("timeline.delete", Action::RemoveTimeline(id.clone()))
                },
            ]
        }
    }
}

/// Where a dragged tab lands: its index in the order once dropped. `widths` are the tabs' widths in the current
/// order, `from` the dragged one and `dx` how far the pointer has moved. The tab goes after every other tab whose
/// middle its own middle has passed.
pub fn drop_index(widths: &[f64], from: usize, dx: f64) -> usize {
    let mut left = 0.0;
    let middles: Vec<f64> = widths
        .iter()
        .map(|width| {
            let middle = left + width / 2.0;
            left += width;
            middle
        })
        .collect();
    let Some(dragged) = middles.get(from).map(|middle| middle + dx) else {
        return from;
    };
    middles
        .iter()
        .enumerate()
        .filter(|&(index, &middle)| index != from && middle < dragged)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(spot: &Spot) -> Vec<Item> {
        super::menu(spot, Pasteable::default())
    }

    fn keys(items: &[Item]) -> Vec<&'static str> {
        items
            .iter()
            .map(|item| match item {
                Item::Row { key, .. } | Item::Off { key } | Item::Sub { key, .. } => *key,
                Item::Rule => "-",
            })
            .collect()
    }

    fn item(kind: Kind) -> Spot {
        Spot::Item {
            kind,
            track: "t".into(),
            id: "c".into(),
            at: 50,
            switches: Default::default(),
            unity: true,
            snap: true,
            clip: None,
        }
    }

    fn clip_with_curve() -> Clip {
        let point = |at, value, curve| CurvePoint { at, value, curve };
        Clip {
            id: "c".into(),
            start: 100.0,
            len: 200.0,
            offset_frames: 10,
            envelope: vec![
                point(20_000, 0.0, EnvCurve::Linear),
                point(50_000, -6.0, EnvCurve::Smooth),
                point(80_000, 0.0, EnvCurve::Linear),
            ],
            ..Clip::default()
        }
    }

    /// A right click at `frame` of the clip with a curve, on a lane of `kind`.
    fn clip_item(kind: Kind, frame: f64, add: Option<(ClipCurve, i64, f32)>) -> Spot {
        let mut spot = item(kind);
        if let Spot::Item { clip, .. } = &mut spot {
            *clip = clip_spot(&clip_with_curve(), kind, frame, add, ClipCurve::Opacity);
        }
        spot
    }

    #[test]
    fn a_video_clip_should_offer_the_curves_of_its_picture_and_fade_the_picture_from_any() {
        let item = Clip {
            len: 100.0,
            ..Clip::default()
        };
        let of = ClipCurve::X;
        let spot = clip_spot(&item, Kind::Video, 40.0, Some((of, 40_000, 0.0)), of).unwrap();
        let rows = clip_rows("c", true, &spot, Pasteable::default());
        let shown = rows.iter().find_map(|row| match row {
            Item::Sub { key, rows } if *key == "curves.shown" => Some(rows),
            _ => None,
        });
        let ticked: Vec<_> = shown.unwrap().iter().filter(|(.., on)| *on).collect();
        assert_eq!(ticked.len(), 1);
        assert_eq!(ticked[0].1, Action::ShowCurve(of));
        let fades = |row: &Item| match row {
            Item::Row {
                action: Action::Edit(Request::Fade { of, .. }),
                ..
            } => Some(*of),
            _ => None,
        };
        assert_eq!(rows.iter().find_map(fades), Some(ClipCurve::Opacity));
    }

    #[test]
    fn a_clip_should_offer_all_it_can_do_where_the_pointer_is() {
        let add = Some((ClipCurve::Volume, 60_000, -3.0));
        let rows = menu(&clip_item(Kind::Audio, 150.0, add));
        assert_eq!(
            keys(&rows),
            [
                "context.splitHere",
                "menu.split",
                "context.startHere",
                "context.endHere",
                "-",
                "envelope.addHere",
                "context.fadeInHere",
                "context.fadeOutHere",
                "envelope.remove",
                "curves.copy",
                "curves.paste",
                "context.normalise",
                "-",
                "context.goToStart",
                "context.renameClip",
                "menu.cut",
                "menu.copy",
                "menu.paste",
                "context.duplicateClip",
                "context.deleteClip",
                "-",
                "menu.track",
                "context.snap"
            ]
        );
        let requests: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                Item::Row {
                    action: Action::Edit(request),
                    ..
                } => Some(request.clone()),
                _ => None,
            })
            .collect();
        let id = || "c".to_owned();
        let trim = |end| Request::Trim {
            id: id(),
            video: false,
            end,
            frame: 150,
        };
        let split = Request::Split {
            id: id(),
            video: false,
            frame: 150,
        };
        assert_eq!(requests[..3], [split, trim(false), trim(true)]);
        // The copy goes where the clip ends.
        let copy = ItemOp::DuplicateClip { id: id(), at: 300 };
        assert_eq!(requests.last(), Some(&Request::Item(copy)));
        // On its edge there is nothing to cut.
        let edge = menu(&clip_item(Kind::Audio, 100.0, None));
        assert!(matches!(&edge[0], Item::Off { .. }));
    }

    #[test]
    fn a_locked_track_should_offer_nothing_that_edits_it() {
        let locked = Switches {
            locked: true,
            ..Default::default()
        };
        let mut spot = item(Kind::Notes);
        if let Spot::Item { switches, .. } = &mut spot {
            *switches = locked;
        }
        assert_eq!(
            keys(&menu(&spot)),
            [
                "context.goToNote",
                "menu.copy",
                "-",
                "menu.muteTrack",
                "menu.lockTrack",
                "-",
                "context.snap"
            ]
        );
    }

    #[test]
    fn a_note_and_an_order_should_list_what_they_have() {
        assert_eq!(
            keys(&menu(&item(Kind::Notes))),
            [
                "context.goToNote",
                "menu.muteTrack",
                "menu.lockTrack",
                "-",
                "menu.cut",
                "menu.copy",
                "context.deleteNote",
                "-",
                "context.snap"
            ]
        );
        assert_eq!(
            keys(&menu(&item(Kind::Voice))),
            [
                "voice.duplicate",
                "menu.muteTrack",
                "menu.soloTrack",
                "menu.lockTrack",
                "-",
                "inspector.delete"
            ]
        );
    }

    #[test]
    fn a_video_clip_should_work_on_the_curve_under_the_pointer() {
        let rows = |add| keys(&menu(&clip_item(Kind::Video, 150.0, add)));
        assert!(rows(Some((ClipCurve::Opacity, 5_000, 0.5))).contains(&"opacity.addHere"));
        assert!(rows(Some((ClipCurve::Volume, 5_000, 0.5))).contains(&"envelope.addHere"));
        let collapsed = rows(None);
        assert!(!collapsed.iter().any(|key| key.ends_with("addHere")));
        assert!(collapsed.contains(&"context.renameClip"));
    }

    #[test]
    fn a_point_of_the_envelope_should_offer_its_curves_and_to_go() {
        let clip = clip_with_curve();
        let rows = menu(&point_spot(&clip, ClipCurve::Volume, 1, 0).unwrap());
        assert_eq!(rows.len(), 12);
        let checked: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                Item::Row {
                    key, checked: true, ..
                } => Some(*key),
                _ => None,
            })
            .collect();
        assert_eq!(checked, ["envelope.curve.smooth"]);
        assert!(matches!(
            rows.last(),
            Some(Item::Row {
                action: Action::Edit(Request::EnvelopeRemove { index: 1, .. }),
                ..
            })
        ));
        // Nothing follows the last one.
        let last = menu(&point_spot(&clip, ClipCurve::Volume, 2, 0).unwrap());
        assert!(!keys(&last).iter().any(|key| key.contains(".curve.")));
    }

    #[test]
    fn a_point_should_go_to_the_playhead_only_between_its_neighbours() {
        let clip = clip_with_curve();
        let to = |index, playhead| match point_spot(&clip, ClipCurve::Volume, index, playhead) {
            Some(Spot::Point { playhead, .. }) => playhead,
            other => panic!("a point, not {other:?}"),
        };
        // The clip starts at the frame 100 and skips 10 frames of its file.
        assert_eq!(to(1, 130), Some(40_000));
        assert_eq!(to(1, 110), None, "on the point before");
        assert_eq!(to(1, 180), None, "past the one after");
        assert_eq!(to(2, 180), Some(90_000));
        assert_eq!(to(2, 400), None, "out of the clip");
        assert_eq!(to(0, 50), None, "before the clip");
    }

    #[test]
    fn a_muted_track_should_offer_to_unmute_and_a_changed_gain_to_reset() {
        let spot = Spot::Item {
            kind: Kind::Audio,
            track: "t".into(),
            id: "c".into(),
            at: 0,
            switches: Switches {
                muted: true,
                ..Default::default()
            },
            unity: false,
            snap: false,
            clip: None,
        };
        let rows = menu(&spot);
        let Some(Item::Sub { rows, .. }) = rows.iter().find(|row| {
            matches!(
                row,
                Item::Sub {
                    key: "menu.track",
                    ..
                }
            )
        }) else {
            panic!("no track submenu in {rows:?}");
        };
        assert!(rows.iter().any(|(key, ..)| *key == "menu.unmuteTrack"));
        assert!(rows.iter().any(|(_, action, _)| matches!(
            action,
            Action::Edit(Request::TrackGain { db, .. }) if *db == 0.0
        )));
    }

    #[test]
    fn a_lane_should_add_what_it_holds_where_the_pointer_is() {
        let lane = |kind| Spot::Lane {
            kind,
            switches: Default::default(),
            track: "t".into(),
            at: 70,
            playhead: 5,
            snap: true,
        };
        assert_eq!(keys(&menu(&lane(Kind::Midi)))[0], "context.addMidiHere");
        assert_eq!(keys(&menu(&lane(Kind::Osc)))[0], "context.addOscHere");
        assert_eq!(keys(&menu(&lane(Kind::Notes)))[0], "context.addNoteHere");
        assert_eq!(keys(&menu(&lane(Kind::Video)))[0], "context.addTextHere");
        assert_eq!(keys(&menu(&lane(Kind::Voice)))[0], "voice.addOrder");
        // An audio lane has nothing of its own to add: a note at the playhead.
        let rows = menu(&lane(Kind::Audio));
        assert!(matches!(
            &rows[0],
            Item::Row {
                action: Action::AddNote { track: None, at: 5 },
                ..
            }
        ));
        assert!(matches!(
            &menu(&lane(Kind::Midi))[0],
            Item::Row {
                action: Action::AddEvent { at: 70, .. },
                ..
            }
        ));
    }

    #[test]
    fn what_was_copied_should_be_offered_where_it_can_go() {
        let paste = Pasteable {
            items: true,
            curves: true,
        };
        let edits = |spot: &Spot| {
            let rows = super::menu(spot, paste);
            assert!(!rows.contains(&Item::Off { key: "menu.paste" }));
            rows
        };
        let lane = Spot::Lane {
            kind: Kind::Audio,
            switches: Default::default(),
            track: "t".into(),
            at: 70,
            playhead: 5,
            snap: true,
        };
        let here = Action::Edit(Request::Paste { at: 70 });
        assert!(edits(&lane).contains(&row("context.pasteHere", here)));
        let clip = edits(&clip_item(Kind::Audio, 150.0, None));
        assert!(clip.contains(&row("curves.paste", Action::PasteCurves)));
        assert!(clip.contains(&row("curves.copy", Action::CopyCurves("c".into()))));
    }

    #[test]
    fn the_empty_track_list_should_add_each_kind_of_track() {
        let rows = menu(&Spot::Tracks { playhead: 0 });
        assert_eq!(
            keys(&rows),
            [
                "menu.addSong",
                "menu.addNote",
                "menu.addText",
                "voice.addTrack",
                "menu.addMidiTrack",
                "menu.addOscTrack",
                "menu.addDmxTrack",
                "-",
                "menu.collapseAllTracks",
                "menu.expandAllTracks"
            ]
        );
        assert!(matches!(
            &rows[5],
            Item::Row {
                action: Action::AddTrack(NewTrack::Osc),
                ..
            }
        ));
    }

    #[test]
    fn a_header_should_offer_what_its_kind_has() {
        let header = |kind| Spot::Header {
            kind,
            track: "t".into(),
            switches: Default::default(),
            collapsed: false,
            unity: true,
            playhead: 9,
            snap: true,
        };
        assert_eq!(
            keys(&menu(&header(Kind::Audio))),
            [
                "menu.renameTrack",
                "menu.muteTrack",
                "menu.soloTrack",
                "menu.lockTrack",
                "context.resetVolume",
                "-",
                "context.deleteSong",
                "-",
                "context.snap",
                "-",
                "menu.collapseTrack",
                "menu.collapseAllTracks",
                "menu.expandAllTracks"
            ]
        );
        assert_eq!(
            keys(&menu(&header(Kind::Video))),
            [
                "menu.addText",
                "menu.renameTrack",
                "menu.muteTrack",
                "menu.soloTrack",
                "menu.lockTrack",
                "-",
                "menu.deleteTrack",
                "-",
                "context.snap",
                "-",
                "menu.collapseTrack",
                "menu.collapseAllTracks",
                "menu.expandAllTracks"
            ]
        );
        assert_eq!(keys(&menu(&header(Kind::Dmx)))[0], "context.addDmxHere");
        assert_eq!(keys(&menu(&header(Kind::Notes)))[0], "menu.addNote");
    }

    #[test]
    fn a_tab_should_not_move_past_the_ends_or_while_playing() {
        let tab = |index, count, locked| {
            menu(&Spot::Tab {
                id: "x".into(),
                index,
                count,
                locked,
            })
        };
        let rows = tab(0, 3, false);
        assert!(matches!(&rows[1], Item::Off { .. }));
        assert!(matches!(
            &rows[2],
            Item::Row {
                action: Action::Edit(Request::MoveTimeline { to: 1, .. }),
                ..
            }
        ));
        assert!(matches!(&tab(2, 3, false)[2], Item::Off { .. }));
        assert!(matches!(&tab(1, 3, true)[1], Item::Off { .. }));
        assert!(matches!(&tab(0, 1, false)[4], Item::Off { .. }));
        assert!(matches!(
            &tab(0, 2, false)[4],
            Item::Row {
                action: Action::RemoveTimeline(_),
                ..
            }
        ));
    }

    #[test]
    fn a_dragged_tab_should_land_after_the_ones_it_passed() {
        let widths = [100.0, 100.0, 100.0];
        assert_eq!(drop_index(&widths, 0, 0.0), 0);
        assert_eq!(drop_index(&widths, 0, 60.0), 0);
        assert_eq!(drop_index(&widths, 0, 110.0), 1);
        assert_eq!(drop_index(&widths, 0, 250.0), 2);
        assert_eq!(drop_index(&widths, 2, -110.0), 1);
        assert_eq!(drop_index(&widths, 2, -300.0), 0);
        assert_eq!(drop_index(&widths, 9, 10.0), 9);
    }
}
