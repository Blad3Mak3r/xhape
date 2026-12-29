//! The still picture a generator's cell shows: what the generator really draws, at one moment chosen to show it well.
//!
//! Most are drawn at once, on the CPU, by the code that draws them in the show. A graph (as is the rain of a text) only
//! the GPU draws, so a thread
//! with a screen of its own does it: until then the cell shows [`waiting`], and [`arrivals`] says when to look again.
//! Nothing here knows Slint.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use xhape_core::FrameRate;
use xhape_project::generator::{Clocks, Generator, WaveformStyle};
use xhape_project::graph::{Library, NodeKind, Patch};
use xhape_project::mapping::{OutlineInput, Rect};
use xhape_project::vj_modulation::{Bands, SPECTRUM, Sound, WAVE};
use xhape_video::{Frame, Moment, RainingText, generated};

use super::cells::hex;

/// The size of a sketch.
const SIZE: (u32, u32) = (256, 144);
/// The composition the generators are drawn to: small, so lines of a few pixels are seen in a cell.
const COMPOSITION: (u32, u32) = (640, 360);
/// The dark of an empty composition, and the grey under a text too dark to be read on it.
const GROUND: [u8; 3] = [5, 6, 7];
const PAPER: [u8; 3] = [150, 156, 162];
/// How many sketches are kept: some 38 MB of them.
const KEPT: usize = 256;
/// When a graph is drawn, and how many frames of it come before when it feeds back on itself.
const GRAPH_SECONDS: f64 = 2.4;
const GRAPH_FRAMES: u32 = 45;
const BPM: f64 = 120.0;
/// How long [`stop`] waits.
const STOP: Duration = Duration::from_secs(2);

/// A generator's picture in a cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Swatch {
    pub width: u32,
    pub height: u32,
    /// Opaque RGBA.
    pub rgba: Arc<[u8]>,
}

impl Swatch {
    fn new(rgba: Vec<u8>) -> Self {
        Self {
            width: SIZE.0,
            height: SIZE.1,
            rgba: rgba.into(),
        }
    }
}

/// A graph to draw and the key of its sketch.
struct Job {
    key: u64,
    graph: Drawing,
}

/// A graph, its values and, for the rain of a text, what its Media node shows.
struct Drawing {
    patch: Patch,
    values: Values,
    sheet: Option<Arc<Frame>>,
}

impl Drawing {
    /// The graph that draws `generator`; `None` for one the CPU draws, and for one that has nothing to draw.
    fn of(generator: &Generator, graphs: &Library) -> Option<Self> {
        if let Generator::Graph { patch, values, .. } = generator {
            return Some(Self {
                patch: graphs.generator(patch)?.clone(),
                values: values.clone(),
                sheet: None,
            });
        }
        let rain = RainingText::default().of(generator, COMPOSITION)?;
        Some(Self {
            patch: rain.patch,
            values: Values::default(),
            sheet: Some(rain.sheet),
        })
    }

    /// What tells it from the others whatever its values are: texts that rain all have the same graph.
    fn id(&self) -> String {
        match &self.sheet {
            None => self.patch.id.clone(),
            Some(sheet) => format!("{}/{:x}", self.patch.id, sheet.index),
        }
    }
}

type Values = BTreeMap<String, f32>;

#[derive(Default)]
struct Shelf {
    done: HashMap<u64, Swatch>,
    /// The last sketch of each graph, shown while one with other values is drawn.
    latest: HashMap<String, Swatch>,
    jobs: VecDeque<Job>,
    /// Graphs are drawn: between [`start`] and [`stop`].
    open: bool,
    /// The last thread that drew them, and whether it still takes jobs.
    worker: Option<JoinHandle<()>>,
    working: bool,
}

impl Shelf {
    fn keep(&mut self, key: u64, sketch: Swatch) {
        if self.done.len() >= KEPT {
            self.done.clear();
            self.latest.clear();
        }
        self.done.insert(key, sketch);
    }
}

static SHELF: LazyLock<Mutex<Shelf>> = LazyLock::new(Mutex::default);
static ARRIVALS: AtomicU64 = AtomicU64::new(0);

