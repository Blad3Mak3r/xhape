//! The rest of the SELECTION panel (`DmxPanel.tsx`, `VoicePanel.tsx`, `MediaFile.tsx`, the HAP and tempo buttons of
//! `Inspector.tsx`, the port picker of `CueEventPanel.tsx`, the routing state of `audio/routing.tsx`): the panels of a
//! DMX scene and of a voice order, and the rows that need what the running application knows ([`Live`]).

use std::collections::HashMap;

use xhape_core::{FrameRate, Timecode};
use xhape_project::media::{MediaItem, MediaState};
use xhape_project::operator::VoiceMode;
use xhape_project::routing::AudioAssignment;
use xhape_project::{
    Alignment, ClipCurve, CueOp, DmxChannel, DmxOp, DmxScene, MidiPortRef, OperatorOp, Project,
    Track, TrackKind, VoiceOrder, VoiceStatus, VoiceView,
};

use super::super::edit::Request;
use super::{Outcome, Panel, Row, Say, Shape, Target, delete_row, integer, route_rows, timecode};
use crate::transport::AudioRoutingState;
use xhape_engine::audio_routing::AudioRouteStatus;

/// The conversion to HAP that runs: the video, how far it is, and whether it was asked to stop.
#[derive(Debug, Clone, PartialEq)]
pub struct Converting {
    pub asset: String,
    pub percent: u64,
    pub cancelled: bool,
}

/// Work the panel asks the window to run (it reads files, the network or the audio device, so not on the UI thread).
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Take(super::Take),
    /// Speak the dialogue of the order.
    Generate(String),
    /// Take the recording of the order from a file the user picks.
    Import(String),
    Listen(String),
    StopListening,
    /// Convert the video to HAP.
    Convert(String),
    CancelConvert,
    /// Find the tempo of the audio file.
    Detect(String),
    /// Link the media to a file the user picks.
    Relink(String),
}

/// What the panel knows besides the project, read from the running application when it is built.
#[derive(Debug, Default)]
pub struct Live {
    pub takes: Option<super::Takes>,
    pub microphone: Option<String>,
    /// What the operator says of each order.
    pub views: Vec<VoiceView>,
    /// The order whose audio is being prepared.
    pub generating: Option<String>,
    /// The transport is stopped, which preparing and hearing voice audio needs.
    pub stopped: bool,
    /// The names of the MIDI ports connected now.
    pub ports: Vec<String>,
    /// The media of the project and which of it is offline.
    pub media: Vec<MediaItem>,
    /// The codec of each video, by id.
    pub codecs: HashMap<String, String>,
    /// This build can write HAP.
    pub hap: bool,
    pub converting: Option<Converting>,
    /// The audio file whose tempo is being found.
    pub detecting: Option<String>,
    /// The state of the running output; none when none runs.
    pub routing: Option<AudioRoutingState>,
    /// Edit is auditioning through the preview output.
    pub audition: bool,
    /// The point of a curve that is selected on the clip of the panel.
    pub point: Option<(ClipCurve, usize)>,
    /// The curve drawn over the pictures.
    pub picture: ClipCurve,
}

fn fact(label: String, value: impl Into<String>) -> Row {
    Row::new(Shape::Fact, "", label).value(value)
}

/// The file a linked media is: its path, and a button to relink it when it is gone.
pub(super) fn media_rows(live: &Live, id: &str, say: Say) -> Vec<Row> {
    let Some(item) = live.media.iter().find(|m| m.id == id) else {
        return Vec::new();
    };
    if item.state == MediaState::Embedded {
        return Vec::new();
    }
    let mut rows = vec![fact(
        say("media.col.path", &[]),
        item.path.clone().unwrap_or_default(),
    )];
    if item.state == MediaState::Offline {
        let mut state = fact(say("media.col.state", &[]), say("media.state.offline", &[]));
        state.fault = true;
        rows.push(state);
        rows.push(Row::new(Shape::Button, "relink", say("media.relink", &[])));
    }
    rows
}

