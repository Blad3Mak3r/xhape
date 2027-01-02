use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use xhape_capture::{Capture, Request};
use xhape_cutout::{Behind, Cutout, Picture};
use xhape_project::playhead::Tick;

use xhape_project::generator::{Background, Generator, LiveSource};
use xhape_project::graph::{Library, NodeMedia, Patch, RAIN_PICTURE};
use xhape_project::vj::Vj;
use xhape_project::vj_modulation::{Band, Sound};
use xhape_project::{Timeline, TrackKind, VideoFit};
use xhape_svg::Svg;

use crate::decode::{Drawing, Frame, Texture, VideoError};
use crate::generate::{self, Moment, RainingText, Scene};
use crate::grid::GridPlay;
use crate::layers::{Cue, Layer, layers, upcoming};
use crate::mapping::Rate;
use crate::player::{DecodeTiming, PlayerState, VideoPlayer};
use crate::still::{SVG_RATE, open_svg};

/// How far ahead a clip's file is opened and its first frame decoded: two seconds at 30 fps.
pub const PRELOAD_FRAMES: u64 = 60;

/// How many pictures of a generator clip the deck keeps.
const KEPT_PICTURES: usize = 4;

/// How many players of clips that stopped playing stay open, so that launching one again is
/// instant. Each holds a decoder (and, hardware decoding, GPU memory); the least recently stopped
/// is closed beyond this.
const WARM_PLAYERS: usize = 8;

/// The pictures all the stopped players together may hold open, in pixels of their clips: three
/// 4K clips, or a dozen 1080p ones. A decoder keeps buffers of several pictures, so what a
/// stopped player costs follows its picture size, and a count alone let eight 4K clips hold
/// gigabytes. The least recently stopped are closed beyond this too.
const WARM_PIXELS: u64 = 3 * 3840 * 2160;

/// How long a stopped player stays open. Its decoder keeps the pictures of its busiest moment, a few
/// dozen, so without an end an empty grid would hold as much as a full one.
const WARM_FOR: Duration = Duration::from_secs(60);

/// The longest side an SVG is drawn at: a texture's limit.
const SVG_LONGEST: f32 = 8192.0;

/// The player of a clip that stopped playing.
struct Idle {
    clip: String,
    player: VideoPlayer,
    since: Instant,
}

/// Pixels of the pictures the idle players' clips have.
fn warm_pixels(idle: &VecDeque<Idle>) -> u64 {
    idle.iter()
        .filter_map(|idle| idle.player.info())
        .map(|info| u64::from(info.width) * u64::from(info.height))
        .sum()
}

/// Whether `count` idle players of `pixels` in all are more than the deck keeps open.
fn crowded(count: usize, pixels: u64) -> bool {
    count > WARM_PLAYERS || pixels > WARM_PIXELS
}

/// Gives the file on disk of a video asset id.
type Resolve = Box<dyn Fn(&str) -> Option<PathBuf> + Send>;

/// A layer and the picture for it.
#[derive(Debug, Clone)]
pub struct Shown {
    pub layer: Layer,
    /// The newest frame its player decoded. Right after a seek or a jump it can still be an
    /// earlier one, or `None` before the first; `frame.index == layer.frame` once it has caught up.
    pub frame: Option<Arc<Frame>>,
    /// The graph that produces the layer on the GPU, if it is available.
    pub graph: Option<xhape_project::graph::Patch>,
    /// The picture of each media node of `graph`, by node id.
    pub media: Vec<ShownMedia>,
}

/// What a media node of a graph shows in a frame.
#[derive(Debug, Clone)]
pub struct ShownMedia {
    pub node: String,
    /// `None` shows nothing: no media, an offline file or a device that is not connected.
    pub frame: Option<Arc<Frame>>,
}

/// The pictures of files the graph editor's preview decoded, by asset and offset, which it keeps
/// so it does not decode them on every tick.
pub type Stills = HashMap<(String, u32), Arc<Frame>>;

/// A file the preview needs a picture of that is not in its [`Stills`]: decode it with
/// [`decode_still`], off the deck's lock, then store it under `(asset, offset.to_bits())`.
#[derive(Debug, Clone)]
pub struct StillWanted {
    /// The media node it is for.
    pub node: String,
    pub asset: String,
    pub offset: f32,
    pub path: PathBuf,
}

/// The picture of the file at `path` at `offset` seconds: a video's frame there, or an image's.
pub fn decode_still(path: &std::path::Path, offset: f32) -> Option<Frame> {
    if xhape_svg::is_svg(path) {
        return crate::still::first_frame(path, 1920).ok();
    }
    let mut file = crate::decode::VideoFile::open(path).ok()?;
    let info = file.info().clone();
    file.frame(media_frame(0.0, 1.0, offset, info.rate, info.frames))
        .ok()
}

/// What a clip's media node is kept under: players, pictures and text are keyed by clip id, so a
/// node's own is the clip's with the node's id.
fn media_key(clip: &str, node: &str) -> String {
    format!("{clip}/{node}")
}

/// Whether `key` is of the clip `clip` or of one of its media nodes.
fn belongs(key: &str, clip: &str) -> bool {
    key == clip
        || key
            .strip_prefix(clip)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The graph `generator` draws, with the media its clip picked.
fn clip_graph(graphs: &Library, generator: &Generator) -> Option<Patch> {
    match generator {
        Generator::Graph { patch, media, .. } => {
            Some(graphs.generator(patch)?.clone().with_media(media))
        }
        _ => None,
    }
}

/// The (key, asset id) of each media node of the graph clips of `clips` that shows a file.
fn media_assets(graphs: &Library, clips: &[&xhape_project::vj::Clip]) -> Vec<(String, String)> {
    let mut assets = Vec::new();
    for clip in clips {
        let graph = clip
            .generator
            .as_ref()
            .and_then(|of| clip_graph(graphs, of));
        for node in graph.iter().flat_map(Patch::media_nodes) {
            if let Some(NodeMedia::Asset { asset }) = &node.media {
                assets.push((media_key(&clip.id, &node.id), asset.clone()));
            }
        }
    }
    assets
}

/// The frame of a video of `frames` at `rate` that a media node shows `seconds` after its clip
/// started, the video looping on that time made `speed` times faster and `offset` seconds later.
fn media_frame(seconds: f64, speed: f32, offset: f32, rate: Rate, frames: u64) -> u64 {
    if frames <= 1 || rate.num == 0 || rate.den == 0 {
        return 0;
    }
    let length = crate::grid::video_seconds(rate, frames);
    let at = (seconds * f64::from(speed) + f64::from(offset)).rem_euclid(length);
    // A little over, so that a place that is a whole frame in theory is not the frame before it.
    (((at / length) * frames as f64 + 1e-6).floor() as u64).min(frames - 1)
}

/// Where one open clip is decoded, with what is needed to say which file it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerDecoding {
    pub clip: String,
    /// The file's name, or the asset id when it has no path.
    pub file: String,
    pub codec: String,
    pub profile: Option<String>,
    pub width: u32,
    pub height: u32,
    pub decoding: crate::Decoding,
}

/// A clip's [`PlayerDecoding`] with how long its frames took to decode since the last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerTiming {
    pub player: PlayerDecoding,
    pub timing: DecodeTiming,
}

