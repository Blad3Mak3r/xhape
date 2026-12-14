use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use xhape_project::Result;
use xhape_project::graph::{Library, Patch, PatchKind, invalid};
use xhape_render::{Blend, Effects, Item, Picture, Post, Screen, SharedGpu, Time};

use crate::App;
use crate::video::{MonitorFrame, MonitorTexture};

#[derive(Default)]
pub struct Preview(Mutex<Renderer>);

/// The renderer of the node thumbnails on the canvas, a screen of its own so the preview's frames
/// and its history are never disturbed.
#[derive(Default)]
pub struct Thumbnails(Mutex<Renderer>);

#[derive(Default)]
struct Renderer {
    screen: Option<Screen>,
    shared: bool,
    shared_unavailable: bool,
    patch: Option<Patch>,
    draft: Library,
    source: Option<(bool, u64)>,
    origin: Option<Instant>,
    progress: Option<Instant>,
    tag: u64,
    first_tag: u64,
    /// The pictures of files its media nodes showed, so they are not decoded on every tick.
    stills: xhape_video::Stills,
    /// The nodes whose thumbnails each have a picture slot of the screen, which keeps the node's
    /// compiled pipeline between draws; a slot of a node that is gone is free again.
    thumbnail_slots: [Option<String>; xhape_render::MAX_LAYERS],
    /// The draft before replacing its output, and exactly which replacements passed validation.
    thumbnail_draft: Option<Patch>,
    validated_outputs: BTreeSet<String>,
}

const WIDTH: u32 = 384;
/// The width of a node viewer frame; its picture is 16:9.
const THUMBNAIL_WIDTH: u32 = 192;

pub(super) fn preview(
    app: &App,
    patch: Patch,
    show_input: bool,
    textured: bool,
) -> Result<MonitorFrame> {
    draw(
        app,
        &app.graph_preview.0,
        patch,
        show_input,
        WIDTH,
        None,
        textured,
    )
}

/// The picture of `node` in `patch`, small: the patch is drawn with that node as its output, for
/// this one picture only (the patch the caller holds is not changed).
pub(super) fn thumbnail(
    app: &App,
    patch: Patch,
    node: String,
    show_input: bool,
    textured: bool,
) -> Result<MonitorFrame> {
    if !patch.nodes.iter().any(|n| n.id == node) {
        return Err(invalid("the graph node is missing"));
    }
    draw(
        app,
        &app.graph_thumbnails.0,
        patch,
        show_input,
        THUMBNAIL_WIDTH,
        Some(&node),
        textured,
    )
}