fn shelf() -> MutexGuard<'static, Shelf> {
    SHELF.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets the graphs be drawn. Until then they show [`waiting`], so nothing but the app uses the GPU.
pub fn start() {
    shelf().open = true;
}

/// Ends the drawing of graphs and waits for it. Call it before the process ends: the driver of the
/// GPU can crash it when a thread is still drawing while its libraries close.
pub fn stop() {
    let worker = {
        let mut shelf = shelf();
        shelf.open = false;
        shelf.jobs.clear();
        shelf.worker.take()
    };
    let Some(worker) = worker else { return };
    // A driver that hangs must not keep the app from closing.
    let asked = Instant::now();
    while !worker.is_finished() {
        if asked.elapsed() > STOP {
            log::warn!("the pictures of the graphs did not stop in time");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = worker.join();
}

/// How many sketches the thread has finished: when it changes, a cell that was waiting has its picture.
pub fn arrivals() -> u64 {
    ARRIVALS.load(Ordering::Acquire)
}

/// The sketch of `generator`, whose graph is one of `graphs`. It never waits for the GPU.
pub fn swatch(generator: &Generator, graphs: &Library) -> Swatch {
    let key = key(generator, graphs);
    if let Some(done) = shelf().done.get(&key) {
        return done.clone();
    }
    if !on_the_gpu(generator) {
        let sketch = drawn(generator);
        shelf().keep(key, sketch.clone());
        return sketch;
    }
    let Some(graph) = Drawing::of(generator, graphs) else {
        if generator.rains() {
            // A text with nothing to rain.
            let sketch = drawn(generator);
            shelf().keep(key, sketch.clone());
            return sketch;
        }
        return waiting();
    };
    let mut shelf = shelf();
    let shown = shelf.latest.get(&graph.id()).cloned();
    if !shelf.open {
        return shown.unwrap_or_else(waiting);
    }
    if !shelf.jobs.iter().any(|job| job.key == key) {
        shelf.jobs.push_back(Job { key, graph });
    }
    if !shelf.working {
        // The one before may still be letting go of the GPU.
        let before = shelf.worker.take();
        shelf.worker = std::thread::Builder::new()
            .name("xhape-sketches".into())
            .spawn(move || {
                before.map(JoinHandle::join);
                work();
            })
            .inspect_err(|err| log::warn!("the pictures of the graphs cannot be drawn: {err}"))
            .ok();
        shelf.working = shelf.worker.is_some();
    }
    shown.unwrap_or_else(waiting)
}

/// [`swatch`], waiting for the picture of a graph.
pub fn finished(generator: &Generator, graphs: &Library) -> Swatch {
    let key = key(generator, graphs);
    if let Some(done) = shelf().done.get(&key) {
        return done.clone();
    }
    let Some(drawing) = Drawing::of(generator, graphs) else {
        return swatch(generator, graphs);
    };
    let sketch = screen()
        .and_then(|mut screen| graph(&mut screen, &drawing))
        .unwrap_or_else(waiting);
    shelf().keep(key, sketch.clone());
    sketch
}

/// Whether only the GPU draws `generator`.
fn on_the_gpu(generator: &Generator) -> bool {
    matches!(generator, Generator::Graph { .. }) || generator.rains()
}

/// What tells the sketch of `generator` from any other.
fn key(generator: &Generator, graphs: &Library) -> u64 {
    let mut hash = DefaultHasher::new();
    format!("{generator:?}").hash(&mut hash);
    if let Generator::Graph { patch, .. } = generator
        && let Some(patch) = graphs.generator(patch)
    {
        format!("{patch:?}").hash(&mut hash);
    }
    hash.finish()
}

/// Draws the graphs asked for until none is left, and lets go of the GPU.
fn work() {
    let mut screen = screen();
    loop {
        let job = {
            let mut shelf = shelf();
            let Some(job) = shelf.jobs.pop_front() else {
                shelf.working = false;
                return;
            };
            // Asked for again while it was being drawn.
            if shelf.done.contains_key(&job.key) {
                continue;
            }
            job
        };
        // One that cannot be drawn keeps the picture of waiting, not to be tried at every change.
        let sketch = screen
            .as_mut()
            .and_then(|screen| graph(screen, &job.graph))
            .unwrap_or_else(waiting);
        let mut shelf = shelf();
        shelf.keep(job.key, sketch.clone());
        shelf.latest.insert(job.graph.id(), sketch);
        ARRIVALS.fetch_add(1, Ordering::Release);
    }
}

fn screen() -> Option<xhape_render::Screen> {
    xhape_render::Screen::offscreen()
        .inspect_err(|err| log::warn!("the graphs have no pictures: {err}"))
        .ok()
}

/// What a graph shows until it is drawn: faint stripes, so its cell does not look empty.
fn waiting() -> Swatch {
    static WAITING: LazyLock<Swatch> = LazyLock::new(|| {
        let (w, h) = SIZE;
        let pixels = (0..w * h).flat_map(|at| {
            let lit = (at % w + at / w) % 24 < 2;
            if lit {
                [47, 59, 82, 255]
            } else {
                [28, 32, 46, 255]
            }
        });
        Swatch::new(pixels.collect())
    });
    WAITING.clone()
}

/// What the Media nodes show in a sketch, which cannot open the files of the show: the side of a
/// square picture of Xhape's own symbol, and its pixels.
fn stand_in() -> &'static (u32, Vec<u8>) {
    static SYMBOL: LazyLock<(u32, Vec<u8>)> = LazyLock::new(|| {
        let side = SIZE.1 * 2;
        let drawing = include_bytes!("../../../../branding/xhape-symbol.svg");
        let pixels = xhape_svg::Svg::from_data(drawing).map_or_else(
            |err| {
                log::warn!("the sketches of media have no picture: {err}");
                vec![0; (side * side * 4) as usize]
            },
            |svg| svg.rasterise(side, side, true),
        );
        (side, pixels)
    });
    &SYMBOL
}

fn graph(screen: &mut xhape_render::Screen, drawing: &Drawing) -> Option<Swatch> {
    let Drawing {
        patch,
        values,
        sheet,
    } = drawing;
    use xhape_render::{
        Blend, Effects, GraphMedia, GraphSource, Item, Picture, Pixels, Post, Time, validate_graph,
    };
    validate_graph(patch)
        .inspect_err(|err| log::warn!("the graph {} has no picture: {err}", patch.id))
        .ok()?;
    let (width, height) = (SIZE.0 * 2, SIZE.1 * 2);
    let feeds_back = patch
        .nodes
        .iter()
        .any(|node| matches!(node.kind, NodeKind::Feedback | NodeKind::Trails));
    let frames = if feeds_back { GRAPH_FRAMES } else { 1 };
    // As when music plays, for the graphs that follow it.
    let bands = Bands {
        low: 0.7,
        mid: 0.5,
        high: 0.4,
        level: 0.6,
        narrow: [0.6; 6],
    };
    screen.forget_capture_history();
    let (width_of, height_of, pixels) = match sheet {
        Some(sheet) => (sheet.width, sheet.height, &sheet.rgba[..]),
        None => {
            let (side, symbol) = stand_in();
            (*side, *side, &symbol[..])
        }
    };
    let media: Vec<GraphMedia<'_>> = patch
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Media)
        .map(|node| GraphMedia {
            node: &node.id,
            // Another picture has another id, as a screen keeps the last one it was given.
            id: sheet.as_ref().map_or(1, |sheet| sheet.index),
            width: width_of,
            height: height_of,
            pixels: Pixels::Rgba(pixels),
        })
        .collect();
    let mut picture = None;
    for frame in 1..=frames {
        let seconds = GRAPH_SECONDS - f64::from(frames - frame) / 30.0;
        let time = Time {
            seconds,
            beats: seconds * BPM / 60.0,
        };
        let item = Item::Picture(Picture {
            id: 0,
            width,
            height,
            pixels: Pixels::Rgba(&[]),
            graph: Some(GraphSource {
                patch,
                values,
                time,
                media: &media,
            }),
            graph_effects: None,
            projection: None,
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: Blend::Alpha,
            mixer: None,
            effects: Effects::default(),
            nearest: false,
        });
        let post = Post::default().with_graph_signals(BPM, bands);
        let _ = screen.capture(&[item], (width, height), &post, u64::from(frame));
        picture = screen.capture_finish().pop();
    }
    let picture = picture?;
    let over = laid(
        &picture.rgba,
        |_, _| GROUND,
        (picture.width, picture.height),
    );
    Some(shrunk(&over, (picture.width, picture.height)))
}