/// Turns where the transport is into pictures: it keeps a decoding player for each clip that is
/// showing or about to, asks each for the frame the position maps to, and closes the rest. Every
/// call is driven by the engine position, never by a timer of its own, so seek, stop and loops stay
/// locked to the clock.
pub struct VideoDeck {
    resolve: Resolve,
    /// One player per clip id, so two clips of the same file never fight over one decoder.
    players: HashMap<String, VideoPlayer>,
    /// One parsed SVG per clip id, with the picture last drawn of it: an SVG is drawn again, as
    /// vectors, only when the size it covers changes.
    svgs: HashMap<String, SvgClip>,
    /// The SVG files being read, by clip.
    opening: HashMap<String, SvgOpening>,
    /// Clips whose file could not be opened, kept so it is not retried on every call.
    failed: HashMap<String, (String, PathBuf)>,
    /// The files of the clips that failed since they were last taken with [`Self::take_failures`].
    failures: Vec<PathBuf>,
    /// The last few pictures of each generator clip shown, made again only when it changes. More
    /// than one, so that screens asking a moment apart for a modulated generator, and the monitor
    /// and the screens, find the picture another of them made instead of making it again.
    generated: HashMap<String, VecDeque<Arc<Frame>>>,
    /// How far the sound has pushed the particles of each clip shown, by clip id.
    pushed: HashMap<String, Pushed>,
    /// The sheet of each clip shown whose text rains, by clip id.
    raining: HashMap<String, RainingText>,
    /// The open live inputs by device name, one for all the clips that show the same device. A
    /// device is closed when no clip shown uses it.
    lives: HashMap<String, Live>,
    /// The people of the live inputs that a clip shows without the rest, by device name.
    people: HashMap<String, People>,
    /// Players of clips that stopped playing, still open, the least recently stopped first.
    idle: VecDeque<Idle>,
    /// Takes the players that are no longer wanted to a thread that drops them: dropping one waits
    /// for its decoding thread, which must not happen on the render path.
    closer: Sender<VideoPlayer>,
    /// The last picture of each grid layer's video, by layer id, to show while the clip launched
    /// on it is still opening.
    held: HashMap<String, Shown>,
}

/// How far the sound has pushed the particles of a clip, in each band: always the way they go, which `Sound::travel`,
/// that only grows, does not know.
#[derive(Debug, Default)]
struct Pushed {
    /// The sound's travel when it was last asked.
    heard: Option<[f64; Band::ALL.len()]>,
    gone: [f64; Band::ALL.len()],
}

impl Pushed {
    /// `sound` with the travel of these particles, which go forwards with `sign` 1, backwards with -1 and nowhere with 0.
    fn by(&mut self, sound: &Sound, sign: f64) -> Sound {
        let before = self.heard.replace(sound.travel).unwrap_or(sound.travel);
        for ((gone, now), before) in self.gone.iter_mut().zip(sound.travel).zip(before) {
            // Another source starts its travel again from 0, which moves nothing.
            *gone += (now - before).max(0.0) * sign;
        }
        Sound {
            travel: self.gone,
            ..sound.clone()
        }
    }
}

/// An SVG file being read on a thread, as its drive can take long to answer.
struct SvgOpening {
    asset: String,
    path: PathBuf,
    read: mpsc::Receiver<Result<Svg, VideoError>>,
}

impl SvgOpening {
    fn start(asset: &str, path: PathBuf) -> std::io::Result<Self> {
        let (tell, read) = mpsc::channel();
        let file = path.clone();
        std::thread::Builder::new()
            .name("xhape-svg".into())
            .spawn(move || {
                let _ = tell.send(open_svg(&file));
            })?;
        Ok(Self {
            asset: asset.to_owned(),
            path,
            read,
        })
    }
}

/// An SVG clip: the drawing and the picture of it at the size it covers now.
struct SvgClip {
    asset: String,
    svg: Svg,
    /// The pixel size of `frame`.
    size: (u32, u32),
    frame: Option<Arc<Frame>>,
}

impl SvgClip {
    /// The picture of the drawing as `fit` and `scale` size it into a composition of `composition`
    /// pixels, drawn again only when that size is not the last one. Its `index` counts the
    /// drawings, so the screens know when it is new.
    fn picture(&mut self, composition: (u32, u32), fit: VideoFit, scale: f32) -> Arc<Frame> {
        // Without a composition (a timeline's cue) it is drawn for full HD.
        let (cw, ch) = match composition {
            (0, _) | (_, 0) => (1920.0, 1080.0),
            (w, h) => (w as f32, h as f32),
        };
        let (w, h) = self.svg.size();
        let (width, height, scale) = match fit {
            VideoFit::Fit => {
                let s = (cw / w).min(ch / h);
                (w * s, h * s, scale)
            }
            VideoFit::Fill => {
                let s = (cw / w).max(ch / h);
                (w * s, h * s, scale)
            }
            VideoFit::Stretch => (cw, ch, scale),
            VideoFit::None => (w, h, scale),
        };
        let scale = if scale.is_finite() {
            scale.max(0.0)
        } else {
            1.0
        };
        let (width, height) = (width * scale, height * scale);
        let cap = (SVG_LONGEST / width.max(height)).min(1.0);
        let size = (
            ((width * cap).round() as u32).max(1),
            ((height * cap).round() as u32).max(1),
        );
        if let Some(frame) = self.frame.as_ref().filter(|_| self.size == size) {
            return Arc::clone(frame);
        }
        let index = self.frame.as_ref().map_or(0, |frame| frame.index + 1);
        let frame = Arc::new(Frame {
            texture: None,
            shared: None,
            drawing: None,
            index,
            width: size.0,
            height: size.1,
            rgba: self
                .svg
                .rasterise(size.0, size.1, fit != VideoFit::Stretch)
                .into(),
            alpha: true,
        });
        self.size = size;
        self.frame = Some(Arc::clone(&frame));
        frame
    }
}

/// The rate and length the layers are made from, of the video or SVG of `asset` that is open.
fn probe_of(
    players: &HashMap<String, VideoPlayer>,
    svgs: &HashMap<String, SvgClip>,
    asset: &str,
) -> Option<(Rate, u64)> {
    players
        .values()
        .filter(|player| player.asset() == asset)
        .find_map(|player| player.info())
        .map(|info| (info.rate, info.frames))
        .or_else(|| {
            svgs.values()
                .any(|svg| svg.asset == asset)
                .then_some((SVG_RATE, 1))
        })
}

/// A live input and the newest of its pictures made into a [`Frame`].
struct Live {
    source: LiveInput,
    /// The format asked, to open it again when a clip asks another.
    asked: Asked,
    frame: Option<Arc<Frame>>,
}

/// The people of a live input and the newest picture of them.
#[derive(Default)]
struct People {
    cutout: Cutout,
    /// The one for each background a clip shows.
    frames: HashMap<Behind, Arc<Frame>>,
}

/// Marks the pictures of [`People`], so that a screen tells them from the whole ones.
const CUT: u64 = 1 << 63;

impl People {
    /// The newest picture of only the people, given the newest one of the whole input. It is
    /// `None` until the first is done, and `whole` where nobody can be cut out.
    fn of(&mut self, whole: Arc<Frame>, behind: Behind) -> Option<Arc<Frame>> {
        if xhape_cutout::failure().is_some() {
            return Some(whole);
        }
        self.cutout.offer(whole.index, behind, move || {
            let (data, yuv) = match &whole.texture {
                Some((Texture::Yuv(format), planes)) => (Arc::clone(planes), Some(*format)),
                // Read there, off the thread that draws: it may be in a texture of the GPU.
                _ => match whole.rgba() {
                    Cow::Borrowed(_) => (Arc::clone(&whole.rgba), None),
                    Cow::Owned(rgba) => (rgba.into(), None),
                },
            };
            Picture {
                width: whole.width,
                height: whole.height,
                data,
                yuv,
            }
        });
        let kept = self.frames.get(&behind);
        if let Some((index, cut)) = self.cutout.latest(behind)
            && kept.map(|f| f.index) != Some(index | CUT)
        {
            let frame = Frame {
                index: index | CUT,
                width: cut.size.0,
                height: cut.size.1,
                rgba: Arc::default(),
                texture: None,
                shared: None,
                alpha: !cut.background,
                drawing: Some(Drawing::People(cut)),
            };
            self.frames.insert(behind, Arc::new(frame));
        }
        self.frames.get(&behind).cloned()
    }
}

/// What a live input that shows only its people has behind them.
fn behind(input: &Generator) -> Behind {
    match input {
        Generator::LiveInput { background, .. } => match background {
            Background::Clear => Behind::Nothing,
            Background::Blurred => Behind::Blur,
            Background::VeryBlurred => Behind::StrongBlur,
        },
        _ => Behind::Nothing,
    }
}

