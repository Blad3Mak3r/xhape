//! The decks, the layer headers and the crossfader: what each row of the grid's left column shows, the options
//! of a blend select and the edit each key of a header comes to.

use std::collections::HashSet;

use xhape_project::VideoAsset;
use xhape_project::graph::{Library, PatchKind, mixer_presets};
use xhape_project::vj::{Autopilot, Blend, Generator, Group, Layer, Level, Side, Vj, VjOp};

use super::Name;
use crate::vj::GridState;

/// The screen lists layers top first, the project stores them bottom first.
/// MoveLayer removes the source before inserting it at the requested index.
pub fn layer_drop(vj: &Vj, source: &str, target: &str, above: bool) -> Option<VjOp> {
    let index = |id: &str| vj.layers.iter().position(|layer| layer.id == id);
    let from = index(source)?;
    let gap = index(target)? + usize::from(above);
    let to = gap - usize::from(from < gap);
    (from != to).then(|| VjOp::MoveLayer {
        layer: source.to_owned(),
        to,
    })
}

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

pub(crate) fn clip_label(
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

/// What a blend select is on: a blend, a mixer graph, or (a transition's select only) a random blend each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Blend(Blend),
    Mixer(String),
    Random,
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

    /// What the transition select of a layer is on.
    pub fn of_transition(layer: &Layer) -> Self {
        if let Some(mixer) = &layer.transition_mixer {
            Self::Mixer(mixer.clone())
        } else if layer.transition_random {
            Self::Random
        } else {
            Self::Blend(layer.transition_effect)
        }
    }

    /// What a group's select is on.
    pub fn of_group(group: &Group) -> Self {
        group
            .mixer
            .as_ref()
            .map_or(Self::Blend(group.blend), |mixer| {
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

/// One row of a blend select: a group heading, a blend, or a mixer graph (by its name); `Random` leads a
/// transition's select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlendRow {
    Heading(&'static str),
    Random,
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
                super::library::graph_key(&mixer.id).map(str::to_owned),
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
        BlendRow::Heading(_) | BlendRow::Random => return None,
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

/// The rows of a transition's select: Random, then what a blend select lists.
pub fn transition_rows(graphs: &Library, current: &[&str]) -> Vec<(BlendRow, Option<String>)> {
    let mut rows = vec![(BlendRow::Random, None)];
    rows.extend(blend_rows(graphs, current));
    rows
}

/// The edit a pick of a layer's transition select comes to: Random keeps the blend it falls back to, a mixer
/// graph is set, a blend takes both away.
pub fn transition_edit(layer: &Layer, row: &BlendRow) -> Option<VjOp> {
    let id = layer.id.clone();
    Some(match row {
        BlendRow::Heading(_) => return None,
        BlendRow::Random => VjOp::LayerTransitionEffect {
            layer: id,
            effect: layer.transition_effect,
            random: true,
        },
        BlendRow::Blend(effect) => VjOp::LayerTransitionEffect {
            layer: id,
            effect: *effect,
            random: false,
        },
        BlendRow::Mixer { id: mixer, .. } => VjOp::LayerTransitionMixer {
            layer: id,
            mixer: Some(xhape_project::vj::LayerMixer {
                patch: mixer.clone(),
                values: Default::default(),
            }),
        },
    })
}

/// The edit a pick of a group's blend select comes to, as [`blend_edit`] says it of a layer.
pub fn group_blend_edit(group: &str, row: &BlendRow) -> Option<VjOp> {
    Some(match row {
        BlendRow::Heading(_) | BlendRow::Random => return None,
        BlendRow::Blend(blend) => VjOp::GroupBlend {
            group: group.to_owned(),
            blend: *blend,
        },
        BlendRow::Mixer { id, .. } => VjOp::GroupMixer {
            group: group.to_owned(),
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

    /// The edit of a value from 0 to 1 on a group, which has the master and the video faders only.
    pub fn group_op(self, group: &str, value: f32) -> Option<VjOp> {
        let group = group.to_owned();
        let value = value.clamp(0.0, 1.0);
        match self {
            Self::Master => Some(VjOp::GroupMaster { group, value }),
            Self::Video => Some(VjOp::GroupOpacity { group, value }),
            Self::Audio | Self::Transition => None,
        }
    }

    /// A group's fader back to the value a new group has.
    pub fn group_reset(self, group: &str) -> Option<VjOp> {
        let level = match self {
            Self::Master => Level::Master,
            Self::Video => Level::Opacity,
            Self::Audio | Self::Transition => return None,
        };
        Some(VjOp::GroupLevelReset {
            group: group.to_owned(),
            level,
        })
    }

    /// The fader's value from 0 to 1 on `group`.
    pub fn group_value(self, group: &Group) -> Option<f32> {
        match self {
            Self::Master => Some(group.master),
            Self::Video => Some(group.opacity),
            Self::Audio | Self::Transition => None,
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
    /// What the transition select is on.
    pub transition_pick: Pick,
    /// The group the layer is in, the innermost one, and how many it is in.
    pub group: Option<String>,
    pub depth: usize,
    /// The colour of the header, as `[r, g, b]`.
    pub color: Option<[u8; 3]>,
    /// The clip on air, and how far its layer's transition is while one runs.
    pub clip: Option<ClipLabel>,
    /// The id of that clip, for its picture.
    pub clip_id: Option<String>,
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
            let clip_id = air.filter(|_| clip.is_some()).map(|air| air.clip.clone());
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
                transition_pick: Pick::of_transition(layer),
                group: layer.group.clone(),
                depth: vj.group_chain(layer.group.as_deref()).count(),
                color: layer.color.map(|c| c.rgb()),
                clip,
                clip_id,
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

/// What the header row of a group shows.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupRow {
    pub id: String,
    /// From 1, bottom first.
    pub number: usize,
    pub name: Name,
    pub collapsed: bool,
    pub bypass: bool,
    pub solo: bool,
    pub master: f32,
    pub video: f32,
    pub pick: Pick,
    pub effects: usize,
    /// How many layers the group holds, those of the groups inside it included.
    pub layers: usize,
    /// How many groups it is in.
    pub depth: usize,
    /// Some layer of it has a clip on air, and one that is not on its way out already.
    pub playing: bool,
    pub can_stop: bool,
}

/// A row of the grid's left column: a group's header, or a layer's.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Group(GroupRow),
    Layer(LayerRow),
}

impl Row {
    pub fn layer(&self) -> Option<&LayerRow> {
        match self {
            Self::Layer(row) => Some(row),
            Self::Group(_) => None,
        }
    }

    pub fn group(&self) -> Option<&GroupRow> {
        match self {
            Self::Group(row) => Some(row),
            Self::Layer(_) => None,
        }
    }
}

/// The rows as the grid draws them, the top one first: a group's header comes over its first layer, after those of
/// the groups it is in, and a folded group shows nothing else.
pub fn rows(vj: &Vj, videos: &[VideoAsset], play: &GridState) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut open: Vec<&Group> = Vec::new();
    for layer in layers(vj, videos, play) {
        let mut path: Vec<&Group> = vj.group_chain(layer.group.as_deref()).collect();
        path.reverse();
        let same = open
            .iter()
            .zip(&path)
            .take_while(|(a, b)| a.id == b.id)
            .count();
        let folded = path.iter().position(|group| group.collapsed);
        for (depth, group) in path.iter().enumerate().skip(same) {
            // Inside a folded group there is nothing to see.
            if folded.is_some_and(|folded| depth > folded) {
                break;
            }
            let at = vj.groups.iter().position(|g| g.id == group.id);
            let number = at.map_or(0, |at| at + 1);
            let on_air = || {
                vj.group_layers(&group.id)
                    .filter_map(|layer| play.playing.iter().find(|p| p.layer == layer.id))
            };
            rows.push(Row::Group(GroupRow {
                id: group.id.clone(),
                number,
                name: Name::of(group.name.as_ref(), number),
                collapsed: group.collapsed,
                bypass: group.bypass,
                solo: group.solo,
                master: group.master,
                video: group.opacity,
                pick: Pick::of_group(group),
                effects: group.effects.len(),
                layers: vj.group_layers(&group.id).count(),
                depth,
                playing: on_air().next().is_some(),
                can_stop: on_air().any(|air| !air.stopping),
            }));
        }
        open = path;
        if folded.is_none() {
            rows.push(Row::Layer(layer));
        }
    }
    rows
}

/// The key of the words of a group's count of layers (`vj.group.layer` for one, `vj.group.layers` for more).
pub fn group_layers_key(count: usize) -> &'static str {
    if count == 1 {
        "vj.group.layer"
    } else {
        "vj.group.layers"
    }
}

/// The edit of the B, S and fold keys of a group.
pub fn toggle_group(group: &Group, key: Toggle) -> Option<VjOp> {
    let id = group.id.clone();
    match key {
        Toggle::Bypass => Some(VjOp::GroupBypass {
            group: id,
            on: !group.bypass,
        }),
        Toggle::Solo => Some(VjOp::GroupSolo {
            group: id,
            on: !group.solo,
        }),
        Toggle::Fold => Some(VjOp::GroupCollapse {
            group: id,
            on: !group.collapsed,
        }),
        Toggle::Side(_) => None,
    }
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
    fn layer_drops_use_the_visible_edge_after_removing_the_source() {
        let (project, count) = show();
        let vj = &project.vj;
        let bottom = &vj.layers[0].id;
        let top = &vj.layers[count - 1].id;
        let middle = &vj.layers[1].id;
        assert_eq!(
            layer_drop(vj, bottom, top, true),
            Some(VjOp::MoveLayer {
                layer: bottom.clone(),
                to: count - 1
            })
        );
        assert_eq!(
            layer_drop(vj, top, bottom, false),
            Some(VjOp::MoveLayer {
                layer: top.clone(),
                to: 0
            })
        );
        assert_eq!(layer_drop(vj, bottom, middle, false), None);
        assert_eq!(layer_drop(vj, top, top, true), None);
        assert_eq!(layer_drop(vj, "gone", bottom, true), None);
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
    fn a_layer_should_name_the_clip_on_air_for_its_picture() {
        use xhape_project::vj::{DropAt, DropSource, Generator};
        let (mut project, _) = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.columns().next().unwrap().id.clone();
        let mut n = 0;
        xhape_project::vj::apply(
            &mut project,
            VjOp::DropClips {
                sources: vec![DropSource::Generator {
                    generator: Generator::Bars,
                }],
                layer,
                at: DropAt::Cell { column },
            },
            || {
                n += 1;
                format!("n{n}")
            },
        )
        .unwrap();
        let clip = project.vj.layers[0].clips[0].id.clone();
        let mut play = idle();
        assert_eq!(
            layers(&project.vj, &project.videos, &play)[count_top(&project)].clip_id,
            None
        );
        play.playing.push(crate::vj::PlayingClip {
            layer: project.vj.layers[0].id.clone(),
            clip: clip.clone(),
            seconds: 0.0,
            position: None,
            progress: None,
            remaining: None,
            region: xhape_project::vj::Region {
                start: 0.0,
                end: 1.0,
            },
            cues: Default::default(),
            rate: 1.0,
            pass_seconds: None,
            level: 1.0,
            transition: None,
            stopping: false,
            line: None,
        });
        let rows = layers(&project.vj, &project.videos, &play);
        assert_eq!(rows[count_top(&project)].clip_id, Some(clip));
    }

    /// The row of the first layer, the bottom one.
    fn count_top(project: &xhape_project::Project) -> usize {
        project.vj.layers.len() - 1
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

    fn grouped() -> xhape_project::Project {
        let (mut project, _) = show();
        let ids: Vec<String> = project.vj.layers.iter().map(|l| l.id.clone()).collect();
        project.vj.groups.push(Group {
            id: "grp".into(),
            parent: None,
            name: None,
            master: 1.0,
            opacity: 1.0,
            blend: Blend::Alpha,
            mixer: None,
            bypass: false,
            solo: false,
            collapsed: false,
            effects: Vec::new(),
            effects_wet: 1.0,
            modulation: Default::default(),
        });
        // The two lowest layers are in the group.
        for id in &ids[..2] {
            let layer = project.vj.layers.iter_mut().find(|l| &l.id == id).unwrap();
            layer.group = Some("grp".into());
        }
        project
    }

    #[test]
    fn a_group_should_have_its_header_over_its_top_layer() {
        let project = grouped();
        let rows = rows(&project.vj, &project.videos, &idle());
        // Layer 3 (alone), the group's header, then its layers 2 and 1.
        assert_eq!(rows.len(), 4);
        assert!(rows[0].layer().is_some_and(|l| l.number == 3));
        let group = rows[1].group().expect("the header of the group");
        assert_eq!((group.number, group.layers), (1, 2));
        assert!(!group.playing && !group.can_stop);
        assert_eq!(group.name, Name::Numbered(1));
        assert!(rows[2].layer().is_some_and(|l| l.number == 2));
        assert!(rows[3].layer().is_some_and(|l| l.number == 1));
    }

    #[test]
    fn a_folded_group_should_show_its_header_only() {
        let mut project = grouped();
        project.vj.groups[0].collapsed = true;
        let rows = rows(&project.vj, &project.videos, &idle());
        assert_eq!(rows.len(), 2);
        assert!(rows[1].group().is_some_and(|g| g.collapsed));
        assert_eq!(
            toggle_group(&project.vj.groups[0], Toggle::Fold),
            Some(VjOp::GroupCollapse {
                group: "grp".into(),
                on: false
            })
        );
    }

    #[test]
    fn a_group_in_another_should_have_its_header_under_the_outer_one() {
        let mut project = grouped();
        let outer = Group {
            id: "outer".into(),
            ..project.vj.groups[0].clone()
        };
        project.vj.groups[0].parent = Some("outer".into());
        project.vj.groups.insert(0, outer);
        for layer in &mut project.vj.layers[2..] {
            layer.group = Some("outer".into());
        }
        let list = |project: &xhape_project::Project| {
            rows(&project.vj, &[], &GridState::default())
                .iter()
                .map(|row| match row {
                    Row::Group(g) => (g.id.clone(), g.depth, g.layers),
                    Row::Layer(l) => (l.number.to_string(), l.depth, 0),
                })
                .collect::<Vec<_>>()
        };
        let row = |id: &str, depth, layers| (id.to_owned(), depth, layers);
        assert_eq!(
            list(&project),
            [
                row("outer", 0, 3),
                row("3", 1, 0),
                row("grp", 1, 2),
                row("2", 2, 0),
                row("1", 2, 0)
            ]
        );
        // Folding the inner one hides its layers, and the outer one everything.
        project.vj.groups[1].collapsed = true;
        assert_eq!(list(&project).len(), 3);
        project.vj.groups[0].collapsed = true;
        assert_eq!(list(&project), [row("outer", 0, 3)]);
    }

    #[test]
    fn a_group_should_have_the_master_and_video_faders_only() {
        assert_eq!(
            Fader::Video.group_op("g", 2.0),
            Some(VjOp::GroupOpacity {
                group: "g".into(),
                value: 1.0
            })
        );
        assert!(Fader::Audio.group_op("g", 0.5).is_none());
        assert!(Fader::Transition.group_reset("g").is_none());
        assert!(matches!(
            Fader::Master.group_reset("g"),
            Some(VjOp::GroupLevelReset {
                level: Level::Master,
                ..
            })
        ));
    }

    #[test]
    fn the_transition_select_should_lead_with_random_and_edit_the_layer() {
        let rows = transition_rows(&Library::default(), &[]);
        assert_eq!(rows[0].0, BlendRow::Random);
        assert_eq!(rows[1].0, BlendRow::Heading("general"));
        let (project, _) = show();
        let mut layer = project.vj.layers[0].clone();
        assert_eq!(Pick::of_transition(&layer), Pick::Blend(Blend::Alpha));
        assert_eq!(
            transition_edit(&layer, &BlendRow::Random),
            Some(VjOp::LayerTransitionEffect {
                layer: layer.id.clone(),
                effect: Blend::Alpha,
                random: true
            })
        );
        layer.transition_random = true;
        assert_eq!(Pick::of_transition(&layer), Pick::Random);
        assert_eq!(transition_edit(&layer, &BlendRow::Heading("x")), None);
        assert!(matches!(
            transition_edit(
                &layer,
                &BlendRow::Mixer {
                    id: "m".into(),
                    name: String::new()
                }
            ),
            Some(VjOp::LayerTransitionMixer { mixer: Some(_), .. })
        ));
    }
}
