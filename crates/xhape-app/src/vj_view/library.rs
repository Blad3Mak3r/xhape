//! The library panel of the VJ screen (plan item V5a): what its three tabs list (the show's media, the generators
//! and the effects), how a filter narrows the media, where each entry sits in the panel, what a drag of an entry
//! carries and the edit a drop of it comes to. Nothing here knows Slint.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use xhape_project::VideoAsset;
use xhape_project::graph::{PatchKind, effect_presets, generator_presets};
use xhape_project::vj::{DropAt, DropSource, EffectTarget, Generator, Vj, VjOp};
use xhape_project::vj_effects::{CATEGORIES, catalog};
use xhape_project::vj_presets::EffectPreset;

use super::cells::{self, Media};
use super::inspector::{Focus, Tab as Inspected, Word};
use super::presets::{self, Kind as Fits};
use crate::video::VideoProbe;

// ---- The tabs and the filter ----

/// The tabs of the library, in order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Media,
    Generators,
    Effects,
}

impl Tab {
    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::Media,
            1 => Self::Generators,
            2 => Self::Effects,
            _ => return None,
        })
    }
}

/// Which media the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    All,
    Video,
    Image,
    Sound,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::All, Self::Video, Self::Image, Self::Sound];

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }

    /// The key of the words of the segment.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "vj.media.kind.all",
            Self::Video => "vj.media.kind.video",
            Self::Image => "vj.media.kind.image",
            Self::Sound => "vj.media.kind.sound",
        }
    }
}

/// What narrows the media list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub query: String,
    pub kind: Kind,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty() && self.kind == Kind::All
    }
}

// ---- What a file is ----

/// What is known of a file once it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub still: bool,
    pub vector: bool,
    /// Only sound, with no picture.
    pub sound: bool,
    pub seconds: f64,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Frames per second; zero for a still.
    pub rate: f64,
}

impl Info {
    pub fn of(probe: &VideoProbe) -> Self {
        Self {
            still: probe.still,
            vector: probe.vector,
            sound: probe.sound,
            seconds: probe.seconds(),
            codec: probe.codec.clone(),
            width: probe.width,
            height: probe.height,
            rate: if probe.rate_den == 0 {
                0.0
            } else {
                f64::from(probe.rate_num) / f64::from(probe.rate_den)
            },
        }
    }

    /// The size and the rate as one line: `1920×1080 · 29.97 fps`; a still has no rate, a file with no size says nothing.
    pub fn detail(&self) -> String {
        if self.width == 0 || self.height == 0 {
            return String::new();
        }
        let size = format!("{}×{}", self.width, self.height);
        if self.still || self.rate <= 0.0 {
            return size;
        }
        let rate = format!("{:.2}", self.rate);
        let rate = rate.trim_end_matches('0').trim_end_matches('.');
        format!("{size} · {rate} fps")
    }
}

/// The badge over the picture of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Badge {
    /// A vector picture (SVG).
    Vector,
    /// A still picture.
    Still,
    /// A file of a linked folder that is only sound.
    Sound,
    /// How long a video or a sound lasts, `MM:SS`.
    Length(String),
}

/// `MM:SS`, the seconds rounded up.
pub fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0).ceil() as u64;
    format!("{:02}:{:02}", whole / 60, whole % 60)
}

// ---- What a tab lists ----

/// What is drawn in a picture.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    /// The thumbnails of the video of this asset.
    Video(String),
    /// The poster of a file of a linked folder, which is not one of the show's media yet.
    File(PathBuf),
    Generator(cells::Swatch),
}

/// A tile: a picture over its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// What a drag of it carries.
    pub payload: String,
    /// The asset it is, for a file.
    pub asset: Option<String>,
    /// The file it is, for one of a linked folder.
    pub path: Option<PathBuf>,
    /// Whether the file of a linked folder is a favourite; none for any other tile.
    pub favorite: Option<bool>,
    pub name: Word,
    pub picture: Picture,
    pub badge: Option<Badge>,
    pub codec: String,
    /// The size and the rate, as [`Info::detail`] says them.
    pub detail: String,
    pub state: Media,
    /// A clip of the grid plays it.
    pub using: bool,
}

/// An effect, as a card of its name and what it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub payload: String,
    pub name: Word,
    pub hint: Option<Word>,
    /// It moves with time.
    pub animated: bool,
    /// It only works on the composition.
    pub composition_only: bool,
    /// The kind of the effect, for the double click.
    pub kind: Dragged,
    /// The presets of this effect, to add it with.
    pub presets: Vec<Chip>,
}

/// A preset of an effect, as a small key under its card.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub id: String,
    pub name: String,
}

/// A preset that is a card of its own: one of a graph effect, or a stack of effects.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetCard {
    pub id: String,
    pub name: String,
    /// How many effects a stack holds.
    pub stack: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Heading(Word),
    Tile(Tile),
    Card(Card),
    /// A preset to add with a click.
    Preset(PresetCard),
    /// The key that opens the list of presets.
    Manage,
    /// The head of the files of one folder, which folds them away.
    Group(Group),
}

/// The files of one folder of the library, under a head that names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub path: PathBuf,
    /// The root of the linked folder and the way down to this one, as the folder choice names it.
    pub label: String,
    /// How many files it holds, shown or not.
    pub count: usize,
    pub collapsed: bool,
    /// It is a folder linked to the library (not one inside it), which can be unlinked.
    pub root: bool,
    /// A linked folder that cannot be read now.
    pub offline: bool,
}