fn draw(
    app: &App,
    renderer: &Mutex<Renderer>,
    mut patch: Patch,
    show_input: bool,
    width: u32,
    thumbnail: Option<&str>,
    textured: bool,
) -> Result<MonitorFrame> {
    // A thumbnail is read back before it answers: the next one may be of another node.
    let wait = thumbnail.is_some();
    let gpu = textured
        .then(crate::video::output::shared_picture_gpu)
        .flatten();
    let live: Vec<String> = patch.nodes.iter().map(|node| node.id.clone()).collect();
    let kind = patch.kind;
    let show_input = show_input && kind != PatchKind::Generator;
    let (bpm, revision) = {
        let session = app.session.lock().unwrap_or_else(PoisonError::into_inner);
        (session.tempo_bpm(), session.revision().0)
    };
    // What the show drew for this revision, if the editor asked for it recently and it is fresh.
    let show = show_input
        .then(|| app.video_output().graph_feed.sample(revision))
        .flatten()
        .filter(|frame| frame.has_picture());
    let bands = app.modulation().bands();
    let mut renderer = renderer.lock().unwrap_or_else(PoisonError::into_inner);
    let already_validated = if let Some(node) = thumbnail {
        if renderer.thumbnail_draft.as_ref() != Some(&patch) {
            renderer.thumbnail_draft = Some(patch.clone());
            renderer.validated_outputs.clear();
        }
        patch.output = node.to_owned();
        renderer.validated_outputs.contains(node)
    } else {
        false
    };
    let switched = renderer
        .patch
        .as_ref()
        .is_none_or(|before| before.id != patch.id);
    let changed = renderer.patch.as_ref() != Some(&patch);
    if changed {
        if !already_validated {
            xhape_render::validate_graph(&patch)?;
            if let Some(node) = thumbnail {
                renderer.validated_outputs.insert(node.to_owned());
            }
        }
        renderer.patch = Some(patch.clone());
        // A show layer and the preview can reference two versions of the same graph.
        // A thumbnail's graph has an ID of its node, so the renderer keeps one compiled program
        // for each node and builds it again only when that node's graph changes.
        patch.id = match thumbnail {
            Some(node) => format!("thumbnail:{node}"),
            None => renderer.draft.patches.first().map_or_else(
                || uuid::Uuid::new_v4().to_string(),
                |draft| draft.id.clone(),
            ),
        };
        let mut draft = Library {
            active: [(kind, patch.id.clone())].into_iter().collect(),
            patches: vec![patch],
            ..Library::default()
        };
        if kind == PatchKind::Mixer {
            let sample = renderer.draft.patches.get(1).cloned().unwrap_or_else(|| {
                let mut sample = super::graph_template(PatchKind::Generator);
                sample.nodes[0].values = [
                    ("red".into(), 0.95),
                    ("green".into(), 0.25),
                    ("blue".into(), 0.05),
                ]
                .into();
                sample
            });
            draft.active.insert(sample.kind, sample.id.clone());
            draft.patches.push(sample);
        }
        renderer.draft = draft;
    }
    let source = (show_input, if show_input { revision } else { 0 });
    if switched || wait || renderer.source != Some(source) || (show_input && show.is_none()) {
        renderer.first_tag = renderer.tag + 1;
        renderer.progress = None;
        renderer.source = Some(source);
    }
    if switched {
        renderer.origin = None;
    }
    if show_input && show.is_none() {
        return Ok(MonitorFrame::Pixels(vec![0]));
    }

    let seconds = renderer
        .origin
        .get_or_insert_with(Instant::now)
        .elapsed()
        .as_secs_f64();
    let time = show.as_ref().map_or(
        Time {
            seconds,
            beats: seconds * bpm / 60.0,
        },
        |frame| frame.time,
    );
    let draft = &renderer.draft;
    let mut post = Post::default().with_graph_signals(bpm, bands);
    match kind {
        PatchKind::Mixer if show_input => post = post.with_graph_mixer(draft, time, bpm, bands),
        PatchKind::Mixer => post = post.with_graph(draft, time, bpm, bands),
        // A generator is drawn as a clip is, so a graph with filters runs through its passes.
        PatchKind::Generator => {}
        PatchKind::Effect => {
            if let Some(frame) = &show {
                post = post.with_graph_mixer(frame.graphs(), time, bpm, bands);
            }
            let effect = xhape_project::vj_effects::Effect {
                id: draft.patches[0].id.clone(),
                bypass: false,
                solo: false,
                modulation: Default::default(),
                kind: xhape_project::vj_effects::EffectKind::Graph {
                    patch: draft.patches[0].id.clone(),
                    values: Default::default(),
                },
            };
            post = post.with_effect_graphs(&[effect], draft, time);
        }
    }

    let samples = [sample()];
    let generator = (kind == PatchKind::Generator).then(|| draft.patches[0].clone());
    if let Some(frame) = &show {
        let size = frame.size;
        let height = (width * size.1 / size.0.max(1)).max(1);
        let mut out = None;
        frame.with_items(time, post.has_graph_mixer(), &mut |items| {
            out = Some(renderer.capture(items, (width, height), &post, wait, gpu));
        });
        return out.unwrap_or_else(|| Ok(MonitorFrame::Pixels(Vec::new())));
    }
    let size = (width, width * 9 / 16);
    let Some(patch) = &generator else {
        return renderer.capture(&samples, size, &post, wait, gpu);
    };
    // Placed in the picture slot of its node, behind pictures that are not drawn.
    let slot = thumbnail.map_or(0, |node| {
        let slots = &mut renderer.thumbnail_slots;
        for held in slots.iter_mut() {
            if held.as_ref().is_some_and(|id| !live.contains(id)) {
                *held = None;
            }
        }
        let at = slots.iter().position(|held| held.as_deref() == Some(node));
        let at = at
            .or_else(|| slots.iter().position(Option::is_none))
            .unwrap_or(0);
        slots[at] = Some(node.to_owned());
        at
    });
    let mut stills = std::mem::take(&mut renderer.stills);
    // The pictures of the media nodes: a text block, the picture of a file, and a device only when
    // a clip has it open.
    let media = crate::video::output::preview_media(app, patch, size, &mut stills);
    let drawn = crate::video::output::media_pictures("preview", &media);
    let items: Vec<_> = (0..slot)
        .map(|_| hidden())
        .chain([generator_item(patch, time, size, &drawn)])
        .collect();
    let out = renderer.capture(&items, size, &post, wait, gpu);
    renderer.stills = stills;
    out
}