/// The codec and the HAP conversion of a video clip.
pub(super) fn hap_rows(live: &Live, asset: &str, say: Say) -> Vec<Row> {
    let Some(codec) = live.codecs.get(asset) else {
        return Vec::new();
    };
    let mut rows = vec![fact(say("videoClip.codec", &[]), codec.clone())];
    if !live.hap || codec == "hap" || codec == "svg" {
        return rows;
    }
    match &live.converting {
        Some(run) if run.asset == asset => {
            let text = say("videoClip.hap.converting", &[&run.percent.to_string()]);
            let mut bar = Row::new(Shape::Progress, "", text.clone());
            bar.current = run.percent.min(100) as i32;
            rows.push(Row::new(Shape::Note, "", text));
            rows.push(bar);
            rows.push(
                Row::new(
                    Shape::Button,
                    "hap.cancel",
                    say("videoClip.hap.cancel", &[]),
                )
                .disabled(run.cancelled),
            );
        }
        other => {
            rows.push(
                Row::new(
                    Shape::Button,
                    "hap.convert",
                    say("videoClip.hap.convert", &[]),
                )
                .disabled(other.is_some()),
            );
            rows.push(Row::new(Shape::Note, "", say("videoClip.hap.hint", &[])));
        }
    }
    rows
}

/// The picker of the MIDI port of a track: none, the ports connected (told apart by number when they share a name)
/// and, first, the one the track names when it is not connected.
pub(super) fn port_row(
    port: Option<&MidiPortRef>,
    live: &Live,
    say: Say,
) -> (Row, Vec<Option<MidiPortRef>>) {
    let listed: Vec<MidiPortRef> = live
        .ports
        .iter()
        .enumerate()
        .map(|(at, name)| MidiPortRef {
            port_name: name.clone(),
            port_index: live.ports[..at].iter().filter(|n| *n == name).count(),
        })
        .collect();
    let mut options = vec![None];
    let mut labels = vec![say("midi.port.none", &[])];
    if let Some(port) = port.filter(|p| !listed.contains(p)) {
        options.push(Some(port.clone()));
        labels.push(say("midi.port.missing", &[&port.port_name]));
    }
    for choice in &listed {
        let shared = listed
            .iter()
            .filter(|p| p.port_name == choice.port_name)
            .count()
            > 1;
        labels.push(if shared {
            format!("{} ({})", choice.port_name, choice.port_index + 1)
        } else {
            choice.port_name.clone()
        });
        options.push(Some(choice.clone()));
    }
    let current = options.iter().position(|o| o.as_ref() == port).unwrap_or(0);
    let row = Row::new(Shape::Choice, "port", say("midi.port", &[])).choose(labels, current);
    (row, options)
}

fn status_key(status: VoiceStatus) -> &'static str {
    match status {
        VoiceStatus::Ungenerated => "voice.status.ungenerated",
        VoiceStatus::Synced => "voice.status.synced",
        VoiceStatus::Stale => "voice.status.stale",
    }
}

/// What a running output says of where a track sends its sound: a warning when that output is not ready, and the
/// changes that wait for a pause.
pub(super) fn routing_rows(
    project: &Project,
    track: &Track,
    routing: Option<&AudioRoutingState>,
    say: Say,
) -> Vec<Row> {
    let Some(routing) = routing else {
        return Vec::new();
    };
    let target = routing
        .active_tracks
        .iter()
        .find(|r| r.track_id == track.id)
        .and_then(|r| r.output.as_deref());
    let mut rows = Vec::new();
    let health = target.and_then(|id| routing.active.iter().find(|r| r.id == id));
    if let Some(health) =
        health.filter(|h| !matches!(h.status, AudioRouteStatus::Ready | AudioRouteStatus::Unused))
    {
        let key = match health.status {
            AudioRouteStatus::Missing => "routing.state.missing",
            AudioRouteStatus::Conflict => "routing.state.conflict",
            _ => "routing.state.lost",
        };
        rows.push(Row::new(Shape::Warning, "", say(key, &[])));
    }
    if routing.pending {
        let active = super::output_name(project, target, say);
        rows.push(Row::new(
            Shape::Warning,
            "",
            format!(
                "{} {}",
                say("routing.pending", &[]),
                say("routing.active", &[&active])
            ),
        ));
    }
    rows
}