/// The media of the show that match `filter`, in the order of the show. A kind other than all needs the file to have
/// been read, as the backend's search does.
pub fn media(
    videos: &[VideoAsset],
    infos: &HashMap<String, Info>,
    state: &cells::Library,
    on_air: &HashSet<String>,
    filter: &Filter,
) -> Vec<Entry> {
    let query = filter.query.trim().to_lowercase();
    videos
        .iter()
        .filter(|video| query.is_empty() || video.name.to_lowercase().contains(&query))
        .filter(|video| match filter.kind {
            Kind::All => true,
            Kind::Sound => video.is_sound(),
            Kind::Video | Kind::Image => infos
                .get(&video.id)
                .is_some_and(|info| !info.sound && info.still == (filter.kind == Kind::Image)),
        })
        .map(|video| {
            let info = infos.get(&video.id);
            Entry::Tile(Tile {
                payload: payload(&Dragged::Asset(video.id.clone())),
                asset: Some(video.id.clone()),
                path: None,
                favorite: None,
                name: Word::raw(&video.name),
                picture: Picture::Video(video.id.clone()),
                badge: info.map(|info| {
                    if info.vector {
                        Badge::Vector
                    } else if info.still {
                        Badge::Still
                    } else {
                        Badge::Length(clock(info.seconds))
                    }
                }),
                codec: info.map(|info| info.codec.clone()).unwrap_or_default(),
                detail: info.map(Info::detail).unwrap_or_default(),
                state: state.media(&video.id),
                using: on_air.contains(&video.id),
            })
        })
        .collect()
}

/// The assets that clips of the grid which are on air play.
pub fn on_air<'a>(vj: &Vj, playing: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let playing: HashSet<&str> = playing.into_iter().collect();
    vj.layers
        .iter()
        .flat_map(|layer| &layer.clips)
        .filter(|clip| playing.contains(clip.id.as_str()) && !clip.asset.is_empty())
        .map(|clip| clip.asset.clone())
        .collect()
}

/// The generators built in, in the order they are offered.
const STANDARD: [&str; 16] = [
    "solid",
    "strobe",
    "gradient",
    "bars",
    "noise",
    "text",
    "animatedText",
    "countdown",
    "clock",
    "qrCode",
    "outline",
    "chaser",
    "spectrum",
    "waveform",
    "particles",
    "liveInput",
];

/// The words of the graphs built in.
const GRAPH_WORDS: [(&str, &str); 29] = [
    ("builtin/line-weave", "vj.generator.lineWeave"),
    ("builtin/chromatic-drift", "vj.generator.chromaticDrift"),
    ("builtin/radial-rings", "vj.generator.radialRings"),
    (
        "builtin/tilted-checkerboard",
        "vj.generator.tiltedCheckerboard",
    ),
    ("builtin/line-landscape", "vj.generator.lineLandscape"),
    ("builtin/crossing-waves", "vj.generator.crossingWaves"),
    ("builtin/spiral-bloom", "vj.generator.spiralBloom"),
    ("builtin/pulse-tunnel", "vj.generator.pulseTunnel"),
    ("builtin/geometric-tiles", "vj.generator.geometricTiles"),
    ("builtin/noise-field", "vj.generator.noiseField"),
    ("builtin/voronoi-cells", "vj.generator.voronoiCells"),
    ("builtin/kaleido-bloom", "vj.generator.kaleidoBloom"),
    ("builtin/glow-rings", "vj.generator.glowRings"),
    ("builtin/feedback-tunnel", "vj.generator.feedbackTunnel"),
    ("builtin/logo-rain", "vj.generator.logoRain"),
    ("builtin/logo-3d", "vj.generator.logo3d"),
    ("builtin/shader-plasma", "vj.generator.shaderPlasma"),
    ("builtin/wipe", "vj.mixer.wipe"),
    ("builtin/noise-dissolve", "vj.mixer.noiseDissolve"),
    ("builtin/circle-reveal", "vj.mixer.circleReveal"),
    ("builtin/brush-strokes", "vj.mixer.brushStrokes"),
    ("builtin/ink-spread", "vj.mixer.inkSpread"),
    ("builtin/burning-paper", "vj.mixer.burningPaper"),
    ("builtin/shattered-glass", "vj.mixer.shatteredGlass"),
    ("builtin/digital-glitch", "vj.mixer.digitalGlitch"),
    ("builtin/soft-glow", "vj.graphEffect.softGlow"),
    ("builtin/echo-trails", "vj.graphEffect.echoTrails"),
    ("builtin/rgb-split", "vj.graphEffect.rgbSplit"),
    ("builtin/kaleido-mirror", "vj.graphEffect.kaleidoMirror"),
];

/// The key of the words of a built-in graph.
pub fn graph_key(id: &str) -> Option<&'static str> {
    let (_, key) = GRAPH_WORDS.iter().find(|(patch, _)| *patch == id)?;
    Some(key)
}

/// The words of a graph: its key when it is built in, else the name it was given.
pub fn graph_word(id: &str, name: &str) -> Word {
    graph_key(id).map_or_else(|| Word::raw(name), Word::key)
}

fn generator_of(kind: &str) -> Option<Generator> {
    serde_json::from_value(serde_json::json!({ "kind": kind })).ok()
}

/// The generators: those built in, then the graphs (built in, then the show's own).
pub fn generators(vj: &Vj) -> Vec<Entry> {
    let tile = |generator: Generator, name: Word| {
        Entry::Tile(Tile {
            payload: payload(&Dragged::Generator(generator.clone())),
            asset: None,
            path: None,
            favorite: None,
            name,
            picture: Picture::Generator(cells::swatch(&generator, &vj.graphs)),
            badge: None,
            codec: String::new(),
            detail: String::new(),
            state: Media::Ready,
            using: false,
        })
    };
    let mut out = vec![Entry::Heading(Word::key("vj.generators.standard"))];
    out.extend(STANDARD.iter().filter_map(|kind| {
        Some(tile(
            generator_of(kind)?,
            Word::key(format!("vj.generator.{kind}")),
        ))
    }));
    out.push(Entry::Heading(Word::key("vj.generators.graphs")));
    let own = vj
        .graphs
        .patches
        .iter()
        .filter(|patch| patch.kind == PatchKind::Generator);
    out.extend(generator_presets().iter().chain(own).map(|patch| {
        tile(
            Generator::Graph {
                patch: patch.id.clone(),
                values: Default::default(),
                media: Default::default(),
            },
            graph_word(&patch.id, &patch.name),
        )
    }));
    out
}