/// How long the clip of a sketch lasts.
const LENGTH: Duration = Duration::from_secs(10);

/// The sketch of a generator the CPU draws.
fn drawn(generator: &Generator) -> Swatch {
    match generator {
        Generator::Strobe { colour, .. } => return flash(hex(colour)),
        Generator::LiveInput { .. } => return camera(),
        _ => {}
    }
    let mut generator = generator.clone();
    let slices = slices();
    let mut beats = 0.0;
    let ground = |_: f32, _: f32| GROUND;
    let lit = |x: f32, y: f32| {
        slices.iter().any(|slice| {
            let (x, y) = (x - slice.input.x, y - slice.input.y);
            (0.0..slice.input.width).contains(&x) && (0.0..slice.input.height).contains(&y)
        })
    };
    let behind = |x: f32, y: f32| if lit(x, y) { [30, 34, 39] } else { GROUND };
    let paper = |_: f32, _: f32| PAPER;
    let mut under: &dyn Fn(f32, f32) -> [u8; 3] = &ground;
    match &mut generator {
        // The slices of a show are its own: these are drawn on some made up.
        Generator::Outline {
            slices: chosen,
            cycle,
            ..
        } => {
            chosen.clear();
            beats = f64::from(*cycle) * 0.4;
        }
        Generator::Chaser {
            slices: chosen,
            beats: step,
            ..
        } => {
            chosen.clear();
            beats = f64::from(*step) * 1.01;
            under = &behind;
        }
        Generator::Text { colour, .. }
        | Generator::AnimatedText { colour, .. }
        | Generator::Countdown { colour, .. }
        | Generator::Clock { colour, .. } => {
            let [r, g, b] = hex(colour).map(u32::from);
            if r * 3 + g * 6 + b < 600 {
                under = &paper;
            }
        }
        // The wave made up is tall for a line; round a circle it would hide it.
        Generator::Waveform {
            style: WaveformStyle::Circle,
            gain,
            ..
        } => *gain *= 0.35,
        // At their own size most would be less than a pixel of a cell.
        Generator::Particles { particle_size, .. } => *particle_size *= 2.0,
        _ => {}
    }
    let sound = music();
    let moment = Moment {
        flowed: None,
        // A countdown shows the whole of its time.
        elapsed: match generator {
            Generator::Countdown { .. } => Duration::ZERO,
            // Halfway across.
            Generator::AnimatedText { motion, .. } if motion.crosses() => LENGTH / 2,
            // Still coming in, with its last letters on their way.
            Generator::AnimatedText { transition, .. } => {
                Duration::from_secs_f32(transition * 0.75)
            }
            _ => Duration::from_secs(2),
        },
        length: LENGTH,
        beats,
        size: COMPOSITION,
        outlines: &slices,
        sound: &sound,
        // A time of day and a timecode made up, so the picture stays the same.
        clocks: Clocks {
            day: Duration::from_secs(21 * 3600 + 30 * 60),
            timecode: Some((90_000, FrameRate::Fps25)),
        },
    };
    let (size, rgba) = match generated(&generator, moment) {
        Some(frame) => ((frame.width, frame.height), frame.rgba),
        None => ((1, 1), [0; 4].into()),
    };
    shrunk(&laid(&rgba, under, size), size)
}