/// Whether `generator` is the live input `device` with only its people.
fn people_only(generator: Option<&Generator>, device: &str) -> bool {
    matches!(generator, Some(Generator::LiveInput { device: named, people_only: true, .. }) if named == device)
}

/// What a live input reads: a device of this computer, what NDI or Spout shares, or a camera of the web remote.
enum LiveInput {
    Device(Capture),
    Ndi(xhape_ndi::Receiver),
    Spout(xhape_spout::Receiver),
    Web(xhape_camera::Receiver),
}

impl LiveInput {
    fn open(device: &str, asked: Asked, fit: (u32, u32)) -> Self {
        match LiveSource::of(device) {
            LiveSource::Ndi(name) => Self::Ndi(xhape_ndi::Receiver::start(name, asked.low)),
            LiveSource::Spout(name) => Self::Spout(xhape_spout::Receiver::start(name)),
            LiveSource::Web(name) => Self::Web(xhape_camera::Receiver::start(name)),
            LiveSource::Device(name) => Self::Device(Capture::start(name, asked.format, fit)),
        }
    }

    /// The newest picture when it is not the one `shown`, by index, already.
    fn newer(&self, shown: Option<u64>) -> Option<Frame> {
        let mut shared = None;
        let (index, (width, height), data, yuv, alpha) = match self {
            Self::Device(capture) => {
                let new = capture.latest().filter(|new| shown != Some(new.index))?;
                let size = (new.width, new.height);
                (new.index, size, Arc::clone(&new.data), new.yuv, false)
            }
            Self::Web(receiver) => {
                let new = receiver.latest().filter(|new| shown != Some(new.index))?;
                let size = (new.width, new.height);
                let data = Arc::clone(&new.data);
                (new.index, size, data, Some(new.format), false)
            }
            Self::Ndi(receiver) => {
                let new = receiver.latest().filter(|new| shown != Some(new.index))?;
                let size = (new.width, new.height);
                (new.index, size, new.data, new.yuv, new.alpha)
            }
            Self::Spout(receiver) => {
                let new = receiver.latest().filter(|new| shown != Some(new.index))?;
                shared = new.shared;
                let size = (new.width, new.height);
                (new.index, size, new.rgba, None, new.alpha)
            }
        };
        let (rgba, texture) = match yuv {
            Some(format) => (Arc::default(), Some((Texture::Yuv(format), data))),
            None => (data, None),
        };
        Some(Frame {
            texture,
            shared,
            drawing: None,
            index,
            width,
            height,
            rgba,
            alpha,
        })
    }
}

/// What a live input clip asks of its source.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Asked {
    /// The format, of a device.
    format: Request,
    /// The small preview, of an NDI source.
    low: bool,
}

/// What `generator` asks of `device`, when it is a live input of it.
fn asked(generator: &Generator, device: &str) -> Option<Asked> {
    match generator {
        Generator::LiveInput {
            device: named,
            size,
            rate,
            low_bandwidth,
            ..
        } if named == device => Some(Asked {
            format: Request {
                size: size.pixels(),
                rate: rate.option(),
            },
            low: *low_bandwidth,
        }),
        _ => None,
    }
}

impl VideoDeck {
    /// `resolve` gives the file on disk of a video asset id, `None` when there is none.
    pub fn new(resolve: impl Fn(&str) -> Option<PathBuf> + Send + 'static) -> Self {
        let (closer, closing) = mpsc::channel::<VideoPlayer>();
        // Ends when the deck is dropped and its sender with it. If it cannot start, sending fails
        // and the player is dropped where it was sent from.
        let _ = std::thread::Builder::new()
            .name("xhape-video-close".into())
            .spawn(move || closing.iter().for_each(drop));
        Self {
            resolve: Box::new(resolve),
            players: HashMap::new(),
            svgs: HashMap::new(),
            opening: HashMap::new(),
            failed: HashMap::new(),
            failures: Vec::new(),
            generated: HashMap::new(),
            pushed: HashMap::new(),
            raining: HashMap::new(),
            lives: HashMap::new(),
            people: HashMap::new(),
            idle: VecDeque::new(),
            closer,
            held: HashMap::new(),
        }
    }

    /// Where the open clips are decoded: the GPU device when any of them decodes on one,
    /// `Some(Software)` when they all decode on the CPU, and `None` with no clip open.
    pub fn decoding(&self) -> Option<crate::Decoding> {
        use crate::Decoding::Software;
        let mut all = self
            .players
            .values()
            .filter(|player| player.info().is_some())
            .map(VideoPlayer::decoding)
            .peekable();
        all.peek()?;
        Some(all.find(|d| *d != Software).unwrap_or(Software))
    }

    /// Where each open clip is decoded, for the app to log; the deck itself never does.
    pub fn players_decoding(&self) -> Vec<PlayerDecoding> {
        self.describe_players(|_| ())
            .into_iter()
            .map(|(player, ())| player)
            .collect()
    }

    /// Each open clip with the decode timing since the last call (which resets it), for the app
    /// to log; the deck itself never does.
    pub fn take_decode_timings(&self) -> Vec<PlayerTiming> {
        self.describe_players(|player| player.stats().take_timing())
            .into_iter()
            .map(|(player, timing)| PlayerTiming { player, timing })
            .collect()
    }

    fn describe_players<T>(&self, extra: impl Fn(&VideoPlayer) -> T) -> Vec<(PlayerDecoding, T)> {
        let mut all: Vec<_> = self
            .players
            .iter()
            .filter_map(|(clip, player)| {
                let info = player.info()?;
                let described = PlayerDecoding {
                    clip: clip.clone(),
                    file: (self.resolve)(player.asset())
                        .and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_else(|| player.asset().to_owned()),
                    codec: info.codec.clone(),
                    profile: info.profile.clone(),
                    width: info.width,
                    height: info.height,
                    decoding: player.decoding(),
                };
                Some((described, extra(player)))
            })
            .collect();
        all.sort_by(|a, b| a.0.clip.cmp(&b.0.clip));
        all
    }

    /// The layers to draw for `cue` in a composition of `size`, topmost first. Call it for every picture the outputs
    /// draw.
    pub fn show(&mut self, timeline: &Timeline, cue: Cue, size: (u32, u32)) -> Vec<Shown> {
        if let Cue::At(position) = cue {
            self.keep_players_near(timeline, position);
        }
        let (players, svgs) = (&self.players, &self.svgs);
        let probe = |asset: &str| probe_of(players, svgs, asset);
        let shown = layers(timeline, cue, &probe);
        if let Cue::At(position) = cue {
            for next in upcoming(timeline, position, PRELOAD_FRAMES, &probe) {
                if let Some(player) = self.players.get(&next.clip) {
                    player.request(next.frame);
                }
            }
        }
        self.pictures(shown, size, &Default::default(), Scene::empty())
    }

