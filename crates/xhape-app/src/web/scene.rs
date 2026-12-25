//! What the pages of the web remote draw, read from the show and the grid, and what they ask for, handed to the thread
//! that the MIDI and OSC controllers use. Words are left to the page, which is in the language of the device: a name
//! that is missing goes as the key of what to call it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::{Value, json};
use xhape_core::Timecode;
use xhape_engine::control::ControlAction;
use xhape_engine::control_in::Input;
use xhape_engine::cues::Cue;
use xhape_project::vj::{Clip, Vj, resolved};
use xhape_project::vj_mapping::{Command, Target};
use xhape_project::{Project, VideoAsset};
use xhape_web::{Action, CameraOffer, CameraRefused, Fader, Mode, Scene, Show};

use crate::App;
use crate::live_view::follow;
use crate::show::ShowState;
use crate::vj::{GridState, play_state};
use crate::vj_view::cells::swatch;
use crate::vj_view::grid::{ClipLabel, MAX_TRANSITION, clip_label, clock};

pub struct AppShow {
    app: Weak<App>,
    /// The parts that only an edit changes, with the project and the revision they were made of.
    grid: Mutex<Option<(GridKey, [String; 2])>>,
}

type GridKey = (String, u64);

/// The size of the picture of a generator.
const SKETCH: (u16, u16) = (320, 180);
/// The last bytes of a JPEG that is whole.
const JPEG_END: [u8; 2] = [0xff, 0xd9];

impl AppShow {
    pub fn new(app: &Arc<App>) -> Self {
        Self {
            app: Arc::downgrade(app),
            grid: Mutex::default(),
        }
    }

    /// The grid and its levels, made again only when the project changed.
    fn grid(&self, app: &App) -> Option<[String; 2]> {
        let session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
        let project = session.vj_project()?;
        let (id, revision) = session.recovery_revision();
        let mut held = self.grid.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(((held_id, held_revision), parts)) = &*held
            && held_id == id
            && *held_revision == revision
        {
            return Some(parts.clone());
        }
        let parts = [grid(project).to_string(), levels(&project.vj).to_string()];
        *held = Some(((id.to_owned(), revision), parts.clone()));
        Some(parts)
    }
}

impl Show for AppShow {
    fn scene(&self) -> Scene {
        let Some(app) = self.app.upgrade() else {
            return Scene::default();
        };
        if let Some([grid, levels]) = self.grid(&app) {
            let air = play_state(&app).map(|state| air(&state));
            return Scene {
                mode: Some(Mode::Vj),
                parts: vec![
                    ("grid", grid),
                    ("levels", levels),
                    ("air", air.unwrap_or_default().to_string()),
                ],
            };
        }
        let open = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .project_name()
            .map(str::to_owned);
        match (open, app.show_state()) {
            (None, _) => Scene::default(),
            (Some(_), Some(show)) => Scene {
                mode: Some(Mode::Cue),
                parts: cue_parts(&show),
            },
            // On the timeline, or live with no setlist prepared.
            (Some(name), None) => Scene {
                mode: Some(Mode::Cue),
                parts: vec![(
                    "show",
                    json!({ "ready": false, "project": name }).to_string(),
                )],
            },
        }
    }

    /// What the cell of the clip shows in Xhape: the sketch of a generator, or the picture of its video.
    fn picture(&self, clip: &str) -> Option<Vec<u8>> {
        let app = self.app.upgrade()?;
        let (generator, video) = {
            let session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
            let project = session.vj_project()?;
            let vj = resolved(&project.vj);
            let (_, clip) = vj.find_clip(clip)?;
            let video = project.videos.iter().find(|video| video.id == clip.asset);
            (
                clip.generator.clone(),
                video.map(|video| (video.clone(), clip.thumbnail)),
            )
        };
        if let Some(generator) = generator {
            let (width, height) = SKETCH;
            let pixels = swatch(&generator).pixels(width.into(), height.into());
            return xhape_video::jpeg(&pixels, width, height).ok();
        }
        let (video, position) = video?;
        let (_, jpeg) = app
            .video_poster_jpeg(&video, position)
            .inspect_err(|err| log::debug!("web remote: a clip has no picture: {err}"))
            .ok()?;
        // The window may be writing the same file: half a picture would stay in the browser.
        jpeg.ends_with(&JPEG_END).then_some(jpeg)
    }

    fn act(&self, action: Action) {
        if let Some(app) = self.app.upgrade() {
            app.control_input(input(action));
        }
    }

    /// A live input of the VJ show takes it from here, by the name of the device.
    fn camera(&self, camera: CameraOffer) -> Result<String, CameraRefused> {
        let app = Weak::clone(&self.app);
        let vj_is_open = move || app.upgrade().is_some_and(|app| app.web_mode() == Mode::Vj);
        if !vj_is_open() {
            return Err(CameraRefused::Show);
        }
        let mut may_go_on = camera.may_go_on;
        let answer = xhape_camera::join(
            &camera.device,
            &camera.name,
            camera.local,
            &camera.offer,
            move || may_go_on() && vj_is_open(),
        );
        match answer {
            Ok(answer) => {
                log::info!("web remote: a device sends its camera");
                Ok(answer)
            }
            Err(why) => {
                log::warn!("web remote: a camera was not taken: {why:?}");
                Err(match why {
                    xhape_camera::Refused::Full => CameraRefused::Full,
                    xhape_camera::Refused::Offer => CameraRefused::Failed,
                })
            }
        }
    }