/// Channels as the rows of a scene list them: the key says which one, with `.universe`, `.channel`, `.value` for a
/// cell and `.remove` for the button.
fn channel_key(channel: &DmxChannel) -> String {
    format!("ch.{}.{}", channel.universe, channel.channel)
}

impl Panel {
    pub(super) fn of_dmx(
        project: &Project,
        track: &Track,
        scene: &DmxScene,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let destinations: Vec<String> = project.output.dmx.iter().map(|d| d.id.clone()).collect();
        let mut labels = vec![say("dmx.destination.none", &[])];
        labels.extend(project.output.dmx.iter().map(|d| d.name.clone()));
        let current = match &track.kind {
            TrackKind::Dmx { destination, .. } => destination
                .as_deref()
                .and_then(|id| destinations.iter().position(|d| d == id)),
            _ => None,
        }
        .map_or(0, |at| at + 1);
        let mut rows = vec![
            Row::new(Shape::Title, "", say("dmx.title", &[])),
            Row::new(Shape::Choice, "destination", say("dmx.destination", &[]))
                .choose(labels, current)
                .note(say("dmx.destination.hint", &[])),
            Row::new(Shape::Mono, "at", say("event.at", &[]))
                .value(timecode(start + scene.at, rate)),
            Row::new(Shape::Text, "name", say("dmx.name", &[])).value(scene.name.clone()),
            Row::new(Shape::Mono, "fade", say("dmx.fade", &[]))
                .value(timecode(scene.fade, rate))
                .note(say("dmx.fade.hint", &[])),
            {
                let mut row = Row::new(Shape::Check, "release", say("dmx.release", &[]));
                row.current = i32::from(scene.release_others);
                row
            },
            Row::new(Shape::Fact, "", say("dmx.channels", &[])),
        ];
        if scene.channels.is_empty() {
            rows.push(Row::new(Shape::Note, "", say("dmx.channels.empty", &[])));
        } else {
            let mut head = Row::new(Shape::Cells, "", String::new()).disabled(true);
            head.cells = ["dmx.universe", "dmx.channel", "dmx.value"]
                .iter()
                .map(|k| say(k, &[]))
                .collect();
            rows.push(head);
            for channel in &scene.channels {
                let (u, c) = (channel.universe.to_string(), channel.channel.to_string());
                let mut row = Row::new(
                    Shape::Cells,
                    &channel_key(channel),
                    say("dmx.channel.remove", &[&c, &u]),
                );
                row.cells = vec![u, c, channel.value.to_string()];
                rows.push(row);
            }
        }
        rows.push(Row::new(
            Shape::Button,
            "ch.add",
            say("dmx.channel.add", &[]),
        ));
        rows.push(delete_row(say));
        Self {
            rows,
            target: Target::Dmx {
                id: scene.id.clone(),
                track: track.id.clone(),
                name: scene.name.clone(),
                fade: scene.fade,
                release: scene.release_others,
                channels: scene.channels.clone(),
                destinations,
            },
            rate,
            start,
        }
    }