    /// Asks each layer's player for its frame and pairs the layer with the newest one decoded.
    /// A generator's layer gets the picture it makes at its time, for a composition of `size`.
    fn pictures(
        &mut self,
        shown: Vec<Layer>,
        size: (u32, u32),
        graphs: &xhape_project::graph::Library,
        scene: Scene<'_>,
    ) -> Vec<Shown> {
        self.generated
            .retain(|key, _| shown.iter().any(|layer| belongs(key, &layer.clip)));
        self.pushed
            .retain(|clip, _| shown.iter().any(|layer| &layer.clip == clip));
        self.raining.retain(|clip, _| {
            let rains = |of: &Generator| of.rains();
            let mut layers = shown.iter().filter(|layer| &layer.clip == clip);
            layers.any(|layer| layer.generator.as_ref().is_some_and(rains))
        });
        // The devices the media nodes of the graphs shown read, asked for in the default format.
        let graph_devices: Vec<String> = shown
            .iter()
            .filter_map(|layer| clip_graph(graphs, layer.generator.as_ref()?))
            .flat_map(|graph| graph.nodes)
            .filter_map(|node| match node.media {
                Some(NodeMedia::Live { device }) => Some(device),
                _ => None,
            })
            .collect();
        self.lives.retain(|device, live| {
            (graph_devices.contains(device) && live.asked == Asked::default())
                || shown.iter().any(|layer| {
                    let generator = layer.generator.as_ref();
                    generator.and_then(|of| asked(of, device)) == Some(live.asked)
                })
        });
        self.people.retain(|device, _| {
            shown
                .iter()
                .any(|layer| people_only(layer.generator.as_ref(), device))
        });
        shown
            .into_iter()
            .map(|mut layer| {
                let frame = match &layer.generator {
                    Some(Generator::Graph { .. }) => None,
                    Some(text) if text.rains() => None,
                    Some(input @ Generator::LiveInput { device, .. }) => {
                        let asked = asked(input, device).unwrap_or_default();
                        let whole = self.live(device, asked, size);
                        if people_only(Some(input), device) {
                            // With no picture there is nobody to show, and not a black one.
                            whole.and_then(|whole| {
                                let people = self.people.entry(device.clone()).or_default();
                                people.of(whole, behind(input))
                            })
                        } else {
                            whole.or_else(|| {
                                let moment = Moment {
                                    elapsed: Duration::ZERO,
                                    flowed: None,
                                    length: Duration::ZERO,
                                    beats: 0.0,
                                    size: (0, 0),
                                    outlines: scene.outlines,
                                    sound: scene.sound,
                                    clocks: scene.clocks,
                                };
                                let black = generate::picture(input, 0, moment);
                                // Black is all of the composition, whatever the device's shape.
                                layer.fit = VideoFit::Stretch;
                                Some(Arc::new(black))
                            })
                        }
                    }
                    Some(generator) => {
                        let pushed = layer.flow.map(|flow| {
                            let pushed = self.pushed.entry(layer.clip.clone()).or_default();
                            pushed.by(scene.sound, flow.sign)
                        });
                        let moment = Moment {
                            elapsed: Duration::from_millis(layer.frame),
                            flowed: layer.flow.map(|flow| flow.gone),
                            length: layer.length,
                            beats: layer.beats,
                            size,
                            outlines: scene.outlines,
                            sound: pushed.as_ref().unwrap_or(scene.sound),
                            clocks: scene.clocks,
                        };
                        self.generate(&layer.clip, generator, moment)
                    }
                    None => match self.svgs.get_mut(&layer.clip) {
                        Some(svg) => Some(svg.picture(size, layer.fit, layer.clip_transform.scale)),
                        None => self
                            .players
                            .get(&layer.clip)
                            .and_then(|player| player.request_latest(layer.frame)),
                    },
                };
                let (graph, media) = match &layer.generator {
                    Some(of @ Generator::Graph { values, .. }) => {
                        let graph = clip_graph(graphs, of);
                        let media = graph
                            .as_ref()
                            .map(|graph| {
                                let time = (layer.frame, layer.beats);
                                self.media(&layer.clip, time, (graph, values), size, None)
                            })
                            .unwrap_or_default();
                        (graph, media)
                    }
                    Some(text) if text.rains() => {
                        let rain = self.raining.entry(layer.clip.clone()).or_default();
                        rain.of(text, size).map_or((None, Vec::new()), |rain| {
                            layer.opacity *= rain.opacity;
                            let sheet = ShownMedia {
                                node: RAIN_PICTURE.into(),
                                frame: Some(rain.sheet),
                            };
                            (Some(rain.patch), vec![sheet])
                        })
                    }
                    _ => (None, Vec::new()),
                };
                Shown {
                    layer,
                    frame,
                    graph,
                    media,
                }
            })
            .collect()
    }

    /// The picture of each media node of `graph`, the generator graph of `layer`, whose own
    /// values of the graph's controls are `values`.
    ///
    /// `time` is the milliseconds since the clip was launched and the beats. With `still`, as in the
    /// editor's preview, a file shows its picture at the node's offset, and a device only if a clip
    /// has it open already.
    fn media(
        &mut self,
        clip: &str,
        (millis, beats): (u64, f64),
        (graph, values): (&Patch, &std::collections::BTreeMap<String, f32>),
        size: (u32, u32),
        mut still: Option<(&Stills, &mut Vec<StillWanted>)>,
    ) -> Vec<ShownMedia> {
        // A graph's time is the milliseconds since its clip was launched.
        let seconds = millis as f64 / 1000.0;
        graph
            .media_nodes()
            .into_iter()
            .map(|node| {
                let number = |name: &str, default: f32| {
                    values
                        .get(&format!("{}.{name}", node.id))
                        .or_else(|| node.values.get(name))
                        .copied()
                        .unwrap_or(default)
                };
                let key = media_key(clip, &node.id);
                let frame = match &node.media {
                    Some(NodeMedia::Asset { asset }) if still.is_some() => {
                        let offset = number("offset", 0.0);
                        still.as_mut().and_then(|(cache, wanted)| {
                            if let Some(kept) = cache.get(&(asset.clone(), offset.to_bits())) {
                                return Some(Arc::clone(kept));
                            }
                            if let Some(path) = (self.resolve)(asset) {
                                wanted.push(StillWanted {
                                    node: node.id.clone(),
                                    asset: asset.clone(),
                                    offset,
                                    path,
                                });
                            }
                            None
                        })
                    }
                    Some(NodeMedia::Asset { .. }) => {
                        let (speed, offset) = (number("speed", 1.0), number("offset", 0.0));
                        self.asset_frame(&key, (seconds, speed, offset), size)
                    }
                    Some(NodeMedia::Live { device }) if still.is_some() => {
                        self.lives.get(device).and_then(|live| live.frame.clone())
                    }
                    Some(NodeMedia::Live { device }) => self.graph_live(device, size),
                    Some(text @ NodeMedia::Text { .. }) => text.text_block().and_then(|block| {
                        let scene = Scene::empty();
                        let moment = Moment {
                            elapsed: Duration::from_millis(millis),
                            flowed: None,
                            length: Duration::ZERO,
                            beats,
                            size,
                            outlines: &[],
                            sound: scene.sound,
                            clocks: scene.clocks,
                        };
                        self.generate(&key, &block, moment)
                    }),
                    None => None,
                };
                ShownMedia {
                    node: node.id.clone(),
                    frame,
                }
            })
            .collect()
    }

    /// The pictures of the media nodes of `graph` as the graph editor's preview shows them, for a
    /// composition of `size` pixels: nothing plays, so a file shows its picture at the node's offset,
    /// from `stills`. What is not there is returned to decode off this deck's lock (a device shows
    /// only if a clip has it open already).
    pub fn preview_media(
        &mut self,
        graph: &Patch,
        size: (u32, u32),
        stills: &Stills,
    ) -> (Vec<ShownMedia>, Vec<StillWanted>) {
        let mut wanted = Vec::new();
        let media = self.media(
            "preview",
            (0, 0.0),
            (graph, &Default::default()),
            size,
            Some((stills, &mut wanted)),
        );
        (media, wanted)
    }

    /// The picture of the file the media node under `key` plays, for `(seconds, speed, offset)`
    /// (see [`media_frame`]); `None` while its file is offline or has no picture yet.
    fn asset_frame(
        &mut self,
        key: &str,
        (seconds, speed, offset): (f64, f32, f32),
        size: (u32, u32),
    ) -> Option<Arc<Frame>> {
        if let Some(svg) = self.svgs.get_mut(key) {
            return Some(svg.picture(size, VideoFit::Fit, 1.0));
        }
        let player = self.players.get(key)?;
        let info = player.info()?;
        player.request_latest(media_frame(seconds, speed, offset, info.rate, info.frames))
    }

    /// The newest picture of the live input `device` for a media node of a graph, opening it if no
    /// clip showed it yet; `None` while it has none, which a graph shows as nothing.
    fn graph_live(&mut self, device: &str, fit: (u32, u32)) -> Option<Arc<Frame>> {
        self.live(device, Asked::default(), fit)
    }