    fn devices_changed(&self) {
        if let Some(app) = self.app.upgrade() {
            app.web_changed();
        }
    }
}

/// What a device asks for, as a controller would say it.
fn input(action: Action) -> Input {
    let vj = |target, command| Input::Vj(target, command);
    match action {
        Action::Go => Input::Action(ControlAction::Go),
        Action::Devamp => Input::Action(ControlAction::Devamp),
        Action::CancelDevamp => Input::Action(ControlAction::CancelDevamp),
        Action::Play => Input::Action(ControlAction::Play),
        Action::Pause => Input::Action(ControlAction::Pause),
        Action::Stop => Input::Action(ControlAction::Stop),
        Action::Cue { number } => Input::Action(ControlAction::GotoCue(number)),
        Action::Press { clip } => vj(Target::ClipLaunch { clip }, Command::Press),
        Action::Release { clip } => vj(Target::ClipLaunch { clip }, Command::Release),
        Action::Column { column } => vj(Target::ColumnLaunch { column }, Command::Press),
        Action::StopLayer { layer } => vj(Target::LayerStop { layer }, Command::Press),
        Action::StopGroup { group } => Input::GroupStop(group),
        Action::GroupColumn { group, column } => Input::GroupColumn { group, column },
        Action::StopAll => vj(Target::StopAll, Command::Press),
        Action::Deck { deck } => vj(Target::DeckSelect { deck }, Command::Press),
        Action::Fader {
            layer,
            fader,
            value,
        } => match fader {
            Fader::Master => vj(Target::LayerMaster { layer }, Command::Value(value)),
            Fader::Video => vj(Target::LayerOpacity { layer }, Command::Value(value)),
            Fader::Audio => vj(Target::LayerVolume { layer }, Command::Value(value)),
            Fader::Transition => vj(
                Target::LayerTransition { layer },
                Command::Value(value * MAX_TRANSITION),
            ),
        },
        Action::GroupFader {
            group,
            fader,
            value,
        } => match fader {
            Fader::Master => vj(Target::GroupMaster { group }, Command::Value(value)),
            // The server lets only these two through.
            _ => vj(Target::GroupOpacity { group }, Command::Value(value)),
        },
        Action::Master { value } => vj(Target::CompositionMaster, Command::Value(value)),
        Action::Blackout { on } => vj(Target::Blackout, Command::Switch(on)),
    }
}

// ---- CUE ----

fn cue_parts(show: &ShowState) -> Vec<(&'static str, String)> {
    let live = &show.live;
    let entries: Vec<Value> = show
        .running_order
        .iter()
        .map(|entry| {
            json!({
                "id": entry.entry.id,
                "number": entry.entry.number,
                "name": entry.entry.name,
                "status": entry.status,
            })
        })
        .collect();
    let cues: Vec<Value> = show.cues.iter().map(cue).collect();
    let running: Vec<Value> = live
        .running
        .iter()
        .map(|run| json!({ "id": run.cue_id, "left": run.remaining, "progress": thousandths(f64::from(run.progress)) }))
        .collect();
    let notes: Vec<Value> = live
        .notes
        .iter()
        .map(|note| json!({ "id": note.cue_id, "text": note.text, "left": note.remaining }))
        .collect();
    let timecode = Timecode::from_frames(show.position.frame, show.frame_rate);
    vec![
        (
            "show",
            json!({
                "ready": true,
                "setlist": show.setlist_name,
                "entries": entries,
                "name": show.name,
                "notes": show.notes,
                "duration": show.duration_text,
            })
            .to_string(),
        ),
        ("cues", json!(cues).to_string()),
        (
            "statuses",
            json!({ "each": live.statuses, "follow": follow(Some(live)) }).to_string(),
        ),
        (
            "tick",
            json!({
                "clock": timecode.display(show.frame_rate),
                "state": show.position.state,
                "status": show.tick.status,
                "go": show.tick.go,
                "devampPending": show.tick.devamp_pending,
                "next": live.next.as_ref().map(|next| json!({ "id": next.cue_id, "left": next.text })),
                "running": running,
                "notes": notes,
                "sendsFailed": show.sends_failed,
            })
            .to_string(),
        ),
    ]
}

fn cue(cue: &Cue) -> Value {
    let word = match cue.action {
        Some(action) => Some(format!("action.{}", action.key())),
        None if cue.name.trim().is_empty() => Some(format!("kind.{}", cue.kind.key())),
        None => None,
    };
    json!({
        "id": cue.id,
        "number": cue.number,
        "name": cue.name,
        "word": word,
        "detail": cue.detail,
        "kind": cue.kind,
        "track": cue.track_name,
        "color": cue.color,
        "time": cue.timecode,
        "duration": cue.duration,
    })
}

// ---- VJ ----