    pub(super) fn of_order(
        project: &Project,
        track: &Track,
        order: &VoiceOrder,
        live: &Live,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let view = live.views.iter().find(|v| v.id == order.id);
        let generated = order.mode != VoiceMode::Manual;
        let busy = live.generating.is_some();
        let mut rows = vec![
            Row::new(Shape::Title, "", say("voice.order", &[])),
            Row::new(
                Shape::Note,
                "",
                say(
                    status_key(view.map_or(VoiceStatus::Ungenerated, |v| v.status)),
                    &[],
                ),
            ),
        ];
        if live.generating.as_deref() == Some(order.id.as_str()) {
            rows.push(Row::new(
                Shape::Note,
                "",
                say("voice.preparingRecording", &[]),
            ));
        }
        if view.is_some_and(|v| v.before_origin) {
            rows.push(Row::new(Shape::Warning, "", say("voice.beforeOrigin", &[])));
        }
        rows.push(
            Row::new(Shape::Area, "dialogue", say("voice.dialogue", &[]))
                .value(order.dialogue.clone()),
        );
        rows.push(
            Row::new(Shape::Choice, "mode", say("voice.orderType", &[])).choose(
                vec![
                    say("voice.typeGenerated", &[]),
                    say("voice.typeManual", &[]),
                ],
                usize::from(!generated),
            ),
        );
        if generated {
            rows.push(Row::new(
                Shape::Note,
                "",
                say("voice.pronunciationNote", &[]),
            ));
            rows.push(
                Row::new(Shape::Area, "synthesis", say("voice.synthesisText", &[]))
                    .value(order.synthesis_text.clone().unwrap_or_default()),
            );
        }
        rows.push(
            Row::new(Shape::Mono, "at", say("voice.position", &[]))
                .value(timecode(start + order.at, rate)),
        );
        rows.push(
            Row::new(Shape::Choice, "alignment", say("voice.alignment", &[])).choose(
                vec![say("voice.start", &[]), say("voice.end", &[])],
                usize::from(order.alignment == Alignment::End),
            ),
        );
        let (route, routes) = route_rows(project, track, live, say);
        rows.extend(route);
        if generated {
            let voice = view
                .and_then(|v| v.voice.clone())
                .unwrap_or_else(|| say("voice.none", &[]));
            let source = say(
                &format!("voice.source.{}", view.map_or("xhape", |v| v.source)),
                &[],
            );
            rows.push(Row::new(
                Shape::Note,
                "",
                say("voice.effective", &[&voice, &source]),
            ));
        }
        if let Some(made) = &order.generated {
            rows.push(fact(
                say("voice.generatedDialogue", &[]),
                made.dialogue.clone(),
            ));
            let origin = match made.origin {
                xhape_project::operator::RecordingOrigin::Recorded => say("voice.recorded", &[]),
                xhape_project::operator::RecordingOrigin::Imported => say("voice.imported", &[]),
                _ => made.voice.clone(),
            };
            rows.push(Row::new(Shape::Note, "", origin));
            rows.push(Row::new(Shape::Note, "", say("voice.trimNote", &[])));
            rows.push(
                Row::new(Shape::Mono, "trim.start", say("voice.trimStart", &[]))
                    .value(view.map_or("0", |v| v.trim_start_ms.as_str())),
            );
            rows.push(
                Row::new(Shape::Mono, "trim.end", say("voice.trimEnd", &[]))
                    .value(view.map_or("0", |v| v.trim_end_ms.as_str())),
            );
        }
        rows.push(Row::new(Shape::Note, "", say("voice.replaceNote", &[])));
        if !generated {
            if let Some(mic) = &live.microphone {
                rows.push(Row::new(Shape::Fact, "", say("prefs.mic", &[])).value(mic));
            } else {
                rows.push(Row::new(Shape::Note, "", say("voice.chooseMic", &[])));
            }
            rows.push(
                Row::new(Shape::Button, "record", say("voice.recordMicrophone", &[]))
                    .disabled(busy || !live.stopped || live.microphone.is_none()),
            );
            rows.push(Row::new(Shape::Note, "", say("voice.recordingNote", &[])));
            rows.push(
                Row::new(Shape::Button, "import", say("voice.importRecording", &[]))
                    .disabled(busy || !live.stopped),
            );
        } else {
            let label = if order.generated.is_some() {
                "voice.regenerate"
            } else {
                "voice.generate"
            };
            rows.push(
                Row::new(Shape::Button, "generate", say(label, &[]))
                    .disabled(busy || !live.stopped || view.is_none_or(|v| v.voice.is_none())),
            );
        }
        if !live.stopped {
            rows.push(Row::new(Shape::Note, "", say("voice.stopToGenerate", &[])));
        }
        rows.push(Row::new(Shape::Button, "retained", say("voice.recovered", &[])).disabled(busy));
        let silent = order.generated.is_none() || !live.stopped;
        rows.push(Row::new(Shape::Button, "listen", say("voice.listen", &[])).disabled(silent));
        rows.push(
            Row::new(Shape::Button, "listen.stop", say("voice.stopListen", &[])).disabled(silent),
        );
        rows.push(Row::new(
            Shape::Button,
            "duplicate",
            say("voice.duplicate", &[]),
        ));
        rows.push(Row::new(Shape::Button, "add", say("voice.addOrder", &[])));
        rows.push(delete_row(say));
        Self {
            rows,
            target: Target::Order {
                id: order.id.clone(),
                track: track.id.clone(),
                at: order.at,
                routes,
            },
            rate,
            start,
        }
    }

