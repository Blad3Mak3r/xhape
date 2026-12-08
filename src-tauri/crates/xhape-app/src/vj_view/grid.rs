//! The decks, the layer headers and the crossfader: what each row of the grid's left column shows, the options
//! of a blend select and the edit each key of a header comes to.

use std::collections::HashSet;

use xhape_project::VideoAsset;
use xhape_project::graph::{Library, PatchKind, mixer_presets};
use xhape_project::vj::{Autopilot, Blend, Generator, Layer, Level, Side, Vj, VjOp};

use super::Name;
use crate::vj::GridState;

/// A number of seconds as `MM:SS`, rounded up.
pub fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0).ceil() as u64;
    format!("{:02}:{:02}", whole / 60, whole % 60)
}

/// The longest transition, in seconds: the T fader of a header runs over it.
pub use xhape_project::vj::MAX_TRANSITION;

/// One tab of the decks strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckTab {
    pub id: String,
    pub name: Name,
    pub columns: usize,
    pub on: bool,
}

/// The tabs of the decks, with the one the grid shows (the first when the shown one is gone).
pub fn decks(vj: &Vj) -> Vec<DeckTab> {
    let shown = vj
        .decks
        .iter()
        .position(|deck| deck.id == vj.deck)
        .unwrap_or(0);
    vj.decks
        .iter()
        .enumerate()
        .map(|(at, deck)| DeckTab {
            id: deck.id.clone(),
            name: Name::of(deck.name.as_ref(), at + 1),
            columns: deck.columns.len(),
            on: at == shown,
        })
        .collect()
}

/// The deck `step` tabs away from the shown one, if there is one.
pub fn deck_step(vj: &Vj, step: i64) -> Option<VjOp> {
    let at = vj.decks.iter().position(|deck| deck.id == vj.deck)? as i64 + step;
    let deck = vj.decks.get(usize::try_from(at).ok()?)?;
    Some(VjOp::SelectDeck {
        deck: deck.id.clone(),
    })
}

/// What a layer plays, to name: a clip with its own name, a generator by its kind, a graph, or a video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipLabel {
    Named(String),
    /// The `kind` of the generator: the key is `vj.generator.<kind>`.
    Generator(String),
    /// A graph generator and its name; none when its patch is gone.
    Graph(Option<String>),
    Video(String),
}

impl ClipLabel {
    pub fn text(&self, say: &dyn Fn(&str) -> String) -> String {
        match self {
            Self::Named(name) | Self::Video(name) => name.clone(),
            Self::Generator(kind) => say(&format!("vj.generator.{kind}")),
            Self::Graph(Some(name)) => name.clone(),
            Self::Graph(None) => say("vj.generator.graphMissing"),
        }
    }
}

fn clip_label(
    clip: &xhape_project::vj::Clip,
    videos: &[VideoAsset],
    graphs: &Library,
) -> ClipLabel {
    if let Some(name) = clip.name.as_ref().filter(|name| !name.is_empty()) {
        return ClipLabel::Named(name.clone());
    }
    if let Some(generator) = &clip.generator {
        if let Generator::Graph { patch, .. } = generator {
            return ClipLabel::Graph(graphs.generator(patch).map(|p| p.name.clone()));
        }
        let kind = serde_json::to_value(generator)
            .ok()
            .and_then(|json| json.get("kind").and_then(|k| k.as_str().map(str::to_owned)))
            .unwrap_or_default();
        return ClipLabel::Generator(kind);
    }
    ClipLabel::Video(
        videos
            .iter()
            .find(|video| video.id == clip.asset)
            .map(|video| video.name.clone())
            .unwrap_or_default(),
    )
}

/// What a layer's blend select is on: a blend, or a mixer graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Blend(Blend),
    Mixer(String),
}

impl Pick {
    pub fn of(layer: &Layer) -> Self {
        layer
            .mixer
            .as_ref()
            .map_or(Self::Blend(layer.blend), |mixer| {
                Self::Mixer(mixer.patch.clone())
            })
    }

