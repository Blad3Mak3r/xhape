//! The right-click menus of the clips, the lanes, the track headers, the empty track list and the timeline tabs,
//! and where a dragged tab lands. The rows of `src/components/menus.ts` (`audioMenu`, `noteMenu`,
//! `cueTrackMenu`, `emptyMenu`, `addTracksMenu`, `timelineMenu`) and the maths of `src/timeline/reorder.ts`;
//! the window only forwards the click and draws what this answers. The rows are the generic ones of
//! [`super::rails`], so the window shows them the way it shows the menus of the rails.

use xhape_project::{
    ClipCurve, CueTrackKind, CurvePoint, ENVELOPE_MIN_DB, ENVELOPE_TICKS_PER_FRAME, EnvCurve,
    ItemOp,
};

use super::edit::{NewTrack, Request};
use super::lanes::{Item as Clip, Kind};
use super::rails::{Action, Item};

/// What a right click landed on. Frames count from the origin of the timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// A clip, note, event or order, which starts at `at`.
    Item {
        kind: Kind,
        track: String,
        id: String,
        at: u64,
        muted: bool,
        unity: bool,
        snap: bool,
        /// The point a clip would get there, as the curve, the tick of the file and the value.
        add: Option<(ClipCurve, i64, f32)>,
        /// The curves of a clip that have points.
        curves: Vec<ClipCurve>,
    },
    /// The empty part of a lane: `at` is the frame under the pointer.
    Lane {
        kind: Kind,
        track: String,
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
    /// A track header; the rows that add something do it at the playhead.
    Header {
        kind: Kind,
        track: String,
        muted: bool,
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

fn row(key: &'static str, action: Action) -> Item {
    Item::Row {
        key,
        action,
        checked: false,
    }
}

fn snap(on: bool) -> Item {
    Item::Row {
        key: "context.snap",
        action: Action::Key("toggleSnap"),
        checked: on,
    }
}

fn mute(track: &str, muted: bool) -> Item {
    row(
        if muted {
            "menu.unmuteTrack"
        } else {
            "menu.muteTrack"
        },
        Action::Edit(Request::ToggleMute {
            track: track.to_owned(),
        }),
    )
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
/// None for an audio or video lane, which holds clips.
pub fn add_action(kind: Kind, track: &str, at: u64) -> Option<Action> {
    let track = Some(track.to_owned());
    Some(match kind {
        Kind::Voice => Action::Edit(Request::AddOrder { track: track?, at }),
        Kind::Notes => Action::AddNote { track, at },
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
        Action::AddEvent { kind, .. } => here_key(*kind),
        _ => return None,
    };
    Some(row(key, action))
}

/// The rows of the curves of the clip `id`: a point where the pointer is, and taking away the ones it has.
fn curve_rows(id: &str, add: Option<(ClipCurve, i64, f32)>, curves: &[ClipCurve]) -> Vec<Item> {
    let mut rows = Vec::new();
    if let Some((of, at, value)) = add {
        let key = match of {
            ClipCurve::Volume => "envelope.addHere",
            ClipCurve::Opacity => "opacity.addHere",
        };
        let id = id.to_owned();
        rows.push(row(
            key,
            Action::Edit(Request::EnvelopeAdd { id, of, at, value }),
        ));
    }
    for &of in curves {
        let key = match of {
            ClipCurve::Volume => "envelope.remove",
            ClipCurve::Opacity => "opacity.remove",
        };
        let id = id.to_owned();
        rows.push(row(
            key,
            Action::Edit(Request::Item(ItemOp::ClearCurve { id, of })),
        ));
    }
    if !rows.is_empty() {
        rows.push(Item::Rule);
    }
    rows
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

/// The rows of the menu for a right click on `spot`.
pub fn menu(spot: &Spot) -> Vec<Item> {
    match spot {
        Spot::Item {
            kind,
            track,
            id,
            at,
            muted,
            unity,
            snap: on,
            add,
            curves,
        } => match kind {
            Kind::Audio | Kind::Video => {
                let audio = *kind == Kind::Audio;
                let mut rows = vec![
                    row("context.goToStart", Action::GoTo(*at)),
                    row("menu.split", Action::Key("split")),
                ];
                if audio {
                    rows.push(row("context.renameClip", Action::RenameClip(id.clone())));
                }
                rows.push(row("menu.renameTrack", Action::RenameTrack(track.clone())));
                rows.push(mute(track, *muted));
                if audio {
                    rows.push(reset_volume(track, *unity));
                }
                rows.push(Item::Rule);
                rows.extend(curve_rows(id, *add, curves));
                rows.extend([
                    delete_track(
                        track,
                        if audio {
                            "context.deleteSong"
                        } else {
                            "menu.deleteTrack"
                        },
                    ),
                    Item::Rule,
                    snap(*on),
                ]);
                rows
            }
            Kind::Voice => vec![
                row(
                    "voice.duplicate",
                    Action::Edit(Request::DuplicateOrder { id: id.clone() }),
                ),
                mute(track, *muted),
                Item::Rule,
                row(
                    "inspector.delete",
                    Action::Edit(Request::RemoveOrder { id: id.clone() }),
                ),
            ],
            Kind::Notes => vec![
                row("context.goToNote", Action::GoTo(*at)),
                mute(track, *muted),
                Item::Rule,
                row("context.deleteNote", Action::Key("delete")),
                Item::Rule,
                snap(*on),
            ],
            Kind::Midi | Kind::Osc | Kind::Dmx => vec![
                row("context.goToEvent", Action::GoTo(*at)),
                mute(track, *muted),
                Item::Rule,
                row("context.deleteEvent", Action::Key("delete")),
                Item::Rule,
                snap(*on),
            ],
        },
        Spot::Lane {
            kind,
            track,
            at,
            playhead,
            snap: on,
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
            Item::Off {
                key: "menu.importAudio",
            },
            Item::Rule,
            snap(*on),
        ],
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
            let [full, none] = match of {
                ClipCurve::Volume => [
                    value_row("envelope.point.full", 0.0),
                    value_row("envelope.point.none", ENVELOPE_MIN_DB),
                ],
                ClipCurve::Opacity => [
                    value_row("opacity.point.full", 1.0),
                    value_row("opacity.point.none", 0.0),
                ],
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
            let mut rows = vec![
                row(
                    "envelope.point.type",
                    Action::TypePoint {
                        id: id.clone(),
                        of: *of,
                        index: *index,
                    },
                ),
                full,
                none,
                match playhead {
                    Some(at) => row("envelope.point.playhead", to(*at, point.value)),
                    None => Item::Off {
                        key: "envelope.point.playhead",
                    },
                },
                Item::Rule,
            ];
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
            Item::Off {
                key: "menu.importAudio",
            },
            Item::Rule,
            snap(*on),
        ],
        Spot::Header {
            kind,
            track,
            muted,
            collapsed,
            unity,
            playhead,
            snap: on,
        } => {
            let rename = row("menu.renameTrack", Action::RenameTrack(track.clone()));
            let mut rows = Vec::new();
            match kind {
                Kind::Audio => {
                    rows.extend([rename, mute(track, *muted), reset_volume(track, *unity)]);
                    rows.extend([
                        Item::Rule,
                        delete_track(track, "context.deleteSong"),
                        Item::Rule,
                        snap(*on),
                    ]);
                }
                Kind::Voice => {
                    rows.extend(add_here(*kind, track, *playhead));
                    rows.extend([rename, mute(track, *muted), reset_volume(track, *unity)]);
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
                    } else {
                        rows.extend(add_here(*kind, track, *playhead));
                    }
                    rows.extend([
                        rename,
                        mute(track, *muted),
                        Item::Rule,
                        delete_track(track, "menu.deleteTrack"),
                        Item::Rule,
                        snap(*on),
                    ]);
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
            muted: false,
            unity: true,
            snap: true,
            add: None,
            curves: Vec::new(),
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

    #[test]
    fn a_clip_should_list_what_react_lists() {
        assert_eq!(
            keys(&menu(&item(Kind::Audio))),
            [
                "context.goToStart",
                "menu.split",
                "context.renameClip",
                "menu.renameTrack",
                "menu.muteTrack",
                "context.resetVolume",
                "-",
                "context.deleteSong",
                "-",
                "context.snap"
            ]
        );
        assert_eq!(
            keys(&menu(&item(Kind::Notes))),
            [
                "context.goToNote",
                "menu.muteTrack",
                "-",
                "context.deleteNote",
                "-",
                "context.snap"
            ]
        );
        assert_eq!(
            keys(&menu(&item(Kind::Voice))),
            ["voice.duplicate", "menu.muteTrack", "-", "inspector.delete"]
        );
    }

    #[test]
    fn a_video_clip_should_add_a_point_where_the_pointer_is_and_remove_its_curves() {
        let mut spot = item(Kind::Video);
        if let Spot::Item { add, curves, .. } = &mut spot {
            *add = Some((ClipCurve::Opacity, 5_000, 0.5));
            *curves = vec![ClipCurve::Opacity, ClipCurve::Volume];
        }
        let rows = menu(&spot);
        assert_eq!(
            keys(&rows),
            [
                "context.goToStart",
                "menu.split",
                "menu.renameTrack",
                "menu.muteTrack",
                "-",
                "opacity.addHere",
                "opacity.remove",
                "envelope.remove",
                "-",
                "menu.deleteTrack",
                "-",
                "context.snap"
            ]
        );
        assert!(matches!(
            &rows[5],
            Item::Row {
                action: Action::Edit(Request::EnvelopeAdd { at: 5_000, .. }),
                ..
            }
        ));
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
            muted: true,
            unity: false,
            snap: false,
            add: None,
            curves: Vec::new(),
        };
        let rows = menu(&spot);
        assert!(keys(&rows).contains(&"menu.unmuteTrack"));
        assert!(matches!(
            &rows[5],
            Item::Row { action: Action::Edit(Request::TrackGain { db, .. }), .. } if *db == 0.0
        ));
        assert!(matches!(&rows[9], Item::Row { checked: false, .. }));
    }

    #[test]
    fn a_lane_should_add_what_it_holds_where_the_pointer_is() {
        let lane = |kind| Spot::Lane {
            kind,
            track: "t".into(),
            at: 70,
            playhead: 5,
            snap: true,
        };
        assert_eq!(keys(&menu(&lane(Kind::Midi)))[0], "context.addMidiHere");
        assert_eq!(keys(&menu(&lane(Kind::Osc)))[0], "context.addOscHere");
        assert_eq!(keys(&menu(&lane(Kind::Notes)))[0], "context.addNoteHere");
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
    fn the_empty_track_list_should_add_each_kind_of_track() {
        let rows = menu(&Spot::Tracks { playhead: 0 });
        assert_eq!(
            keys(&rows),
            [
                "menu.addSong",
                "menu.addNote",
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
            &rows[4],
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
            muted: false,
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
                "menu.renameTrack",
                "menu.muteTrack",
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