    /// The text of a field of a DMX scene or a voice order was typed.
    pub(super) fn commit_more(&self, key: &str, text: &str, say: Say) -> Outcome {
        let bad = |key: &str| Outcome::Invalid(say(key, &[]));
        let frames = || Timecode::parse_frames(text, self.rate);
        match &self.target {
            Target::Dmx {
                id,
                name,
                fade,
                release,
                channels,
                ..
            } => {
                let scene = |name: String, fade: u64| {
                    Outcome::Edit(Request::Dmx(DmxOp::SetScene {
                        id: id.clone(),
                        name,
                        fade,
                        release_others: *release,
                    }))
                };
                match key {
                    "at" => match frames() {
                        Some(frame) => Outcome::Edit(Request::Cue(CueOp::MoveEvent {
                            id: id.clone(),
                            at: frame.saturating_sub(self.start),
                        })),
                        None => bad("field.timecodeInvalid"),
                    },
                    "name" => scene(text.to_owned(), *fade),
                    "fade" => match frames() {
                        Some(fade) => scene(name.clone(), fade),
                        None => bad("field.timecodeInvalid"),
                    },
                    _ => {
                        let Some((from, cell)) = key.strip_prefix("ch.").and_then(|k| {
                            let (place, cell) = k.rsplit_once('.')?;
                            let (u, c) = place.split_once('.')?;
                            let from = channels.iter().find(|ch| {
                                ch.universe.to_string() == u && ch.channel.to_string() == c
                            })?;
                            Some((from, cell))
                        }) else {
                            return Outcome::Nothing;
                        };
                        let Some(typed) = integer(text) else {
                            return bad("field.integerInvalid");
                        };
                        let mut next = *from;
                        let fit = match cell {
                            "universe" => u16::try_from(typed).map(|n| next.universe = n).is_ok(),
                            "channel" => u16::try_from(typed).map(|n| next.channel = n).is_ok(),
                            "value" => u8::try_from(typed).map(|n| next.value = n).is_ok(),
                            _ => return Outcome::Nothing,
                        };
                        if !fit {
                            return bad("field.integerInvalid");
                        }
                        if next == *from {
                            return Outcome::Nothing;
                        }
                        Outcome::Edit(Request::Dmx(DmxOp::SetChannel {
                            id: id.clone(),
                            from_universe: from.universe,
                            from_channel: from.channel,
                            universe: next.universe,
                            channel: next.channel,
                            value: next.value,
                        }))
                    }
                }
            }
            Target::Order { id, .. } => {
                let edit = |dialogue, at| {
                    Outcome::Edit(Request::Operator(OperatorOp::EditOrder {
                        id: id.clone(),
                        dialogue,
                        at,
                        alignment: None,
                    }))
                };
                let trim = |start: bool| {
                    let text = Some(text.trim().to_owned());
                    let (start_ms, end_ms) = if start { (text, None) } else { (None, text) };
                    Outcome::Edit(Request::Operator(OperatorOp::SetTrim {
                        id: id.clone(),
                        start_ms,
                        end_ms,
                    }))
                };
                match key {
                    "dialogue" => edit(Some(text.to_owned()), None),
                    "synthesis" => Outcome::Edit(Request::Operator(OperatorOp::SetPronunciation {
                        id: id.clone(),
                        text: text.to_owned(),
                    })),
                    "at" => match frames() {
                        Some(frame) => edit(None, Some(frame.saturating_sub(self.start))),
                        None => bad("voice.positionInvalid"),
                    },
                    "trim.start" => trim(true),
                    "trim.end" => trim(false),
                    _ => Outcome::Nothing,
                }
            }
            _ => Outcome::Nothing,
        }
    }