/// The effects by category, then the graphs that make effects (built in, then the show's own), then the presets that
/// are cards of their own, and the key of the list of presets. A preset of one effect is a key under its card.
pub fn effects(vj: &Vj, presets: &[EffectPreset]) -> Vec<Entry> {
    let chips = |kind: &str| -> Vec<Chip> {
        presets::fitting(presets, Some(kind))
            .map(|preset| Chip {
                id: preset.id.clone(),
                name: preset.name.clone(),
            })
            .collect()
    };
    let mut out = Vec::new();
    for category in CATEGORIES {
        let listed: Vec<_> = catalog()
            .iter()
            .filter(|spec| spec.category == category)
            .collect();
        if listed.is_empty() {
            continue;
        }
        out.push(Entry::Heading(Word::key(format!(
            "vj.effect.cat.{category}"
        ))));
        out.extend(listed.into_iter().map(|spec| {
            let kind = Dragged::Effect(spec.name.to_owned());
            Entry::Card(Card {
                payload: payload(&kind),
                name: Word::key(format!("vj.effect.{}", spec.name)),
                hint: Some(Word::key(format!("vj.effect.{}.hint", spec.name))),
                animated: spec.animated,
                composition_only: spec.composition_only,
                kind,
                presets: chips(spec.name),
            })
        }));
    }
    let own = vj
        .graphs
        .patches
        .iter()
        .filter(|patch| patch.kind == PatchKind::Effect);
    let graphs: Vec<_> = effect_presets().iter().chain(own).collect();
    let of_graphs = presets::fitting(presets, Some("graph")).collect::<Vec<_>>();
    if !graphs.is_empty() || !of_graphs.is_empty() {
        out.push(Entry::Heading(Word::key("vj.effect.graphs")));
        out.extend(graphs.into_iter().map(|patch| {
            let kind = Dragged::GraphEffect(patch.id.clone());
            Entry::Card(Card {
                payload: payload(&kind),
                name: graph_word(&patch.id, &patch.name),
                hint: None,
                animated: false,
                composition_only: false,
                kind,
                presets: Vec::new(),
            })
        }));
        out.extend(of_graphs.into_iter().map(|preset| {
            Entry::Preset(PresetCard {
                id: preset.id.clone(),
                name: preset.name.clone(),
                stack: None,
            })
        }));
    }
    let stacks: Vec<_> = presets
        .iter()
        .filter_map(|preset| match presets::kind(preset) {
            Fits::Stack(n) => Some(Entry::Preset(PresetCard {
                id: preset.id.clone(),
                name: preset.name.clone(),
                stack: Some(n),
            })),
            Fits::Effect(_) => None,
        })
        .collect();
    if !stacks.is_empty() {
        out.push(Entry::Heading(Word::key("vj.preset.stacks")));
        out.extend(stacks);
    }
    out.push(Entry::Manage);
    out
}

// ---- Where each entry sits ----

/// A box of the panel, in pixels from the top left of its list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The entries of a tab laid out in the width of the panel: tiles and cards fill rows of as many columns as fit,
/// each at least as wide as the tab says, and a heading takes a row of its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flow {
    pub rects: Vec<Rect>,
    /// The height of the whole list.
    pub height: f32,
}