    /// The newest picture of the live input `device`, opening it if no clip showed it yet; `None`
    /// while it has none (no device chosen, not connected, or the first picture not here yet).
    fn live(&mut self, device: &str, asked: Asked, fit: (u32, u32)) -> Option<Arc<Frame>> {
        if device.is_empty() {
            return None;
        }
        // Without a composition (a timeline's cue) a picture is kept to full HD.
        let fit = if fit == (0, 0) { (1920, 1080) } else { fit };
        let live = self.lives.entry(device.to_owned()).or_insert_with(|| Live {
            source: LiveInput::open(device, asked, fit),
            asked,
            frame: None,
        });
        if let LiveInput::Device(capture) = &live.source {
            capture.fit(fit);
        }
        // The index tells the screens a picture is new: the source's own, which counts up.
        if let Some(new) = live.source.newer(live.frame.as_ref().map(|f| f.index)) {
            live.frame = Some(Arc::new(new));
        }
        live.frame.clone()
    }

    /// The picture of `generator`, the clip `clip`, at `moment`.
    fn generate(
        &mut self,
        clip: &str,
        generator: &Generator,
        moment: Moment<'_>,
    ) -> Option<Arc<Frame>> {
        let index = generate::index(generator, moment)?;
        let made = self.generated.entry(clip.to_owned()).or_default();
        if let Some(frame) = made.iter().find(|f| f.index == index) {
            return Some(Arc::clone(frame));
        }
        let frame = Arc::new(generate::picture(generator, index, moment));
        if made.len() >= KEPT_PICTURES {
            made.pop_front();
        }
        made.push_back(Arc::clone(&frame));
        Some(frame)
    }

    /// The layers of the VJ grid to draw `now` on the grid's clock, topmost first, in a composition
    /// of `size` pixels: it keeps a player for each clip playing and closes the rest. The
    /// outlines of `scene` are as [`xhape_project::mapping::outline_inputs`] gives them.
    pub fn show_grid(
        &mut self,
        vj: &Vj,
        play: &GridPlay,
        now: Tick,
        size: (u32, u32),
        scene: Scene<'_>,
    ) -> Vec<Shown> {
        let mut playing = play.clips(vj, now.time);
        let media = media_assets(&vj.graphs, &play.graph_clips(vj, now.time));
        playing.extend(
            media
                .iter()
                .map(|(key, asset)| (key.as_str(), asset.as_str())),
        );
        self.keep_players(&playing);
        let (players, svgs) = (&self.players, &self.svgs);
        let probe = |asset: &str| probe_of(players, svgs, asset);
        let shown = play.playback_layers(vj, now, &probe);
        let mut shown = self.pictures(shown, size, &vj.graphs, scene);
        // Keep decoder requests, live inputs and generator caches moving on the clock, but never
        // publish their pictures under blackout. A held picture from before blackout must not
        // reappear if a different clip was launched in the dark.
        if play.blackout() {
            self.held.clear();
            return Vec::new();
        }
        self.held.retain(|id, _| play.playing().contains_key(id));
        let waiting = self.waiting_layers(play);
        let order: Vec<&str> = vj.layers.iter().rev().map(|l| l.id.as_str()).collect();
        self.hold(&mut shown, &order, &waiting);
        shown
    }

    /// The layers of `play` whose clip was launched but has no picture yet: its player is still
    /// opening or has not decoded its first frame (a clip that failed to open is not waiting).
    fn waiting_layers<'a>(&self, play: &'a GridPlay) -> Vec<&'a str> {
        play.playing()
            .iter()
            .filter(|(_, launched)| {
                let player = launched.clip.as_ref().and_then(|c| self.players.get(c));
                player.is_some_and(|player| {
                    player.state() != PlayerState::Failed
                        && player.latest().is_none()
                        && player.stats().errors.load(Ordering::Relaxed) == 0
                })
            })
            .map(|(layer, _)| layer.as_str())
            .collect()
    }

    /// Remembers the picture of each video layer in `shown` (topmost first, in the order of
    /// `order`, the layers' ids topmost first) and, for each layer of `waiting` that shows no
    /// picture, puts the remembered one back in its place, so a launch does not flash the layer
    /// empty.
    fn hold(&mut self, shown: &mut Vec<Shown>, order: &[&str], waiting: &[&str]) {
        for item in shown.iter() {
            if item.layer.generator.is_none() && item.frame.is_some() {
                self.held.insert(item.layer.track.clone(), item.clone());
            }
        }
        for &layer in waiting {
            if shown
                .iter()
                .any(|item| item.layer.track == layer && item.frame.is_some())
            {
                continue;
            }
            let Some(held) = self.held.get(layer) else {
                continue;
            };
            shown.retain(|item| item.layer.track != layer);
            let place = |id: &str| order.iter().position(|o| *o == id);
            let at = shown
                .iter()
                .position(|item| place(&item.layer.track) > place(layer))
                .unwrap_or(shown.len());
            shown.insert(at, held.clone());
        }
    }

    /// Lets go of every camera, capture card and NDI or Spout source. One that is shown opens again.
    pub fn release_live(&mut self) {
        self.lives.clear();
        self.people.clear();
    }

    /// Tries again the clips whose file failed to open: it may have been relinked.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
        // A relinked file would be played from the old player.
        while let Some(idle) = self.idle.pop_front() {
            self.close(idle.player);
        }
    }

    /// Drops `player` on the closing thread.
    fn close(&self, player: VideoPlayer) {
        let _ = self.closer.send(player);
    }

    /// Clips whose file failed to open, with the path tried, for Show check to report.
    pub fn failed(&self) -> impl Iterator<Item = (&str, &PathBuf)> {
        self.failed
            .iter()
            .map(|(clip, (_, path))| (clip.as_str(), path))
    }

    /// The files that failed to open or to decode since the last call, for the app to tell. One that was not found is
    /// not among them: it is offline, which the media pages show.
    pub fn take_failures(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.failures)
    }

    fn fail(&mut self, (clip, asset): (&str, &str), path: PathBuf) {
        self.failures.push(path.clone());
        self.failed
            .insert(clip.to_owned(), (asset.to_owned(), path));
    }

    /// Opens a player for every clip that shows at `position` or starts within the preload window,
    /// and closes the others.
    fn keep_players_near(&mut self, timeline: &Timeline, position: u64) {
        let near: Vec<(&str, &str)> = timeline
            .playing()
            .filter_map(|track| match &track.kind {
                TrackKind::Video { clips } => Some(clips),
                _ => None,
            })
            .flatten()
            .filter(|clip| {
                let started = clip.start <= position + PRELOAD_FRAMES;
                let ended = clip
                    .length
                    .is_some_and(|length| clip.start + length <= position);
                clip.text.is_none() && started && !ended
            })
            .map(|clip| (clip.id.as_str(), clip.asset.as_str()))
            .collect();
        self.keep_players(&near);
    }

    /// Keeps a player for each `(clip, asset)`: one taken back from the idle ones when there is,
    /// else a new one that opens in the background. The players no longer wanted stay open, idle,
    /// up to [`WARM_PLAYERS`] and for [`WARM_FOR`]. Nothing here waits for FFmpeg.
    fn keep_players(&mut self, near: &[(&str, &str)]) {
        self.close_cold(Instant::now());
        // A clip that shows another file now is as good as another clip.
        let gone: Vec<String> = self
            .players
            .iter()
            .filter(|(clip, player)| !near.contains(&(clip, player.asset())))
            .map(|(clip, _)| clip.clone())
            .collect();
        for clip in gone {
            if let Some(player) = self.players.remove(&clip) {
                self.park(clip, player);
            }
        }
        self.svgs
            .retain(|clip, svg| near.contains(&(clip, &svg.asset)));
        self.opening
            .retain(|clip, svg| near.contains(&(clip, &svg.asset)));
        self.failed
            .retain(|clip, (asset, _)| !near.iter().any(|(id, of)| id == clip && of != asset));
        for &(clip, asset) in near {
            if let Some(player) = self.players.get(clip) {
                if player.state() == PlayerState::Failed
                    && let Some(player) = self.players.remove(clip)
                {
                    self.fail((clip, asset), player.path().clone());
                    self.close(player);
                }
                continue;
            }
            if self.svgs.contains_key(clip) || self.failed.contains_key(clip) {
                continue;
            }
            if let Some(opening) = self.opening.get(clip) {
                match opening.read.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {}
                    Ok(Ok(svg)) => {
                        self.opening.remove(clip);
                        self.svgs.insert(
                            clip.to_owned(),
                            SvgClip {
                                asset: asset.to_owned(),
                                svg,
                                size: (0, 0),
                                frame: None,
                            },
                        );
                    }
                    Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                        let path = opening.path.clone();
                        self.opening.remove(clip);
                        self.fail((clip, asset), path);
                    }
                }
                continue;
            }
            if let Some(player) = self.take_idle(clip, asset) {
                self.players.insert(clip.to_owned(), player);
                continue;
            }
            let Some(path) = (self.resolve)(asset) else {
                self.failed
                    .insert(clip.to_owned(), (asset.to_owned(), PathBuf::new()));
                continue;
            };
            if xhape_svg::is_svg(&path) {
                match SvgOpening::start(asset, path.clone()) {
                    Ok(opening) => {
                        self.opening.insert(clip.to_owned(), opening);
                    }
                    Err(_) => self.fail((clip, asset), path),
                }
                continue;
            }
            match VideoPlayer::start(&path) {
                Ok(player) => {
                    self.players
                        .insert(clip.to_owned(), player.for_asset(asset));
                }
                Err(_) => self.fail((clip, asset), path),
            }
        }
    }

    /// Keeps `player`, of the clip `clip` that stopped, open and idle; the oldest idle ones beyond
    /// [`WARM_PLAYERS`] are closed, and so is one that failed to open.
    fn park(&mut self, clip: String, player: VideoPlayer) {
        if player.state() == PlayerState::Failed {
            return self.close(player);
        }
        if let Some(old) = self.idle.iter().position(|idle| idle.clip == clip) {
            let old = self.idle.remove(old).expect("the position was just found");
            self.close(old.player);
        }
        // The last picture is no use to a stopped clip, and it is the largest thing the player holds.
        player.forget();
        self.idle.push_back(Idle {
            clip,
            player,
            since: Instant::now(),
        });
        while crowded(self.idle.len(), warm_pixels(&self.idle)) {
            if let Some(oldest) = self.idle.pop_front() {
                self.close(oldest.player);
            }
        }
    }

    /// Closes the idle players that stopped [`WARM_FOR`] or longer before `now`.
    fn close_cold(&mut self, now: Instant) {
        while let Some(idle) = self
            .idle
            .pop_front_if(|idle| now.duration_since(idle.since) >= WARM_FOR)
        {
            self.close(idle.player);
        }
    }

    /// How many videos are open: those of the clips that play, and those that stopped.
    pub fn open_players(&self) -> (usize, usize) {
        (self.players.len(), self.idle.len())
    }

    /// The idle player of `clip` that plays `asset`, with no picture of where it stopped. An idle
    /// player of the clip with another asset is stale and closed.
    fn take_idle(&mut self, clip: &str, asset: &str) -> Option<VideoPlayer> {
        let at = self.idle.iter().position(|idle| idle.clip == clip)?;
        let Idle { player, .. } = self.idle.remove(at)?;
        if player.asset() != asset {
            self.close(player);
            return None;
        }
        player.forget();
        Some(player)
    }
}