    /// The key of the words of a blend (`vj.blend.<key>`).
    pub fn key(blend: Blend) -> String {
        serde_json::to_value(blend)
            .ok()
            .and_then(|json| json.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// One row of a blend select: a group heading, a blend, or a mixer graph (by its name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlendRow {
    Heading(&'static str),
    Blend(Blend),
    Mixer { id: String, name: String },
}

/// The blends in the groups the select lists them in, as Resolume lists them.
const BLEND_GROUPS: [(&str, &[Blend]); 7] = [
    ("general", &[Blend::Alpha]),
    (
        "darken",
        &[Blend::Darken, Blend::Multiply, Blend::ColorBurn],
    ),
    (
        "lighten",
        &[Blend::Lighten, Blend::Screen, Blend::ColorDodge],
    ),
    (
        "contrast",
        &[
            Blend::Overlay,
            Blend::SoftLight,
            Blend::HardLight,
            Blend::LinearLight,
            Blend::VividLight,
            Blend::PinLight,
        ],
    ),
    (
        "comparative",
        &[
            Blend::Add,
            Blend::Subtract,
            Blend::Difference,
            Blend::DifferenceInverted,
            Blend::Exclusion,
        ],
    ),
    (
        "colour",
        &[
            Blend::Hue,
            Blend::Saturation,
            Blend::Color,
            Blend::Luminosity,
        ],
    ),
    (
        "keys",
        &[
            Blend::AlphaCut,
            Blend::LumaKey,
            Blend::LumaKeyInverted,
            Blend::LumaIsAlpha,
            Blend::Mask50,
            Blend::Rgb,
            Blend::Displace,
        ],
    ),
];

/// The key of the words of a group heading.
pub fn group_key(group: &str) -> String {
    format!("vj.blend.group.{group}")
}

/// The rows of a blend select: the groups of blends, then the mixer graphs (each of `current` is kept as one when its
/// graph is gone), each with the key of its words when it has none of its own.
pub fn blend_rows(graphs: &Library, current: &[&str]) -> Vec<(BlendRow, Option<String>)> {
    let mut rows = Vec::new();
    for (group, blends) in BLEND_GROUPS {
        rows.push((BlendRow::Heading(group), None));
        rows.extend(blends.iter().map(|blend| (BlendRow::Blend(*blend), None)));
    }
    let mut seen = HashSet::new();
    let mixers: Vec<_> = graphs
        .patches
        .iter()
        .chain(mixer_presets())
        .filter(|patch| patch.kind == PatchKind::Mixer && seen.insert(patch.id.clone()))
        .collect();
    let mut missing: Vec<&str> = current
        .iter()
        .copied()
        .filter(|id| !mixers.iter().any(|mixer| mixer.id == *id))
        .collect();
    missing.dedup();
    if !mixers.is_empty() || !missing.is_empty() {
        rows.push((BlendRow::Heading("mixers"), None));
        rows.extend(mixers.iter().map(|mixer| {
            (
                BlendRow::Mixer {
                    id: mixer.id.clone(),
                    name: mixer.name.clone(),
                },
                None,
            )
        }));
        for id in missing {
            rows.push((
                BlendRow::Mixer {
                    id: id.to_owned(),
                    name: String::new(),
                },
                Some("vj.mixer.missing".into()),
            ));
        }
    }
    rows
}

/// The edit a pick of a layer's blend select comes to: a mixer graph is set, a blend takes the mixer away.
pub fn blend_edit(layer: &str, row: &BlendRow) -> Option<VjOp> {
    Some(match row {
        BlendRow::Heading(_) => return None,
        BlendRow::Blend(blend) => VjOp::LayerBlend {
            layer: layer.to_owned(),
            blend: *blend,
        },
        BlendRow::Mixer { id, .. } => VjOp::LayerMixer {
            layer: layer.to_owned(),
            mixer: Some(xhape_project::vj::LayerMixer {
                patch: id.clone(),
                values: Default::default(),
            }),
        },
    })
}

/// One fader of a layer header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fader {
    Master,
    Audio,
    Video,
    Transition,
}

impl Fader {
    /// The edit of a value from 0 to 1 (the transition's is in seconds, up to [`MAX_TRANSITION`]); `held` is a
    /// move on its way, which only previews.
    pub fn op(self, layer: &str, value: f32) -> VjOp {
        let layer = layer.to_owned();
        let value = value.clamp(0.0, 1.0);
        match self {
            Self::Master => VjOp::LayerMaster { layer, value },
            Self::Audio => VjOp::LayerVolume { layer, value },
            Self::Video => VjOp::LayerOpacity { layer, value },
            Self::Transition => VjOp::LayerTransition {
                layer,
                value: value * MAX_TRANSITION,
            },
        }
    }

    /// Back to the value a new layer has.
    pub fn reset(self, layer: &str) -> VjOp {
        VjOp::LayerLevelReset {
            layer: layer.to_owned(),
            level: match self {
                Self::Master => Level::Master,
                Self::Audio => Level::Volume,
                Self::Video => Level::Opacity,
                Self::Transition => Level::Transition,
            },
        }
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::Master,
            1 => Self::Audio,
            2 => Self::Video,
            3 => Self::Transition,
            _ => return None,
        })
    }