impl Flow {
    /// The entry the arrows go to from the entry `at` (none yet: the first): `across` is by one, and `down` is to the
    /// row under it (or, negative, over it), at the nearest column. A heading is passed over.
    pub fn step(
        &self,
        entries: &[Entry],
        at: Option<usize>,
        across: i32,
        down: i32,
    ) -> Option<usize> {
        let picked = |place: &usize| !matches!(entries.get(*place), None | Some(Entry::Heading(_)));
        let places = 0..self.rects.len().min(entries.len());
        let Some(from) = at.and_then(|at| self.rects.get(at).map(|rect| (at, rect))) else {
            return places.into_iter().find(picked);
        };
        let (at, rect) = from;
        let next = if down == 0 {
            if across > 0 {
                (at + 1..places.end).find(picked)
            } else {
                (0..at).rev().find(picked)
            }
        } else {
            places
                .filter(picked)
                .filter(|place| {
                    let y = self.rects[*place].y;
                    if down > 0 { y > rect.y } else { y < rect.y }
                })
                .min_by(|a, b| {
                    let far = |place: &usize| {
                        let to = &self.rects[*place];
                        ((to.y - rect.y).abs(), (to.x - rect.x).abs())
                    };
                    far(a)
                        .partial_cmp(&far(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        };
        Some(next.unwrap_or(at))
    }
}

const PAD: f32 = 12.0;
/// Under a picture: the name and the codec, and (for a file that was read) the size and the rate.
const NAME_H: f32 = 22.0;
const CAPTION_H: f32 = 38.0;
const CARD_H: f32 = 60.0;
/// A preset key under a card, and the gap above it.
const CHIP_H: f32 = 20.0;
const CHIP_GAP: f32 = 4.0;
/// The key of the list of presets: its box, and the space around it.
const MANAGE: (f32, f32) = (176.0, 26.0);
/// The head of the files of a folder.
pub const GROUP_H: f32 = 26.0;

struct Grid {
    min: f32,
    gap_x: f32,
    gap_y: f32,
    /// The height of a heading and the space under it.
    heading: (f32, f32),
    /// The space a heading takes above it, past the gap of the row before.
    section: f32,
}

fn grid_of(tab: Tab) -> Grid {
    match tab {
        Tab::Effects => Grid {
            min: 176.0,
            gap_x: 6.0,
            gap_y: 6.0,
            heading: (14.0, 6.0),
            section: 8.0,
        },
        Tab::Media | Tab::Generators => Grid {
            min: 112.0,
            gap_x: 10.0,
            gap_y: 14.0,
            heading: (23.0, 14.0),
            section: 0.0,
        },
    }
}

/// Lays `entries` out in `width` pixels.
pub fn flow(entries: &[Entry], tab: Tab, width: f32) -> Flow {
    let grid = grid_of(tab);
    let inner = (width - 2.0 * PAD).max(grid.min);
    let columns = (((inner + grid.gap_x) / (grid.min + grid.gap_x)).floor() as usize).max(1);
    let cell_w = (inner - (columns - 1) as f32 * grid.gap_x) / columns as f32;
    let mut rects = Vec::with_capacity(entries.len());
    let mut y = PAD;
    let mut column = 0;
    let mut row_h: f32 = 0.0;
    for entry in entries {
        if let Entry::Manage = entry {
            if column > 0 {
                y += row_h + grid.gap_y;
                column = 0;
                row_h = 0.0;
            }
            rects.push(Rect {
                x: PAD,
                y: y + 4.0,
                w: MANAGE.0.min(inner),
                h: MANAGE.1,
            });
            y += 4.0 + MANAGE.1 + grid.gap_y;
            continue;
        }
        if let Entry::Group(_) = entry {
            if column > 0 {
                y += row_h + grid.gap_y;
                column = 0;
                row_h = 0.0;
            }
            if !rects.is_empty() {
                y += 6.0;
            }
            rects.push(Rect {
                x: PAD,
                y,
                w: inner,
                h: GROUP_H,
            });
            y += GROUP_H + 8.0;
            continue;
        }
        if let Entry::Heading(_) = entry {
            if column > 0 {
                y += row_h + grid.gap_y;
                column = 0;
                row_h = 0.0;
            }
            if !rects.is_empty() {
                y += grid.section;
            }
            rects.push(Rect {
                x: PAD,
                y,
                w: inner,
                h: grid.heading.0,
            });
            y += grid.heading.0 + grid.heading.1;
            continue;
        }
        let h = match entry {
            Entry::Card(card) => CARD_H + card.presets.len() as f32 * (CHIP_H + CHIP_GAP),
            Entry::Preset(_) => CARD_H,
            Entry::Tile(tile) if tile.detail.is_empty() => cell_w * 9.0 / 16.0 + NAME_H,
            _ => cell_w * 9.0 / 16.0 + CAPTION_H,
        };
        rects.push(Rect {
            x: PAD + column as f32 * (cell_w + grid.gap_x),
            y,
            w: cell_w,
            h,
        });
        row_h = row_h.max(h);
        column += 1;
        if column == columns {
            y += row_h + grid.gap_y;
            column = 0;
            row_h = 0.0;
        }
    }
    if column > 0 {
        y += row_h + grid.gap_y;
    }
    Flow {
        rects,
        height: if entries.is_empty() {
            0.0
        } else {
            y - grid.gap_y + PAD
        },
    }
}

// ---- What a drag carries, and what a drop does ----

/// What is dragged from the library (or from a cell of the grid).
#[derive(Debug, Clone, PartialEq)]
pub enum Dragged {
    Clip(String),
    Asset(String),
    Generator(Generator),
    /// An effect by its kind.
    Effect(String),
    /// A graph that makes an effect, by its patch.
    GraphEffect(String),
    /// A file of a linked folder, which joins the show's media where it is dropped.
    File(PathBuf),
}

/// What a drag of `dragged` carries as plain text.
pub fn payload(dragged: &Dragged) -> String {
    match dragged {
        Dragged::Clip(id) => cells::payload(id),
        Dragged::Asset(id) => format!("asset:{id}"),
        Dragged::Generator(generator) => format!(
            "generator:{}",
            serde_json::to_string(generator).unwrap_or_default()
        ),
        Dragged::Effect(kind) => format!("effect:{kind}"),
        Dragged::GraphEffect(patch) => format!("graph-effect:{patch}"),
        Dragged::File(path) => format!("library-file:{}", path.display()),
    }
}

/// What a text a drag carried names.
pub fn dragged(text: &str) -> Option<Dragged> {
    let named = |prefix: &str| text.strip_prefix(prefix).filter(|name| !name.is_empty());
    if let Some(clip) = cells::dragged(text) {
        return Some(Dragged::Clip(clip.to_owned()));
    }
    if let Some(asset) = named("asset:") {
        return Some(Dragged::Asset(asset.to_owned()));
    }
    if let Some(json) = named("generator:") {
        return serde_json::from_str(json).ok().map(Dragged::Generator);
    }
    if let Some(kind) = named("effect:") {
        return Some(Dragged::Effect(kind.to_owned()));
    }
    if let Some(path) = named("library-file:") {
        return Some(Dragged::File(PathBuf::from(path)));
    }
    named("graph-effect:").map(|patch| Dragged::GraphEffect(patch.to_owned()))
}

impl Dragged {
    /// An effect, which goes on a stack rather than in a cell.
    pub fn is_effect(&self) -> bool {
        matches!(self, Self::Effect(_) | Self::GraphEffect(_))
    }
}

/// Whether the effect `kind` works only on the composition.
fn composition_only(kind: &str) -> bool {
    catalog()
        .iter()
        .any(|spec| spec.name == kind && spec.composition_only)
}

/// The edit of adding the effect `dragged` carries to the stack of `target`; none when it is not an effect or the
/// stack does not take it (an effect for the composition only is not for a clip, a layer or a group).
pub fn effect_op(dragged: &Dragged, target: &EffectTarget) -> Option<VjOp> {
    match dragged {
        Dragged::Effect(kind) => (*target == EffectTarget::Composition || !composition_only(kind))
            .then(|| VjOp::AddEffect {
                target: target.clone(),
                kind: kind.clone(),
            }),
        Dragged::GraphEffect(patch) => Some(VjOp::AddGraphEffect {
            target: target.clone(),
            patch: patch.clone(),
        }),
        _ => None,
    }
}

/// The edit of dropping `dragged` on `layer` at `at`, with `over` the clip already in the cell: a clip, a file or a
/// generator fills the cell (or opens columns), an effect goes on the clip it lands on.
pub fn drop_op(dragged: &Dragged, layer: &str, at: DropAt, over: Option<&str>) -> Option<VjOp> {
    let source = match dragged {
        Dragged::Clip(clip) => return cells::drop_op(clip, layer, at, over),
        Dragged::Asset(asset) => DropSource::Video {
            asset: asset.clone(),
        },
        Dragged::Generator(generator) => DropSource::Generator {
            generator: generator.clone(),
        },
        // A file of a folder is imported first, which the window does (`App::project_drop_vj`).
        Dragged::File(_) => return None,
        Dragged::Effect(_) | Dragged::GraphEffect(_) => {
            return match (at, over) {
                (DropAt::Cell { .. }, Some(clip)) => {
                    effect_op(dragged, &EffectTarget::Clip(clip.to_owned()))
                }
                _ => None,
            };
        }
    };
    Some(VjOp::DropClips {
        sources: vec![source],
        layer: layer.to_owned(),
        at,
    })
}

// ---- Which stack an effect goes to ----

/// The stack the inspector shows on its tab, which an effect dropped on it goes to.
pub fn stack_target(
    vj: &Vj,
    tab: Inspected,
    focus: &Focus<'_>,
    group: Option<&str>,
) -> Option<EffectTarget> {
    match tab {
        Inspected::Clip => focus
            .clip
            .and_then(|id| vj.find_clip(id))
            .map(|(_, clip)| EffectTarget::Clip(clip.id.clone())),
        Inspected::Layer => focus
            .layer
            .and_then(|id| vj.layers.iter().find(|layer| layer.id == id))
            .or_else(|| {
                focus
                    .clip
                    .and_then(|id| vj.find_clip(id))
                    .map(|(layer, _)| layer)
            })
            .map(|layer| EffectTarget::Layer(layer.id.clone())),
        Inspected::Group => group
            .and_then(|id| vj.groups.iter().find(|g| g.id == id))
            .map(|group| EffectTarget::Group(group.id.clone())),
        Inspected::Composition => Some(EffectTarget::Composition),
        Inspected::Dashboard | Inspected::Mappings => None,
    }
}

/// The stack a double click on an effect of the library adds it to: the composition's on its tab, the group's on
/// its tab, else the selected clip's (unless the Layer tab is up), else the selected layer's, else the deck's first.
pub fn browser_target(
    vj: &Vj,
    tab: Inspected,
    focus: &Focus<'_>,
    group: Option<&str>,
) -> Option<EffectTarget> {
    let clip = focus
        .clip
        .and_then(|id| vj.find_clip(id))
        .map(|(_, clip)| EffectTarget::Clip(clip.id.clone()));
    match tab {
        Inspected::Composition => Some(EffectTarget::Composition),
        Inspected::Group if group.is_some_and(|id| vj.groups.iter().any(|g| g.id == id)) => {
            group.map(|id| EffectTarget::Group(id.to_owned()))
        }
        Inspected::Layer => None,
        _ => clip,
    }
    .or_else(|| {
        focus
            .layer
            .and_then(|id| vj.layers.iter().find(|layer| layer.id == id))
            .or_else(|| vj.layers.iter().find(|layer| !layer.global))
            .or_else(|| vj.layers.first())
            .map(|layer| EffectTarget::Layer(layer.id.clone()))
    })
}

/// The edit of a double click on an effect: it goes where `target` says, except that an effect for the composition
/// only goes there whatever is selected. The target the stack is shown on is told back, to bring its tab forward.
pub fn add_op(dragged: &Dragged, target: Option<EffectTarget>) -> Option<(VjOp, EffectTarget)> {
    let to = match dragged {
        Dragged::Effect(kind) if composition_only(kind) => EffectTarget::Composition,
        _ => target?,
    };
    effect_op(dragged, &to).map(|op| (op, to))
}

/// The stack a preset is added to when its key is clicked: the composition's for an effect that only works there, else
/// the one `target` says.
pub fn preset_target(composition_only: bool, target: Option<EffectTarget>) -> Option<EffectTarget> {
    if composition_only {
        Some(EffectTarget::Composition)
    } else {
        target
    }
}

// ---- Show in media ----

/// The asset of the clip `clip`, for its "Show in media browser".
pub fn asset_of(vj: &Vj, clip: &str) -> Option<String> {
    let (_, clip) = vj.find_clip(clip)?;
    (!clip.asset.is_empty()).then(|| clip.asset.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(id: &str, name: &str) -> VideoAsset {
        VideoAsset {
            id: id.into(),
            name: name.into(),
            file: format!("video/{name}"),
            link: None,
            bpm: None,
            favorite: false,
        }
    }

    fn info(still: bool) -> Info {
        Info {
            still,
            vector: false,
            sound: false,
            seconds: 61.2,
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            rate: 29.97,
        }
    }

    fn names(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Tile(tile) => Some(tile.name.clone()),
                _ => None,
            })
            .map(|word| match word {
                Word::Raw(text) => text,
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn videos() -> Vec<VideoAsset> {
        vec![
            asset("a", "Tunnel.mp4"),
            asset("b", "Logo.png"),
            asset("c", "tunnel-2.mov"),
        ]
    }

    fn infos() -> HashMap<String, Info> {
        HashMap::from([
            ("a".to_owned(), info(false)),
            ("b".to_owned(), info(true)),
            ("c".to_owned(), info(false)),
        ])
    }

    fn list(filter: &Filter) -> Vec<String> {
        names(&media(
            &videos(),
            &infos(),
            &cells::Library::default(),
            &HashSet::new(),
            filter,
        ))
    }

    #[test]
    fn the_media_should_keep_the_order_of_the_show() {
        assert_eq!(
            list(&Filter::default()),
            ["Tunnel.mp4", "Logo.png", "tunnel-2.mov"]
        );
    }

    #[test]
    fn a_search_should_match_part_of_a_name_whatever_its_case() {
        let filter = Filter {
            query: "  TUNNEL ".into(),
            kind: Kind::All,
        };
        assert_eq!(list(&filter), ["Tunnel.mp4", "tunnel-2.mov"]);
    }

    #[test]
    fn a_kind_should_keep_only_videos_or_only_images() {
        let only = |kind| {
            list(&Filter {
                query: String::new(),
                kind,
            })
        };
        assert_eq!(only(Kind::Video), ["Tunnel.mp4", "tunnel-2.mov"]);
        assert_eq!(only(Kind::Image), ["Logo.png"]);
        assert!(only(Kind::Sound).is_empty());
    }

    #[test]
    fn a_kind_should_leave_out_a_file_that_was_not_read_yet() {
        let tiles = media(
            &videos(),
            &HashMap::new(),
            &cells::Library::default(),
            &HashSet::new(),
            &Filter {
                query: String::new(),
                kind: Kind::Video,
            },
        );
        assert!(tiles.is_empty());
    }

    #[test]
    fn a_file_should_say_what_it_is_in_its_badge() {
        let tiles = media(
            &videos(),
            &infos(),
            &cells::Library::default(),
            &HashSet::new(),
            &Filter::default(),
        );
        let badge = |at: usize| match &tiles[at] {
            Entry::Tile(tile) => tile.badge.clone(),
            _ => None,
        };
        assert_eq!(badge(0), Some(Badge::Length("01:02".into())));
        assert_eq!(badge(1), Some(Badge::Still));
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(3599.1), "60:00");
    }

    #[test]
    fn a_file_a_clip_plays_should_show_it_is_in_use_and_how_it_is() {
        let mut state = cells::Library::default();
        state.offline.insert("b".into());
        let tiles = media(
            &videos(),
            &infos(),
            &state,
            &HashSet::from(["a".to_owned()]),
            &Filter::default(),
        );
        let tile = |at: usize| match &tiles[at] {
            Entry::Tile(tile) => tile.clone(),
            _ => panic!("a tile"),
        };
        assert!(tile(0).using && !tile(1).using);
        assert_eq!(tile(1).state, Media::Offline);
        assert_eq!(tile(0).state, Media::Processing);
    }

    #[test]
    fn the_assets_on_air_should_be_those_of_the_clips_that_play() {
        let (mut vj, _, clip) = show();
        vj.layers[0].clips[0].asset = "a".into();
        assert_eq!(
            on_air(&vj, [clip.as_str()]),
            HashSet::from(["a".to_owned()])
        );
        assert!(
            on_air(&vj, []).is_empty(),
            "a clip that does not play adds none"
        );
        vj.layers[0].clips[0].asset.clear();
        assert!(
            on_air(&vj, [clip.as_str()]).is_empty(),
            "a generator has no asset"
        );
    }

    #[test]
    fn the_generators_should_list_the_standard_ones_then_the_graphs() {
        let entries = generators(&Vj::default());
        let headings: Vec<_> = entries
            .iter()
            .filter(|e| matches!(e, Entry::Heading(_)))
            .collect();
        assert_eq!(headings.len(), 2);
        assert!(
            matches!(&entries[0], Entry::Heading(w) if *w == Word::key("vj.generators.standard"))
        );
        let standard = entries[1..=STANDARD.len()]
            .iter()
            .filter(|e| matches!(e, Entry::Tile(_)))
            .count();
        assert_eq!(standard, STANDARD.len());
        assert!(
            entries.len() > STANDARD.len() + 4,
            "the graph presets follow"
        );
    }

    #[test]
    fn a_graph_of_the_show_should_come_after_those_built_in_with_its_own_name() {
        let mut vj = Vj::default();
        vj.graphs.patches.push(xhape_project::graph::Patch {
            id: "mine".into(),
            name: "My graph".into(),
            kind: PatchKind::Generator,
            ..generator_presets()[0].clone()
        });
        let entries = generators(&vj);
        let Some(Entry::Tile(last)) = entries.last() else {
            panic!("a tile");
        };
        assert_eq!(last.name, Word::raw("My graph"));
        let Some(Entry::Tile(first)) = entries
            .iter()
            .find(|e| matches!(e, Entry::Tile(t) if t.payload.contains("graph")))
        else {
            panic!("a graph");
        };
        assert!(
            matches!(first.name, Word::Key(_)),
            "a built-in one has words"
        );
    }

    #[test]
    fn the_effects_should_come_by_category_in_the_order_of_the_catalogue() {
        let entries = effects(&Vj::default(), &[]);
        let headings: Vec<_> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Heading(Word::Key(key)) => Some(key.clone()),
                _ => None,
            })
            .collect();
        assert!(headings[0].starts_with("vj.effect.cat."));
        assert_eq!(
            headings.last().map(String::as_str),
            Some("vj.effect.graphs")
        );
        let cards = entries
            .iter()
            .filter(|e| matches!(e, Entry::Card(_)))
            .count();
        assert!(cards >= catalog().len(), "every kind has a card");
        let only = entries
            .iter()
            .any(|e| matches!(e, Entry::Card(c) if c.composition_only));
        assert!(only, "an effect for the composition says so");
    }

    fn preset(id: &str, name: &str, kinds: &[&str]) -> EffectPreset {
        EffectPreset {
            id: id.into(),
            name: name.into(),
            effects: kinds
                .iter()
                .map(|kind| xhape_project::vj_presets::PresetEffect {
                    settings: serde_json::json!({ "effect": kind })
                        .as_object()
                        .cloned()
                        .unwrap(),
                    modulation: Default::default(),
                    bypass: false,
                })
                .collect(),
        }
    }

    #[test]
    fn a_preset_of_one_effect_should_sit_under_its_card_and_the_others_in_cards_of_their_own() {
        let presets = [
            preset("1", "Warm", &["tint"]),
            preset("2", "Look", &["tint", "blur"]),
            preset("3", "Mine", &["graph"]),
        ];
        let entries = effects(&Vj::default(), &presets);
        let tint = entries
            .iter()
            .find_map(|e| match e {
                Entry::Card(c) if c.kind == Dragged::Effect("tint".into()) => Some(c),
                _ => None,
            })
            .unwrap();
        assert_eq!(tint.presets.len(), 1);
        assert_eq!(tint.presets[0].name, "Warm");
        let cards: Vec<_> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Preset(card) => Some((card.name.as_str(), card.stack)),
                _ => None,
            })
            .collect();
        assert_eq!(cards, [("Mine", None), ("Look", Some(2))]);
        assert!(
            entries
                .iter()
                .any(|e| matches!(e, Entry::Heading(Word::Key(k)) if k == "vj.preset.stacks"))
        );
        assert_eq!(entries.last(), Some(&Entry::Manage));
        // With no preset the list still ends in the key that manages them.
        assert_eq!(effects(&Vj::default(), &[]).last(), Some(&Entry::Manage));
    }

    #[test]
    fn a_card_with_presets_should_be_taller_and_the_manage_key_should_take_a_row() {
        let presets = [
            preset("1", "Warm", &["tint"]),
            preset("2", "Cold", &["tint"]),
        ];
        let plain = effects(&Vj::default(), &[]);
        let rich = effects(&Vj::default(), &presets);
        let first_tint = |entries: &[Entry]| {
            entries
                .iter()
                .position(
                    |e| matches!(e, Entry::Card(c) if c.kind == Dragged::Effect("tint".into())),
                )
                .unwrap()
        };
        let a = flow(&plain, Tab::Effects, 560.0);
        let b = flow(&rich, Tab::Effects, 560.0);
        assert_eq!(a.rects[first_tint(&plain)].h, CARD_H);
        assert_eq!(
            b.rects[first_tint(&rich)].h,
            CARD_H + 2.0 * (CHIP_H + CHIP_GAP)
        );
        let manage = b.rects.last().unwrap();
        assert_eq!(manage.x, PAD);
        assert!(manage.y + manage.h < b.height);
    }

    #[test]
    fn the_arrows_should_go_from_entry_to_entry_past_the_headings() {
        let entries = vec![
            Entry::Heading(Word::raw("a")),
            Entry::Manage,
            Entry::Manage,
            Entry::Heading(Word::raw("b")),
            Entry::Manage,
        ];
        let at = |x: f32, y: f32| Rect {
            x,
            y,
            w: 10.0,
            h: 10.0,
        };
        let flow = Flow {
            rects: vec![
                at(0.0, 0.0),
                at(0.0, 20.0),
                at(20.0, 20.0),
                at(0.0, 40.0),
                at(0.0, 60.0),
            ],
            height: 80.0,
        };
        let step = |from, across, down| flow.step(&entries, from, across, down);
        assert_eq!(step(None, 1, 0), Some(1));
        assert_eq!(step(Some(2), 1, 0), Some(4));
        assert_eq!(step(Some(1), -1, 0), Some(1));
        assert_eq!(step(Some(2), 0, 1), Some(4));
        assert_eq!(step(Some(4), 0, -1), Some(1));
        assert_eq!(Flow::default().step(&[], None, 1, 0), None);
    }

    #[test]
    fn a_preset_of_an_effect_for_the_composition_only_should_go_there() {
        let layer = Some(EffectTarget::Layer("l".into()));
        assert_eq!(
            preset_target(true, layer.clone()),
            Some(EffectTarget::Composition)
        );
        assert_eq!(preset_target(false, layer.clone()), layer);
        assert_eq!(preset_target(false, None), None);
    }

    #[test]
    fn a_flow_should_fill_rows_and_give_a_heading_a_row_of_its_own() {
        let entries = generators(&Vj::default());
        let wide = flow(&entries, Tab::Generators, 420.0);
        assert_eq!(wide.rects.len(), entries.len());
        // 396 pixels hold three columns of at least 112 with a gap of 10.
        let first = wide.rects[1];
        let second = wide.rects[2];
        let fourth = wide.rects[4];
        assert_eq!(first.y, second.y);
        assert!(fourth.y > first.y && fourth.x == first.x);
        let width = (396.0 - 20.0) / 3.0;
        assert!((first.w - width).abs() < 0.01);
        assert!((first.h - (width * 9.0 / 16.0 + 22.0)).abs() < 0.01);
        let heading = wide.rects[0];
        assert_eq!((heading.x, heading.w), (12.0, 396.0));
        let graphs = wide.rects[STANDARD.len() + 1];
        assert_eq!(graphs.w, 396.0, "the second heading too");
        assert!(wide.height > graphs.y);
        let narrow = flow(&entries, Tab::Generators, 200.0);
        assert_eq!(narrow.rects[2].x, narrow.rects[1].x, "one column");
        assert!(narrow.height > wide.height);
    }

    #[test]
    fn a_file_should_say_its_size_and_rate_in_one_line() {
        assert_eq!(info(false).detail(), "1920×1080 · 29.97 fps");
        let mut round = info(false);
        round.rate = 30.0;
        assert_eq!(round.detail(), "1920×1080 · 30 fps");
        assert_eq!(info(true).detail(), "1920×1080");
        let mut unread = info(false);
        unread.width = 0;
        assert_eq!(unread.detail(), "");
    }

    #[test]
    fn a_flow_of_nothing_should_have_no_height() {
        assert_eq!(flow(&[], Tab::Media, 500.0), Flow::default());
    }

    #[test]
    fn a_flow_should_end_a_short_row_before_a_heading() {
        let entries = effects(&Vj::default(), &[]);
        let laid = flow(&entries, Tab::Effects, 560.0);
        let mut last_row = None;
        for (entry, rect) in entries.iter().zip(&laid.rects) {
            if let Some((y, h)) = last_row
                && matches!(entry, Entry::Heading(_))
            {
                assert!(rect.y >= y + h, "a heading is under the row before it");
            }
            last_row = match entry {
                Entry::Card(_) => Some((rect.y, rect.h)),
                _ => None,
            };
        }
        assert!(laid.rects.iter().all(|r| r.x + r.w <= 560.0 - 12.0 + 0.01));
    }

    #[test]
    fn what_a_drag_carries_should_name_what_was_dragged() {
        for dragged in [
            Dragged::Clip("c1".into()),
            Dragged::Asset("a".into()),
            Dragged::Generator(generator_of("gradient").unwrap()),
            Dragged::Effect("hue".into()),
            Dragged::GraphEffect("builtin/soft-glow".into()),
        ] {
            assert_eq!(super::dragged(&payload(&dragged)), Some(dragged));
        }
        assert_eq!(super::dragged("hello"), None);
        assert_eq!(super::dragged("asset:"), None);
        assert_eq!(super::dragged("generator:{nonsense"), None);
    }

    #[test]
    fn a_file_dropped_on_a_cell_should_become_a_clip_there() {
        let at = DropAt::Cell { column: "c".into() };
        assert_eq!(
            drop_op(&Dragged::Asset("a".into()), "l", at.clone(), Some("old")),
            Some(VjOp::DropClips {
                sources: vec![DropSource::Video { asset: "a".into() }],
                layer: "l".into(),
                at,
            })
        );
    }

    #[test]
    fn a_generator_dropped_between_two_clips_should_open_a_column() {
        let at = DropAt::Before { column: "c".into() };
        let generator = generator_of("bars").unwrap();
        assert_eq!(
            drop_op(
                &Dragged::Generator(generator.clone()),
                "l",
                at.clone(),
                None
            ),
            Some(VjOp::DropClips {
                sources: vec![DropSource::Generator { generator }],
                layer: "l".into(),
                at,
            })
        );
    }

    #[test]
    fn a_clip_should_drop_as_it_did_before() {
        let at = DropAt::Cell { column: "c".into() };
        assert_eq!(
            drop_op(&Dragged::Clip("x".into()), "l", at.clone(), Some("x")),
            None
        );
        assert!(drop_op(&Dragged::Clip("x".into()), "l", at, Some("y")).is_some());
    }

    #[test]
    fn an_effect_should_only_land_on_the_middle_of_a_cell_with_a_clip() {
        let effect = Dragged::Effect("hue".into());
        let cell = DropAt::Cell { column: "c".into() };
        assert_eq!(
            drop_op(&effect, "l", cell.clone(), Some("clip")),
            Some(VjOp::AddEffect {
                target: EffectTarget::Clip("clip".into()),
                kind: "hue".into(),
            })
        );
        assert_eq!(drop_op(&effect, "l", cell, None), None, "an empty slot");
        assert_eq!(
            drop_op(&effect, "l", DropAt::End, Some("clip")),
            None,
            "the edge of a cell is a gap, not the clip"
        );
    }

    #[test]
    fn an_effect_for_the_composition_only_should_not_go_on_a_clip() {
        let only = catalog()
            .iter()
            .find(|spec| spec.composition_only)
            .expect("an effect for the composition only")
            .name;
        let effect = Dragged::Effect(only.into());
        assert_eq!(effect_op(&effect, &EffectTarget::Clip("c".into())), None);
        assert_eq!(effect_op(&effect, &EffectTarget::Layer("l".into())), None);
        assert!(effect_op(&effect, &EffectTarget::Composition).is_some());
        let graph = Dragged::GraphEffect("builtin/soft-glow".into());
        assert!(effect_op(&graph, &EffectTarget::Layer("l".into())).is_some());
        assert_eq!(
            effect_op(&Dragged::Asset("a".into()), &EffectTarget::Composition),
            None
        );
    }

    /// A show of two layers, a generator clip on the first, and the ids of the second layer and of the clip.
    fn show() -> (Vj, String, String) {
        let mut project = xhape_project::Project::new("Show", xhape_core::FrameRate::Fps25);
        project.mode = xhape_project::ProjectMode::Vj;
        let mut n = 0;
        project.vj = Vj::starting(&mut || {
            n += 1;
            format!("g{n}")
        });
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[0].id.clone();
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
        let second = project.vj.layers[1].id.clone();
        (project.vj, second, clip)
    }

    #[test]
    fn the_inspector_stack_should_follow_the_tab() {
        let (vj, _, clip) = show();
        let first = vj.layers[0].id.clone();
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let on = |tab| stack_target(&vj, tab, &focus, None);
        assert_eq!(on(Inspected::Clip), Some(EffectTarget::Clip(clip.clone())));
        assert_eq!(
            on(Inspected::Layer),
            Some(EffectTarget::Layer(first)),
            "the layer of the selected clip"
        );
        assert_eq!(on(Inspected::Composition), Some(EffectTarget::Composition));
        assert_eq!(on(Inspected::Group), None);
        assert_eq!(on(Inspected::Dashboard), None);
        let nothing = Focus::default();
        assert_eq!(stack_target(&vj, Inspected::Clip, &nothing, None), None);
    }

    #[test]
    fn a_double_click_should_pick_the_clip_then_the_layer_then_the_first_layer() {
        let (vj, second, clip) = show();
        let first = vj.layers[0].id.clone();
        let both = Focus {
            clip: Some(&clip),
            layer: Some(&second),
        };
        let layer = Focus {
            clip: None,
            layer: Some(&second),
        };
        let at = |tab, focus: &Focus<'_>| browser_target(&vj, tab, focus, None);
        assert_eq!(
            at(Inspected::Clip, &both),
            Some(EffectTarget::Clip(clip.clone()))
        );
        assert_eq!(
            at(Inspected::Layer, &both),
            Some(EffectTarget::Layer(second.clone())),
            "the Layer tab asks for the layer"
        );
        assert_eq!(
            at(Inspected::Clip, &layer),
            Some(EffectTarget::Layer(second.clone()))
        );
        assert_eq!(
            at(Inspected::Clip, &Focus::default()),
            Some(EffectTarget::Layer(first))
        );
        assert_eq!(
            at(Inspected::Composition, &both),
            Some(EffectTarget::Composition)
        );
        assert_eq!(
            at(Inspected::Group, &layer),
            Some(EffectTarget::Layer(second)),
            "no group is selected"
        );
    }

    #[test]
    fn an_effect_for_the_composition_only_should_go_there_whatever_is_selected() {
        let only = catalog()
            .iter()
            .find(|spec| spec.composition_only)
            .unwrap()
            .name;
        let (op, to) = add_op(
            &Dragged::Effect(only.into()),
            Some(EffectTarget::Clip("c1".into())),
        )
        .unwrap();
        assert_eq!(to, EffectTarget::Composition);
        assert!(matches!(op, VjOp::AddEffect { .. }));
        assert_eq!(add_op(&Dragged::Effect("hue".into()), None), None);
    }

    #[test]
    fn show_in_media_should_name_the_asset_of_a_clip_with_one() {
        let (mut vj, _, clip) = show();
        vj.layers[0].clips[0].asset = "a".into();
        assert_eq!(asset_of(&vj, &clip), Some("a".into()));
        vj.layers[0].clips[0].asset.clear();
        assert_eq!(asset_of(&vj, &clip), None);
        assert_eq!(asset_of(&vj, "gone"), None);
    }

    #[test]
    fn the_tabs_and_kinds_should_come_back_from_their_index() {
        for tab in [Tab::Media, Tab::Generators, Tab::Effects] {
            assert_eq!(Tab::from_index(tab.index()), Some(tab));
        }
        assert_eq!(Tab::from_index(3), None);
        for kind in Kind::ALL {
            assert_eq!(Kind::from_index(kind.index()), Some(kind));
        }
        assert_eq!(Kind::from_index(-1), None);
    }
}