impl Drop for VideoDeck {
    fn drop(&mut self) {
        let players: Vec<VideoPlayer> = self
            .players
            .drain()
            .map(|(_, player)| player)
            .chain(self.idle.drain(..).map(|idle| idle.player))
            .collect();
        for player in players {
            self.close(player);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sound_should_push_particles_the_way_they_go_and_never_make_them_jump() {
        let heard = |travel| Sound {
            travel: [travel; Band::ALL.len()],
            ..Sound::default()
        };
        let mut pushed = Pushed::default();
        let mut gone = |travel, sign| pushed.by(&heard(travel), sign).travel[0];
        assert_eq!(gone(50.0, 1.0), 0.0);
        assert_eq!(gone(52.0, 1.0), 2.0);
        assert_eq!(gone(52.0, -1.0), 2.0, "turning round moves nothing");
        assert_eq!(gone(55.0, -1.0), -1.0);
        assert_eq!(
            gone(60.0, 0.0),
            -1.0,
            "nor does the sound while they are held"
        );
        assert_eq!(gone(0.0, -1.0), -1.0, "nor does another source");
    }

    #[test]
    fn idle_players_are_kept_by_count_and_by_picture_size() {
        let (hd, uhd) = (1920 * 1080, 3840 * 2160);
        assert!(!crowded(WARM_PLAYERS, WARM_PLAYERS as u64 * hd));
        assert!(crowded(WARM_PLAYERS + 1, 0));
        assert!(!crowded(3, 3 * uhd), "three 4K clips fit");
        assert!(crowded(4, 4 * uhd), "a fourth 4K clip does not");
        assert!(!crowded(8, 8 * hd), "eight 1080p clips fit");
    }

    use super::*;

    #[test]
    fn an_svg_is_drawn_again_only_when_its_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logo.svg");
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="#f00"/></svg>"##,
        )
        .unwrap();
        let mut clip = SvgClip {
            asset: "a".into(),
            svg: open_svg(&path).unwrap(),
            size: (0, 0),
            frame: None,
        };
        let first = clip.picture((1920, 1080), VideoFit::Fit, 1.0);
        assert_eq!((first.width, first.height, first.alpha), (1920, 960, true));
        assert!(Arc::ptr_eq(
            &first,
            &clip.picture((1920, 1080), VideoFit::Fit, 1.0)
        ));
        let bigger = clip.picture((1920, 1080), VideoFit::Fit, 2.0);
        assert_eq!((bigger.width, bigger.height, bigger.index), (3840, 1920, 1));
        let capped = clip.picture((1920, 1080), VideoFit::Fit, 100.0);
        assert_eq!(capped.width, 8192);
        let fill = clip.picture((1920, 1080), VideoFit::Fill, 1.0);
        assert_eq!((fill.width, fill.height), (2160, 1080));
        let stretch = clip.picture((1920, 1080), VideoFit::Stretch, 1.0);
        assert_eq!((stretch.width, stretch.height), (1920, 1080));
        assert_eq!(
            &stretch.rgba[..4],
            [255, 0, 0, 255],
            "the whole picture is the drawing"
        );
        let own = clip.picture((1920, 1080), VideoFit::None, 1.0);
        assert_eq!((own.width, own.height), (100, 50));
    }

    fn layer(generator: Generator) -> Layer {
        Layer {
            track: "t".into(),
            clip: "clip".into(),
            asset: String::new(),
            frame: 0,
            flow: None,
            generator: Some(generator),
            fit: Default::default(),
            opacity: 1.0,
            mixer: None,
            blend: Default::default(),
            clip_transform: Default::default(),
            layer_transform: Default::default(),
            crop: [0.0; 4],
            effects: Vec::new(),
            effect_mix: None,
            elapsed: Duration::ZERO,
            length: Default::default(),
            beats: 0.0,
            group: None,
        }
    }

    /// Shows a clip of the live input `device`, which has no picture: black over all of the composition.
    fn show_black(deck: &mut VideoDeck, device: &str) {
        let input = Generator::LiveInput {
            device: device.into(),
            size: Default::default(),
            rate: Default::default(),
            low_bandwidth: false,
            people_only: false,
            background: Background::Clear,
            sound: false,
        };
        let shown = deck.pictures(
            vec![layer(input)],
            (0, 0),
            &Default::default(),
            Scene::empty(),
        );
        assert_eq!(shown[0].frame.as_ref().unwrap().rgba[..], [0, 0, 0, 255]);
        assert_eq!(shown[0].layer.fit, VideoFit::Stretch);
    }

    #[test]
    fn a_live_input_with_only_its_people_shows_nothing_while_it_has_no_picture() {
        let mut deck = VideoDeck::new(|_| None);
        let input = Generator::LiveInput {
            device: String::new(),
            size: Default::default(),
            rate: Default::default(),
            low_bandwidth: false,
            people_only: true,
            background: Background::Clear,
            sound: false,
        };
        let shown = deck.pictures(
            vec![layer(input)],
            (0, 0),
            &Default::default(),
            Scene::empty(),
        );
        assert!(shown[0].frame.is_none());
        assert!(deck.people.is_empty());
    }