/// The grid as the page draws it: the top layer first, the header of a group over its first layer, and the clips of the
/// deck shown.
fn grid(project: &Project) -> Value {
    // A clip that follows a master colour is pictured in the master's colour.
    let vj = &*resolved(&project.vj);
    let deck = vj
        .decks
        .iter()
        .find(|deck| deck.id == vj.deck)
        .or(vj.decks.first());
    let columns = deck.map(|deck| deck.columns.as_slice()).unwrap_or_default();
    let mut rows = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for (at, layer) in vj.layers.iter().enumerate().rev() {
        let mut path: Vec<_> = vj.group_chain(layer.group.as_deref()).collect();
        path.reverse();
        let within: Vec<&str> = path.iter().map(|group| group.id.as_str()).collect();
        for (depth, group) in path.iter().enumerate() {
            if open.get(..=depth) == Some(&within[..=depth]) {
                continue;
            }
            rows.push(json!({
                "group": true,
                "id": group.id,
                "number": vj.groups.iter().position(|g| g.id == group.id).map_or(0, |at| at + 1),
                "name": group.name,
                "within": within[..depth],
                "folded": group.collapsed,
            }));
        }
        let clips: Vec<Value> = columns
            .iter()
            .enumerate()
            .map(|(place, column)| {
                layer
                    .clips
                    .iter()
                    .find(|clip| {
                        if layer.global {
                            clip.slot == Some(place)
                        } else {
                            clip.column.as_ref() == Some(&column.id)
                        }
                    })
                    .map_or(Value::Null, |clip| {
                        let (name, word) = match clip_label(clip, &project.videos, &vj.graphs) {
                            ClipLabel::Named(name)
                            | ClipLabel::Video(name)
                            | ClipLabel::Graph(Some(name)) => (Some(name), None),
                            ClipLabel::Generator(kind) => (None, Some(format!("generator.{kind}"))),
                            ClipLabel::Graph(None) => (None, Some("generator.graphMissing".into())),
                        };
                        let held = clip.trigger == xhape_project::vj::Trigger::Piano;
                        json!({
                            "id": clip.id,
                            "name": name,
                            "word": word,
                            "held": held,
                            "picture": picture_mark(clip, &project.videos),
                        })
                    })
            })
            .collect();
        rows.push(json!({
            "id": layer.id,
            "number": at + 1,
            "name": layer.name,
            "within": within,
            "color": layer.color.map(xhape_project::vj::LayerColor::rgb),
            "clips": clips,
        }));
        open = within;
    }
    let named = |id: &str, name: &Option<String>| json!({ "id": id, "name": name });
    json!({
        "decks": vj.decks.iter().map(|deck| named(&deck.id, &deck.name)).collect::<Vec<_>>(),
        "deck": deck.map(|deck| &deck.id),
        "columns": columns.iter().map(|column| named(&column.id, &column.name)).collect::<Vec<_>>(),
        "rows": rows,
        "maxTransition": MAX_TRANSITION,
    })
}

/// A mark that changes when the picture of `clip` does, so that a page asks for it again only then. A clip with
/// nothing to show has none.
fn picture_mark(clip: &Clip, videos: &[VideoAsset]) -> Option<String> {
    let mut hasher = DefaultHasher::new();
    if let Some(generator) = &clip.generator {
        serde_json::to_string(generator).ok()?.hash(&mut hasher);
    } else {
        let video = videos.iter().find(|video| video.id == clip.asset)?;
        video.id.hash(&mut hasher);
        video.link.as_ref().map(|link| &link.path).hash(&mut hasher);
        clip.thumbnail.map(f32::to_bits).hash(&mut hasher);
    }
    Some(format!("{:x}", hasher.finish()))
}

/// The faders of each layer and of each group, from 0 to 1.
fn levels(vj: &Vj) -> Value {
    let layers = vj.layers.iter().map(|layer| {
        let level = json!({
            "master": layer.master,
            "video": layer.opacity,
            "audio": layer.volume,
            "transition": layer.transition / MAX_TRANSITION,
        });
        (layer.id.clone(), level)
    });
    let groups = vj.groups.iter().map(|group| {
        let level = json!({ "master": group.master, "video": group.opacity });
        (group.id.clone(), level)
    });
    layers.chain(groups).collect()
}

/// What plays and what waits for its beat.
fn air(state: &GridState) -> Value {
    let playing: Vec<Value> = state
        .playing
        .iter()
        .map(|clip| {
            json!({
                "layer": clip.layer,
                "clip": clip.clip,
                "progress": clip.progress.map(thousandths),
                "left": clip.remaining.map(clock),
                "stopping": clip.stopping,
            })
        })
        .collect();
    let waiting: Vec<Value> = state
        .pending
        .iter()
        .map(|clip| json!({ "clip": clip.clip, "beats": clip.left.ceil() as u64 }))
        .collect();
    json!({
        "playing": playing,
        "waiting": waiting,
        "column": state.column,
        "master": state.master,
        "blackout": state.blackout,
    })
}

/// A fraction with the digits a bar can show: fewer to send.
fn thousandths(fraction: f64) -> f64 {
    (fraction * 1000.0).round() / 1000.0
}