/// Four slices side by side for the generators that draw slices.
fn slices() -> [OutlineInput; 4] {
    std::array::from_fn(|at| {
        let input = Rect {
            x: 0.06 + at as f32 * 0.23,
            y: 0.2,
            width: 0.19,
            height: 0.6,
        };
        (at.to_string(), input).into()
    })
}

/// A moment of music for the generators that draw it: strong lows, some notes and a little air.
fn music() -> Sound {
    let mut sound = Sound {
        levels: [0.5; 10],
        travel: [2.0; 10],
        ..Sound::default()
    };
    for (at, level) in sound.spectrum.iter_mut().enumerate() {
        let along = at as f32 / SPECTRUM as f32;
        let notes = (at as f32 * 0.55).sin() * (at as f32 * 0.21).cos();
        let kick = (-((along - 0.12) / 0.07).powi(2)).exp() * 0.3;
        *level = (0.68 - 0.4 * along + kick + 0.16 * notes).clamp(0.05, 1.0);
    }
    for (at, point) in sound.wave.iter_mut().enumerate() {
        let turn = at as f32 / WAVE as f32 * std::f32::consts::TAU;
        *point = (turn * 3.0).sin() * 0.5 + (turn * 7.0).sin() * 0.25 + (turn * 19.0).sin() * 0.12;
    }
    sound
}