    /// The fader's value from 0 to 1 on `layer`.
    pub fn value(self, layer: &Layer) -> f32 {
        match self {
            Self::Master => layer.master,
            Self::Audio => layer.volume,
            Self::Video => layer.opacity,
            Self::Transition => layer.transition / MAX_TRANSITION,
        }
    }
}

/// The value a key moves a fader to: 5% a step, or an end.
pub fn nudged(value: f32, steps: i32) -> f32 {
    (value + 0.05 * steps as f32).clamp(0.0, 1.0)
}

/// What the header of a layer shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerRow {
    pub id: String,
    /// From 1, bottom first as the grid numbers them.
    pub number: usize,
    pub name: Name,
    pub global: bool,
    pub collapsed: bool,
    pub bypass: bool,
    pub solo: bool,
    pub side: Option<Side>,
    pub effects: usize,
    pub autopilot: Autopilot,
    pub master: f32,
    pub audio: f32,
    pub video: f32,
    /// The transition, 0 to 1 of [`MAX_TRANSITION`].
    pub transition: f32,
    pub pick: Pick,
    /// The clip on air, and how far its layer's transition is while one runs.
    pub clip: Option<ClipLabel>,
    pub playing: bool,
    pub stopping: bool,
    /// How far the layer's transition is, 0 to 1, while one runs.
    pub progress: Option<f32>,
    /// How far the clip is in its region, 0 to 1, and the time it has left as `-MM:SS`.
    pub bar: Option<f32>,
    pub left: Option<String>,
    /// A global layer after a deck one starts a new block: a line is drawn over it.
    pub split: bool,
}

/// The layers as the grid draws them, the top one first.
pub fn layers(vj: &Vj, videos: &[VideoAsset], play: &GridState) -> Vec<LayerRow> {
    let mut rows: Vec<LayerRow> = vj
        .layers
        .iter()
        .enumerate()
        .map(|(at, layer)| {
            let air = play.playing.iter().find(|p| p.layer == layer.id);
            let clip = air.and_then(|air| {
                layer
                    .clips
                    .iter()
                    .find(|clip| clip.id == air.clip)
                    .map(|clip| clip_label(clip, videos, &vj.graphs))
            });
            LayerRow {
                id: layer.id.clone(),
                number: at + 1,
                name: Name::of(layer.name.as_ref(), at + 1),
                global: layer.global,
                collapsed: layer.collapsed,
                bypass: layer.bypass,
                solo: layer.solo,
                side: layer.crossfade,
                effects: layer.effects.len(),
                autopilot: layer.autopilot,
                master: layer.master,
                audio: layer.volume,
                video: layer.opacity,
                transition: layer.transition / MAX_TRANSITION,
                pick: Pick::of(layer),
                clip,
                playing: air.is_some(),
                stopping: air.is_some_and(|air| air.stopping),
                progress: air.and_then(|air| air.transition),
                bar: air.and_then(|air| air.progress).map(|p| p as f32),
                left: air
                    .and_then(|air| air.remaining)
                    .map(|s| format!("-{}", clock(s))),
                split: false,
            }
        })
        .collect();
    rows.reverse();
    // The row below a global layer that is a deck's starts the second block.
    for at in 1..rows.len() {
        rows[at].split = rows[at - 1].global && !rows[at].global;
    }
    rows
}