    #[test]
    fn a_live_input_without_a_device_shows_black_and_opens_nothing() {
        let mut deck = VideoDeck::new(|_| None);
        show_black(&mut deck, "");
        assert!(deck.lives.is_empty());
    }

    #[test]
    fn a_live_input_not_connected_shows_black_and_closes_with_its_clip() {
        let mut deck = VideoDeck::new(|_| None);
        show_black(&mut deck, "/dev/xhape-no-such-camera");
        assert_eq!(deck.lives.len(), 1);
        deck.release_live();
        assert!(deck.lives.is_empty());
        show_black(&mut deck, "/dev/xhape-no-such-camera");
        assert_eq!(deck.lives.len(), 1);
        // No layer shows it any more.
        deck.pictures(Vec::new(), (0, 0), &Default::default(), Scene::empty());
        assert!(deck.lives.is_empty());
    }

    #[test]
    fn an_ndi_source_not_there_shows_black_and_opens_no_camera() {
        let mut deck = VideoDeck::new(|_| None);
        show_black(&mut deck, "ndi:NOWHERE (nothing)");
        assert!(matches!(
            deck.lives["ndi:NOWHERE (nothing)"].source,
            LiveInput::Ndi(_)
        ));
    }

    #[test]
    fn a_media_node_loops_its_video_on_the_clip_time_made_faster_and_later() {
        let rate = Rate::new(25, 1);
        // A 4 second video of 100 frames.
        let frame = |seconds, speed, offset| media_frame(seconds, speed, offset, rate, 100);
        assert_eq!(frame(1.0, 1.0, 0.0), 25);
        assert_eq!(frame(4.4, 1.0, 0.0), 10, "a loop starts over");
        assert_eq!(frame(1.0, 2.0, 0.0), 50);
        assert_eq!(frame(1.0, 1.0, 1.0), 50);
        assert_eq!(frame(0.5, -1.0, 0.0), 87, "backwards");
        assert_eq!(frame(1.0, f32::NAN, 0.0), 0);
        assert_eq!(media_frame(9.0, 1.0, 0.0, rate, 1), 0, "a still has one");
    }

    #[test]
    fn the_media_of_a_graph_clip_is_kept_under_its_clip_and_closed_with_it() {
        use xhape_project::graph::{Node, NodeKind};
        let node = |id: &str, kind, media| Node {
            id: id.into(),
            kind,
            x: 0.0,
            y: 0.0,
            values: Default::default(),
            code: None,
            media: Some(media),
        };
        let patch = Patch {
            id: "graph".into(),
            name: "Graph".into(),
            kind: xhape_project::graph::PatchKind::Generator,
            duration: 10.0,
            nodes: vec![
                node(
                    "words",
                    NodeKind::Text,
                    NodeMedia::Text {
                        text: "Hi".into(),
                        font: "Inter".into(),
                        size: 0.2,
                        colour: "#ffffff".into(),
                        align: Default::default(),
                    },
                ),
                node(
                    "file",
                    NodeKind::Media,
                    NodeMedia::Asset {
                        asset: "gone".into(),
                    },
                ),
                node(
                    "camera",
                    NodeKind::LiveInput,
                    NodeMedia::Live {
                        device: String::new(),
                    },
                ),
                Node {
                    id: "over".into(),
                    kind: NodeKind::Over,
                    x: 0.0,
                    y: 0.0,
                    values: Default::default(),
                    code: None,
                    media: None,
                },
                Node {
                    id: "out".into(),
                    kind: NodeKind::Over,
                    x: 0.0,
                    y: 0.0,
                    values: Default::default(),
                    code: None,
                    media: None,
                },
            ],
            edges: ["words", "file", "camera"]
                .iter()
                .zip([("over", "a"), ("over", "b"), ("out", "b")])
                .map(|(from, (to, input))| xhape_project::graph::Edge {
                    from: (*from).into(),
                    to: to.into(),
                    input: input.into(),
                })
                .chain([xhape_project::graph::Edge {
                    from: "over".into(),
                    to: "out".into(),
                    input: "a".into(),
                }])
                .collect(),
            output: "out".into(),
            comments: Vec::new(),
            groups: Vec::new(),
            exposed: Vec::new(),
        };
        patch.order().unwrap();
        let graphs = Library {
            patches: vec![patch],
            ..Default::default()
        };
        let layer = layer(Generator::Graph {
            patch: "graph".into(),
            values: Default::default(),
            media: Default::default(),
        });
        let mut deck = VideoDeck::new(|_| None);
        let shown = deck.pictures(vec![layer], (1920, 1080), &graphs, Scene::empty());
        let media = &shown[0].media;
        assert_eq!(
            media.iter().map(|m| m.node.as_str()).collect::<Vec<_>>(),
            ["words", "file", "camera"]
        );
        assert!(media[0].frame.is_some(), "the text is drawn");
        assert!(media[1].frame.is_none(), "an offline file shows nothing");
        assert!(media[2].frame.is_none(), "no device shows nothing");
        assert_eq!(
            media_assets(
                &graphs,
                &[&serde_json::from_value(serde_json::json!({
                    "id": "clip",
                    "generator": { "kind": "graph", "patch": "graph" },
                }))
                .unwrap()]
            ),
            [("clip/file".to_owned(), "gone".to_owned())]
        );
        // The editor's preview: the text is drawn, an offline file and a closed device show nothing.
        let (preview, wanted) =
            deck.preview_media(&graphs.patches[0], (1920, 1080), &Default::default());
        assert!(
            wanted.is_empty(),
            "no file to decode when the asset is offline"
        );
        assert_eq!(
            preview
                .iter()
                .map(|m| m.frame.is_some())
                .collect::<Vec<_>>(),
            [true, false, false]
        );
        assert!(deck.generated.contains_key("clip/words"));
        deck.pictures(Vec::new(), (0, 0), &graphs, Scene::empty());
        assert!(deck.generated.is_empty(), "closed with its clip");
    }

    #[test]
    fn a_text_that_rains_is_a_graph_with_its_sheet_and_lets_go_of_it_with_its_clip() {
        let graphs = Library::default();
        let mut deck = VideoDeck::new(|_| None);
        let mut shown = |motion: &str| {
            let text = serde_json::json!({
                "kind": "animatedText", "motion": motion, "opacity": 0.5, "enter": "none", "exit": "none"
            });
            let layer = layer(serde_json::from_value(text).unwrap());
            let shown = deck.pictures(vec![layer], (1920, 1080), &graphs, Scene::empty());
            (shown, deck.raining.len(), deck.generated.len())
        };
        let (rain, sheets, pictures) = shown("rain");
        assert!(rain[0].frame.is_none() && rain[0].graph.is_some());
        assert!(rain[0].media[0].frame.is_some());
        assert_eq!(rain[0].layer.opacity, 0.5);
        assert_eq!((sheets, pictures), (1, 0));
        let (still, sheets, _) = shown("none");
        assert!(still[0].frame.is_some() && still[0].graph.is_none());
        assert_eq!(sheets, 0, "it does not rain any more");
        shown("rain");
        deck.pictures(Vec::new(), (0, 0), &graphs, Scene::empty());
        assert!(deck.raining.is_empty(), "closed with its clip");
    }