impl Renderer {
    fn capture(
        &mut self,
        pictures: &[Item<'_>],
        size: (u32, u32),
        post: &Post,
        wait: bool,
        gpu: Option<&SharedGpu>,
    ) -> Result<MonitorFrame> {
        if self.shared && self.screen.as_ref().is_some_and(Screen::device_lost) {
            self.shared_unavailable = true;
        }
        let gpu = gpu.filter(|_| !self.shared_unavailable);
        if self.shared != gpu.is_some() {
            self.screen = None;
            self.shared = gpu.is_some();
        }
        // A lost device is replaced; if that fails the next call starts a screen again.
        if let Some(screen) = &mut self.screen
            && screen.device_lost()
            && (self.shared || screen.recover().is_err())
        {
            self.screen = None;
        }
        if self.screen.is_none() {
            let setup = if let Some(gpu) = gpu {
                Screen::viewer_on_gpu(gpu)
            } else {
                Screen::offscreen().map_err(|error| error.to_string())
            };
            match setup {
                Ok(screen) => self.screen = Some(screen),
                Err(_) if gpu.is_some() => {
                    self.shared_unavailable = true;
                    return self.capture(pictures, size, post, wait, None);
                }
                Err(error) => return Err(invalid(error.to_string())),
            }
        }
        let screen = self
            .screen
            .as_mut()
            .ok_or_else(|| invalid("graph preview GPU unavailable"))?;
        if gpu.is_some() {
            if let Ok(Some(texture)) = screen.render_viewer(pictures, size, post) {
                return Ok(MonitorFrame::Texture(MonitorTexture { texture }));
            }
            self.shared_unavailable = true;
            return self.capture(pictures, size, post, wait, None);
        }
        self.tag += 1;
        let mut frames = screen.capture(pictures, size, post, self.tag);
        if wait {
            frames.extend(screen.capture_finish());
        }
        let frame = frames
            .into_iter()
            .rev()
            .find(|frame| frame.tag >= self.first_tag);
        let error = screen
            .errors()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(error) = error {
            self.screen = None;
            return Err(invalid(error));
        }
        if let Some(frame) = frame {
            self.progress = Some(Instant::now());
            let mut rgba = Vec::with_capacity(4 + frame.rgba.len());
            rgba.extend_from_slice(&(frame.width as u16).to_le_bytes());
            rgba.extend_from_slice(&(frame.height as u16).to_le_bytes());
            rgba.extend_from_slice(&frame.rgba);
            Ok(MonitorFrame::Pixels(rgba))
        } else if self.progress.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2)
        {
            self.screen = None;
            self.progress = None;
            Err(invalid("graph preview GPU readback timed out"))
        } else {
            Ok(MonitorFrame::Pixels(Vec::new()))
        }
    }
}

/// A clip made of the generator graph `patch`, as the show draws one.
fn generator_item<'a>(
    patch: &'a Patch,
    time: Time,
    (width, height): (u32, u32),
    media: &'a [xhape_render::GraphMedia<'a>],
) -> Item<'a> {
    static NO_VALUES: std::collections::BTreeMap<String, f32> = std::collections::BTreeMap::new();
    Item::Picture(Picture {
        id: 1,
        width,
        height,
        pixels: xhape_render::Pixels::Rgba(&[]),
        place: [0.0, 0.0, 1.0, 1.0],
        opacity: 1.0,
        blend: Blend::Alpha,
        mixer: None,
        effects: Effects::default(),
        graph: Some(xhape_render::GraphSource {
            patch,
            values: &NO_VALUES,
            time,
            media,
        }),
        graph_effects: None,
        projection: None,
        nearest: false,
    })
}

/// A picture that takes a slot and is not drawn.
fn hidden() -> Item<'static> {
    let mut item = sample();
    if let Item::Picture(picture) = &mut item {
        picture.opacity = 0.0;
    }
    item
}

fn sample() -> Item<'static> {
    static MAIN: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        (0..9)
            .flat_map(|y| {
                (0..16).flat_map(move |x| {
                    [
                        20 + x * 13,
                        60 + y * 20,
                        if (x + y) % 2 == 0 { 40 } else { 95 },
                        255,
                    ]
                })
            })
            .collect()
    });
    Item::Picture(Picture {
        id: 1,
        width: 16,
        height: 9,
        pixels: xhape_render::Pixels::Rgba(&MAIN),
        place: [0.0, 0.0, 1.0, 1.0],
        opacity: 1.0,
        blend: Blend::Alpha,
        mixer: None,
        effects: Effects::default(),
        graph: None,
        graph_effects: None,
        projection: None,
        nearest: true,
    })
}