    /// A choice of a list of a DMX scene or a voice order was made.
    pub(super) fn pick_more(&self, key: &str, index: usize) -> Outcome {
        match (&self.target, key) {
            (
                Target::Dmx {
                    track,
                    destinations,
                    ..
                },
                "destination",
            ) => Outcome::Edit(Request::Dmx(DmxOp::SetDestination {
                track_id: track.clone(),
                destination: index
                    .checked_sub(1)
                    .and_then(|at| destinations.get(at))
                    .cloned(),
            })),
            (Target::Order { id, .. }, "mode") => {
                Outcome::Edit(Request::Operator(OperatorOp::SetMode {
                    id: id.clone(),
                    mode: if index == 0 {
                        VoiceMode::Generated
                    } else {
                        VoiceMode::Manual
                    },
                }))
            }
            (Target::Order { id, .. }, "alignment") => {
                Outcome::Edit(Request::Operator(OperatorOp::EditOrder {
                    id: id.clone(),
                    dialogue: None,
                    at: None,
                    alignment: Some(if index == 0 {
                        Alignment::Start
                    } else {
                        Alignment::End
                    }),
                }))
            }
            (Target::Order { track, routes, .. }, "route") => {
                let output = match index {
                    0 => AudioAssignment::Inherit,
                    1 => AudioAssignment::Silent,
                    n => match routes.get(n - 2) {
                        Some(id) => AudioAssignment::Output { id: id.clone() },
                        None => return Outcome::Nothing,
                    },
                };
                Outcome::Edit(Request::Assign {
                    track: track.clone(),
                    output,
                })
            }
            _ => Outcome::Nothing,
        }
    }

    /// A button of a DMX scene or a voice order was pressed, or its switch flipped.
    pub(super) fn press_more(&self, key: &str, on: bool) -> Outcome {
        match &self.target {
            Target::Dmx {
                id,
                release,
                name,
                fade,
                ..
            } => match key {
                "release" => Outcome::Edit(Request::Dmx(DmxOp::SetScene {
                    id: id.clone(),
                    name: name.clone(),
                    fade: *fade,
                    release_others: on,
                })),
                "ch.add" => Outcome::Edit(Request::Dmx(DmxOp::AddChannel { id: id.clone() })),
                "delete" => Outcome::Delete,
                _ => {
                    let _ = release;
                    let Some((u, c)) = key
                        .strip_prefix("ch.")
                        .and_then(|k| k.strip_suffix(".remove"))
                        .and_then(|k| k.split_once('.'))
                    else {
                        return Outcome::Nothing;
                    };
                    match (u.parse(), c.parse()) {
                        (Ok(universe), Ok(channel)) => {
                            Outcome::Edit(Request::Dmx(DmxOp::RemoveChannel {
                                id: id.clone(),
                                universe,
                                channel,
                            }))
                        }
                        _ => Outcome::Nothing,
                    }
                }
            },
            Target::Order { id, track, at, .. } => match key {
                "record" => Outcome::Run(Job::Take(super::Take::Record(id.clone()))),
                "retained" => Outcome::Run(Job::Take(super::Take::List(id.clone()))),
                "generate" => Outcome::Run(Job::Generate(id.clone())),
                "import" => Outcome::Run(Job::Import(id.clone())),
                "listen" => Outcome::Run(Job::Listen(id.clone())),
                "listen.stop" => Outcome::Run(Job::StopListening),
                "duplicate" => Outcome::Edit(Request::DuplicateOrder { id: id.clone() }),
                "add" => Outcome::Edit(Request::AddOrder {
                    track: track.clone(),
                    at: *at,
                }),
                "delete" => Outcome::Edit(Request::RemoveOrder { id: id.clone() }),
                _ => Outcome::Nothing,
            },
            _ => Outcome::Nothing,
        }
    }
}