    fn fixture_deck() -> VideoDeck {
        VideoDeck::new(|asset| {
            (asset == "v1").then(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gray25.mp4")
            })
        })
    }

    /// Calls `keep_players` until the player of `clip` has opened or `limit` runs out.
    fn open(deck: &mut VideoDeck, wanted: &[(&str, &str)], clip: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            deck.keep_players(wanted);
            if deck
                .players
                .get(clip)
                .is_some_and(|player| player.state() == PlayerState::Ready)
                || deck.failed.contains_key(clip)
            {
                return;
            }
            assert!(Instant::now() < deadline, "{clip} never opened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_pending_player_has_no_probe_and_is_not_reported() {
        let mut deck = VideoDeck::new(|_| None);
        deck.players.insert("c".into(), VideoPlayer::pending("v1"));
        assert_eq!(probe_of(&deck.players, &deck.svgs, "v1"), None);
        assert!(deck.players_decoding().is_empty());
        assert!(deck.take_decode_timings().is_empty());
        assert_eq!(deck.decoding(), None);
    }

    #[test]
    fn a_failed_open_lands_in_failed_without_waiting() {
        let mut deck = VideoDeck::new(|_| Some(PathBuf::from("/nonexistent/xhape.mp4")));
        let started = std::time::Instant::now();
        deck.keep_players(&[("c", "v1")]);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "keeping players does not wait for the open"
        );
        open(&mut deck, &[("c", "v1")], "c");
        assert!(!deck.players.contains_key("c"));
        assert_eq!(
            deck.failed().map(|(clip, _)| clip).collect::<Vec<_>>(),
            ["c"]
        );
        assert_eq!(
            deck.take_failures(),
            [PathBuf::from("/nonexistent/xhape.mp4")]
        );
        deck.keep_players(&[("c", "v1")]);
        assert!(deck.take_failures().is_empty(), "told once");
    }

    #[test]
    fn a_stopped_clip_goes_idle_and_is_taken_back_open_without_its_picture() {
        let mut deck = fixture_deck();
        open(&mut deck, &[("c", "v1")], "c");
        let player = &deck.players["c"];
        player.request(3);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while player.latest().is_none() {
            assert!(Instant::now() < deadline, "no frame arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = std::ptr::from_ref(player.stats());

        deck.keep_players(&[]);
        assert!(deck.players.is_empty());
        assert_eq!(deck.idle.len(), 1);

        deck.keep_players(&[("c", "v1")]);
        assert!(deck.idle.is_empty());
        let player = &deck.players["c"];
        assert_eq!(std::ptr::from_ref(player.stats()), before, "not reopened");
        assert_eq!(player.state(), PlayerState::Ready);
        assert!(player.latest().is_none(), "the old place is not shown");
    }

    #[test]
    fn an_idle_player_of_another_file_is_not_reused_and_relinking_closes_them() {
        let mut deck = fixture_deck();
        deck.players.insert("c".into(), VideoPlayer::pending("old"));
        deck.keep_players(&[]);
        assert_eq!(deck.idle.len(), 1);
        deck.keep_players(&[("c", "v1")]);
        assert!(deck.idle.is_empty(), "the stale one was closed");
        assert_eq!(deck.players["c"].asset(), "v1");
        deck.keep_players(&[]);
        assert_eq!(deck.idle.len(), 1);
        deck.retry_failed();
        assert!(deck.idle.is_empty());
    }

    #[test]
    fn a_clip_on_air_that_changes_its_file_closes_the_old_one() {
        let mut deck = fixture_deck();
        deck.players.insert("c".into(), VideoPlayer::pending("old"));
        deck.keep_players(&[("c", "v1")]);
        assert_eq!(deck.players["c"].asset(), "v1");
        assert!(deck.idle.is_empty(), "the old one is not kept");
    }

    #[test]
    fn the_warm_pool_closes_the_oldest_beyond_its_cap() {
        let mut deck = VideoDeck::new(|_| None);
        for clip in 0..WARM_PLAYERS + 2 {
            deck.players
                .insert(clip.to_string(), VideoPlayer::pending("v1"));
            deck.keep_players(&[]);
        }
        assert_eq!(deck.idle.len(), WARM_PLAYERS);
        let kept: Vec<_> = deck.idle.iter().map(|idle| idle.clip.as_str()).collect();
        assert_eq!(kept.first(), Some(&"2"), "0 and 1 were the oldest");
        assert_eq!(kept.last(), Some(&"9"));
    }

    #[test]
    fn close_cold_should_close_only_what_stopped_long_ago() {
        let mut deck = VideoDeck::new(|_| None);
        for clip in ["old", "new"] {
            deck.park(clip.into(), VideoPlayer::pending("v1"));
        }
        let start = deck.idle[0].since;
        deck.idle[1].since = start + Duration::from_secs(1);

        deck.close_cold(start + WARM_FOR);

        assert_eq!(deck.open_players(), (0, 1));
        assert_eq!(deck.idle[0].clip, "new");
    }

    fn vj() -> Vj {
        serde_json::from_value(serde_json::json!({
            "decks": [],
            "layers": [{
                "id": "l",
                "clips": [
                    { "id": "c", "asset": "v1" },
                    { "id": "c2", "asset": "v1" },
                    { "id": "c3", "asset": "gone" },
                ],
            }],
        }))
        .unwrap()
    }

    #[test]
    fn blackout_should_keep_decoding_at_the_live_clock_without_showing_pictures() {
        let vj = vj();
        let mut deck = fixture_deck();
        let mut play = GridPlay::default();
        let tick = |secs| Tick::from(Duration::from_secs_f64(secs));
        assert!(play.launch(&vj, "c", tick(0.0)));
        let wait_for = |deck: &mut VideoDeck, play: &GridPlay, at, expected| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let shown = deck.show_grid(&vj, play, tick(at), (0, 0), Scene::empty());
                if play.blackout() {
                    assert!(shown.is_empty(), "blackout never publishes a picture");
                }
                if deck
                    .players
                    .get("c")
                    .and_then(VideoPlayer::latest)
                    .is_some_and(|frame| frame.index == expected)
                {
                    return;
                }
                assert!(Instant::now() < deadline, "frame {expected} did not arrive");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(&mut deck, &play, 0.2, 5);
        for (at, index) in [(0.8, 20), (1.2, 30)] {
            play.set_blackout(Some(true));
            wait_for(&mut deck, &play, at, index);
            assert!(deck.held.is_empty());
            play.set_blackout(Some(false));
            let shown = deck.show_grid(&vj, &play, tick(at), (0, 0), Scene::empty());
            assert_eq!(shown[0].frame.as_ref().unwrap().index, index);
            assert_eq!(shown[0].layer.frame, index);
        }

        // A clip launched during blackout must not resurrect the previous clip's held picture.
        play.set_blackout(Some(true));
        deck.players.insert("c2".into(), VideoPlayer::pending("v1"));
        assert!(play.launch(&vj, "c2", tick(1.4)));
        assert!(
            deck.show_grid(&vj, &play, tick(1.5), (0, 0), Scene::empty())
                .is_empty()
        );
        play.set_blackout(Some(false));
        assert!(
            deck.show_grid(&vj, &play, tick(1.5), (0, 0), Scene::empty())
                .is_empty()
        );
    }

    #[test]
    fn a_layer_whose_clip_is_still_opening_keeps_showing_the_last_picture() {
        let vj = vj();
        let mut deck = fixture_deck();
        let mut play = GridPlay::default();
        let tick = |secs| Tick::from(Duration::from_secs_f64(secs));
        play.launch(&vj, "c", tick(0.0));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let shown = loop {
            let shown = deck.show_grid(&vj, &play, tick(0.1), (0, 0), Scene::empty());
            if shown.iter().all(|s| s.frame.is_some()) && !shown.is_empty() {
                break shown;
            }
            assert!(Instant::now() < deadline, "no picture");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(shown[0].layer.clip, "c");

        // The next clip's file never finishes opening.
        deck.players.insert("c2".into(), VideoPlayer::pending("v1"));
        play.launch(&vj, "c2", tick(1.0));
        let shown = deck.show_grid(&vj, &play, tick(1.1), (0, 0), Scene::empty());
        assert_eq!(shown.len(), 1, "the layer is not left empty");
        assert_eq!(shown[0].layer.clip, "c", "the last picture is held");
        assert!(shown[0].frame.is_some());

        // A clip whose file cannot be opened is not waited for.
        play.launch(&vj, "c3", tick(2.0));
        assert!(
            deck.show_grid(&vj, &play, tick(2.1), (0, 0), Scene::empty())
                .is_empty()
        );
    }
}