/// A strobe as a lamp that has just gone off, since the flash itself is a plain colour.
fn flash(colour: [u8; 3]) -> Swatch {
    let (w, h) = SIZE;
    let pixels = (0..w * h).flat_map(|at| {
        let x = (at % w) as f32 + 0.5 - w as f32 / 2.0;
        let y = (at / w) as f32 + 0.5 - h as f32 / 2.0;
        let away = x.hypot(y) / h as f32;
        let light = (1.25 - away * 1.25).clamp(0.0, 1.0).powi(2);
        // The middle is too bright to have a colour.
        let white = (1.0 - away * 3.0).clamp(0.0, 1.0);
        let [r, g, b] = std::array::from_fn(|i| {
            let c = f32::from(colour[i]);
            let ground = f32::from(GROUND[i]);
            (ground + (c + (255.0 - c) * white - ground) * light) as u8
        });
        [r, g, b, 255]
    });
    Swatch::new(pixels.collect())
}

/// A camera's picture: a stage through a viewfinder. The device itself is not opened for a cell.
fn camera() -> Swatch {
    static CAMERA: LazyLock<Swatch> = LazyLock::new(|| {
        xhape_svg::Svg::from_data(include_bytes!("../../assets/live-input.svg")).map_or_else(
            |_| waiting(),
            |svg| Swatch::new(svg.rasterise(SIZE.0, SIZE.1, false)),
        )
    });
    CAMERA.clone()
}