/// The names of the layers on a side of the crossfader, for its tooltip.
pub fn side_names(vj: &Vj, side: Side, name: &dyn Fn(usize, Option<&String>) -> String) -> String {
    vj.layers
        .iter()
        .enumerate()
        .filter(|(_, layer)| layer.crossfade == Some(side))
        .map(|(at, layer)| name(at + 1, layer.name.as_ref()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The key of the short word of an autopilot (`vj.autopilot.short.<key>`); none while it is off.
pub fn autopilot_key(mode: Autopilot) -> Option<&'static str> {
    match mode {
        Autopilot::Off => None,
        Autopilot::Next => Some("next"),
        Autopilot::Previous => Some("previous"),
        Autopilot::Random => Some("random"),
    }
}

/// The edit of the B, S and fold keys of a layer, and of its crossfader side (a second press of the side that
/// is on takes it off).
pub fn toggle(layer: &Layer, key: Toggle) -> VjOp {
    let id = layer.id.clone();
    match key {
        Toggle::Bypass => VjOp::LayerBypass {
            layer: id,
            on: !layer.bypass,
        },
        Toggle::Solo => VjOp::LayerSolo {
            layer: id,
            on: !layer.solo,
        },
        Toggle::Fold => VjOp::LayerCollapse {
            layer: id,
            on: !layer.collapsed,
        },
        Toggle::Side(side) => VjOp::LayerCrossfade {
            layer: id,
            side: (layer.crossfade != Some(side)).then_some(side),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Bypass,
    Solo,
    Fold,
    Side(Side),
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::ProjectMode;

    fn show() -> (xhape_project::Project, usize) {
        let mut project = xhape_project::Project::new("Show", xhape_core::FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut n = 0;
        project.vj = Vj::starting(&mut || {
            n += 1;
            format!("g{n}")
        });
        let layers = project.vj.layers.len();
        (project, layers)
    }

    fn idle() -> GridState {
        GridState::default()
    }

    #[test]
    fn layers_should_list_the_top_one_first_with_their_numbers() {
        let (project, count) = show();
        let rows = layers(&project.vj, &project.videos, &idle());
        assert_eq!(rows.len(), count);
        assert_eq!(rows[0].number, count);
        assert_eq!(rows[count - 1].number, 1);
        assert_eq!(rows[0].name, Name::Numbered(count));
        assert!(rows.iter().all(|row| !row.playing && row.clip.is_none()));
    }

    #[test]
    fn toggle_should_flip_the_switch_and_take_a_side_off_on_a_second_press() {
        let (mut project, _) = show();
        let layer = &mut project.vj.layers[0];
        assert_eq!(
            toggle(layer, Toggle::Bypass),
            VjOp::LayerBypass {
                layer: layer.id.clone(),
                on: true
            }
        );
        layer.collapsed = true;
        assert!(matches!(
            toggle(layer, Toggle::Fold),
            VjOp::LayerCollapse { on: false, .. }
        ));
        layer.crossfade = Some(Side::A);
        assert!(matches!(
            toggle(layer, Toggle::Side(Side::A)),
            VjOp::LayerCrossfade { side: None, .. }
        ));
        assert!(matches!(
            toggle(layer, Toggle::Side(Side::B)),
            VjOp::LayerCrossfade {
                side: Some(Side::B),
                ..
            }
        ));
    }

    #[test]
    fn clock_should_round_up_to_whole_seconds() {
        assert_eq!(clock(6.2), "00:07");
        assert_eq!(clock(125.0), "02:05");
        assert_eq!(clock(-3.0), "00:00");
    }

    #[test]
    fn the_transition_fader_should_run_over_the_longest_transition() {
        let VjOp::LayerTransition { value, .. } = Fader::Transition.op("l", 0.5) else {
            panic!("a transition");
        };
        assert_eq!(value, MAX_TRANSITION / 2.0);
        assert_eq!(nudged(0.98, 1), 1.0);
        assert_eq!(nudged(0.02, -1), 0.0);
    }

    #[test]
    fn decks_should_mark_the_shown_one_and_step_to_the_next() {
        let (mut project, _) = show();
        project.vj.decks.push(xhape_project::vj::Deck {
            id: "d2".into(),
            name: Some("Second".into()),
            columns: Vec::new(),
        });
        let tabs = decks(&project.vj);
        assert!(tabs[0].on && !tabs[1].on);
        assert_eq!(tabs[1].name, Name::Own("Second".into()));
        assert_eq!(
            deck_step(&project.vj, 1),
            Some(VjOp::SelectDeck { deck: "d2".into() })
        );
        assert_eq!(deck_step(&project.vj, -1), None);
    }

    #[test]
    fn the_blend_rows_should_group_the_blends_and_end_with_the_mixers() {
        let rows = blend_rows(&Library::default(), &[]);
        assert_eq!(rows[0].0, BlendRow::Heading("general"));
        assert_eq!(rows[1].0, BlendRow::Blend(Blend::Alpha));
        assert!(
            rows.iter()
                .any(|(row, _)| matches!(row, BlendRow::Heading("mixers")))
        );
        let gone = blend_rows(&Library::default(), &["gone"]);
        assert!(gone.last().is_some_and(
            |(row, word)| matches!(row, BlendRow::Mixer { id, .. } if id == "gone")
                && word.is_some()
        ));
        assert_eq!(blend_edit("l", &BlendRow::Heading("x")), None);
        assert_eq!(Pick::key(Blend::SoftLight), "softLight");
    }
}