/// `rgba` over `under`, which says the colour at a point (fractions of the picture), opaque.
fn laid(rgba: &[u8], under: impl Fn(f32, f32) -> [u8; 3], (w, h): (u32, u32)) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for (at, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let alpha = u32::from(pixel[3]);
        if alpha < 255 {
            let (x, y) = (at as u32 % w, at as u32 / w);
            let under = under((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            for (c, u) in pixel.iter_mut().zip(under) {
                *c = ((u32::from(*c) * alpha + u32::from(u) * (255 - alpha)) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    out
}

/// `rgba` at [`SIZE`], each pixel the mean of those it covers.
fn shrunk(rgba: &[u8], (w, h): (u32, u32)) -> Swatch {
    let pixels = rgba.as_chunks::<4>().0;
    let covered = |at: u32, of: u32, from: u32| {
        let start = at * from / of;
        start..((at + 1) * from).div_ceil(of).max(start + 1)
    };
    let mut out = Vec::with_capacity((SIZE.0 * SIZE.1 * 4) as usize);
    for y in 0..SIZE.1 {
        for x in 0..SIZE.0 {
            let columns = covered(x, SIZE.0, w);
            let rows = covered(y, SIZE.1, h);
            let count = columns.len() as u32 * rows.len() as u32;
            let mut sum = [0u32; 3];
            for row in rows {
                for pixel in
                    &pixels[(row * w + columns.start) as usize..(row * w + columns.end) as usize]
                {
                    for (sum, c) in sum.iter_mut().zip(pixel) {
                        *sum += u32::from(*c);
                    }
                }
            }
            out.extend(sum.map(|sum| (sum / count) as u8));
            out.push(255);
        }
    }
    Swatch::new(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(json: &str) -> Swatch {
        drawn(&serde_json::from_str(json).expect("a generator"))
    }

    fn at(sketch: &Swatch, x: f32, y: f32) -> [u8; 3] {
        let (x, y) = ((x * SIZE.0 as f32) as u32, (y * SIZE.1 as f32) as u32);
        let [r, g, b, _] = sketch.rgba.as_chunks::<4>().0[(y * SIZE.0 + x) as usize];
        [r, g, b]
    }

    /// How many pixels are clearly brighter than the dark of the composition.
    fn bright(sketch: &Swatch) -> usize {
        let pixels = sketch.rgba.as_chunks::<4>().0;
        pixels
            .iter()
            .filter(|[r, g, b, _]| *r.max(g).max(b) > 90)
            .count()
    }

    #[test]
    fn every_generator_should_show_something() {
        for kind in [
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
        ] {
            let sketch = of(&format!(r#"{{"kind": "{kind}"}}"#));
            assert_eq!(sketch.rgba.len(), (SIZE.0 * SIZE.1 * 4) as usize);
            assert!(bright(&sketch) > 200, "{kind}: {}", bright(&sketch));
        }
    }

    #[test]
    fn a_sketch_should_have_the_settings_of_its_generator() {
        let gradient = of(r##"{"kind": "gradient", "from": "#000000", "to": "#ffffff"}"##);
        assert!(at(&gradient, 0.02, 0.5)[0] < 40 && at(&gradient, 0.98, 0.5)[0] > 215);
        let chaser = of(r##"{"kind": "chaser", "colour": "#00ff00"}"##);
        assert_eq!(at(&chaser, 0.38, 0.5), [0, 255, 0], "the second slice");
        assert_ne!(at(&chaser, 0.15, 0.5), [0, 255, 0]);
        // Slices of a show that are not the ones made up here.
        assert!(bright(&of(r##"{"kind": "outline", "slices": ["mine"]}"##)) > 200);
    }

    #[test]
    fn a_dark_text_should_be_laid_over_grey() {
        assert_eq!(
            at(
                &of(r##"{"kind": "text", "colour": "#000000"}"##),
                0.01,
                0.01
            ),
            PAPER
        );
        assert_eq!(
            at(
                &of(r##"{"kind": "text", "colour": "#ffffff"}"##),
                0.01,
                0.01
            ),
            GROUND
        );
    }

    #[test]
    fn a_graph_that_is_not_there_should_wait_forever() {
        let missing = Generator::Graph {
            patch: "gone".into(),
            values: Values::default(),
            media: Default::default(),
        };
        assert_eq!(swatch(&missing, &Library::default()), waiting());
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn graphs_should_only_be_drawn_between_the_start_and_the_stop() {
        let graph = |patch: &str| Generator::Graph {
            patch: patch.into(),
            values: Values::default(),
            media: Default::default(),
        };
        let library = Library::default();
        assert_eq!(swatch(&graph("builtin/voronoi-cells"), &library), waiting());
        assert!(shelf().worker.is_none(), "not started");
        start();
        let before = arrivals();
        swatch(&graph("builtin/voronoi-cells"), &library);
        let asked = Instant::now();
        while arrivals() == before && asked.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(swatch(&graph("builtin/voronoi-cells"), &library), waiting());
        swatch(&graph("builtin/feedback-tunnel"), &library);
        stop();
        let shelf = shelf();
        assert!(shelf.worker.is_none() && shelf.jobs.is_empty() && !shelf.working);
    }

    /// Draws every built-in graph, and writes all the sketches as one picture when `SKETCHES` names
    /// a file: `cargo test -p xhape-app every_graph_should_be_drawn -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn every_graph_should_be_drawn() {
        let mut all = Vec::new();
        for kind in [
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
        ] {
            all.push(of(&format!(r#"{{"kind": "{kind}"}}"#)));
        }
        for patch in xhape_project::graph::generator_presets() {
            let generator = Generator::Graph {
                patch: patch.id.clone(),
                values: Values::default(),
                media: Default::default(),
            };
            let sketch = finished(&generator, &Library::default());
            assert_ne!(sketch, waiting(), "{}", patch.id);
            all.push(sketch);
        }
        let Ok(path) = std::env::var("SKETCHES") else {
            return;
        };
        let rows: Vec<u8> = all
            .iter()
            .flat_map(|sketch| sketch.rgba.iter().copied())
            .collect();
        let file = std::fs::File::create(path).unwrap();
        let mut png = png::Encoder::new(file, SIZE.0, SIZE.1 * all.len() as u32);
        png.set_color(png::ColorType::Rgba);
        png.write_header().unwrap().write_image_data(&rows).unwrap();
    }
}
