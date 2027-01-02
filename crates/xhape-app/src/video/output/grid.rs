use super::*;

use xhape_project::mapping::{ShapeVertex, Slice, SliceShape};

/// What a frame of the VJ grid is drawn from.
pub(crate) struct GridSources<'a> {
    pub grid: &'a crate::vj::SharedGrid,
    pub modulation: &'a crate::modulation::SharedModulation,
    pub deck: &'a SharedDeck,
    /// What FFmpeg read of the videos, which the grid's clock asks the lengths of.
    pub probes: &'a SharedProbes,
    /// The last frame the output windows made, shared among them; `None` evaluates every time.
    /// With the session revision the grid was copied at.
    pub shared: Option<(&'a SharedFrame, u64)>,
    /// The layers and groups slices cut instead of the composition: drawn into their own routes.
    pub slices: &'a xhape_project::mapping::SliceSources,
}

/// How long a frame evaluated for one window is reused by the others: windows on the same refresh
/// ask a few milliseconds apart, and a refresh is 16.7 ms at 60 Hz.
pub(super) const SHARED_FRAME: Duration = Duration::from_millis(4);

/// The grid frame evaluated last, by the window that came first.
pub(crate) type SharedFrame = Mutex<Option<SharedGrid>>;

/// A [`GridFrame`] with what it was evaluated for and when.
pub(crate) struct SharedGrid {
    pub(super) at: Instant,
    /// The session revision it was evaluated for: every window copies the grid at the same revisions.
    pub(super) revision: u64,
    pub(super) size: (u32, u32),
    pub(super) frame: Arc<GridFrame>,
}

impl SharedGrid {
    /// Whether `frame` is young enough to show again for the grid at `revision` in a
    /// composition of `size`.
    pub(super) fn serves(&self, revision: u64, size: (u32, u32), now: Instant) -> bool {
        self.revision == revision
            && self.size == size
            && now.saturating_duration_since(self.at) < SHARED_FRAME
    }
}

/// The grid at one frame: the pictures the deck shows, how the groups look, the clock and the
/// composition's effects. The output windows and the recorder both draw from it.
#[derive(Default)]
pub(crate) struct GridFrame {
    pub shown: Vec<xhape_video::Shown>,
    pub looks: Vec<xhape_video::GroupLook>,
    pub routes: Vec<RouteLook>,
    pub time: xhape_render::Time,
    pub post: xhape_render::Post,
}

/// Moves the grid's clock on to now: what is playing, the instant, and the clock the modulation
/// runs on.
pub(crate) fn tick_grid(
    grid: &crate::vj::SharedGrid,
    probes: &VideoProbes,
    vj: &xhape_project::vj::Vj,
    bpm: f64,
) -> (
    xhape_video::GridPlay,
    xhape_project::playhead::Tick,
    xhape_project::vj_modulation::Clock,
) {
    let (play, now) = {
        let mut grid = grid.lock().unwrap_or_else(PoisonError::into_inner);
        let now = grid.tick(vj, bpm, &|id| probes.probed(id));
        (grid.play.clone(), now)
    };
    let clock = xhape_project::vj_modulation::Clock {
        seconds: now.time.as_secs_f64(),
        beats: now.beats,
    };
    (play, now, clock)
}

/// The frame of the grid for one window: the one another window made less than [`SHARED_FRAME`]
/// ago for the same `vj` and `size` when `sources` shares them, else a new one (see
/// [`evaluate`]). Windows on the same refresh so evaluate the grid once, not once each.
pub(crate) fn grid_frame(
    vj: &xhape_project::vj::Vj,
    bpm: f64,
    sources: &GridSources<'_>,
    drawn: &mut Option<xhape_project::vj::Vj>,
    size: (u32, u32),
    outlines: &[xhape_project::mapping::OutlineInput],
    dt: f32,
) -> Arc<GridFrame> {
    // Held while evaluating, so a window that comes meanwhile waits for this frame and uses it.
    let mut shared = sources.shared.map(|(shared, revision)| {
        (
            shared.lock().unwrap_or_else(PoisonError::into_inner),
            revision,
        )
    });
    if let Some((Some(last), revision)) = shared.as_ref().map(|(g, r)| (g.as_ref(), *r))
        && last.serves(revision, size, Instant::now())
    {
        return Arc::clone(&last.frame);
    }
    let frame = Arc::new(evaluate(vj, bpm, sources, drawn, size, outlines, dt));
    if let Some((shared, revision)) = shared.as_mut() {
        **shared = Some(SharedGrid {
            at: Instant::now(),
            revision: *revision,
            size,
            frame: Arc::clone(&frame),
        });
    }
    frame
}

/// Moves the grid's clock on and gathers what `vj` shows at `bpm` beats a minute, `dt` seconds after
/// the frame before, in a composition of `size`. `drawn` is the grid with its modulated values,
/// kept between frames and patched; it is reset when `vj` changes. `outlines` are the slices an
/// outline generator draws.
fn evaluate(
    vj: &xhape_project::vj::Vj,
    bpm: f64,
    sources: &GridSources<'_>,
    drawn: &mut Option<xhape_project::vj::Vj>,
    size: (u32, u32),
    outlines: &[xhape_project::mapping::OutlineInput],
    dt: f32,
) -> GridFrame {
    let (play, now, clock) = tick_grid(sources.grid, sources.probes, vj, bpm);
    let beats = now.beats;
    // What is drawn is the grid with its modulated values; the stored one is not changed.
    let drawn = sources.modulation.draw(vj, drawn, clock, || {
        play.launches(vj, now, &sources.probes.lengths())
    });
    let sound = sources.modulation.sound();
    let shown = sources
        .deck
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .map(|deck| {
            let scene = xhape_video::Scene {
                outlines,
                sound: &sound,
                clocks: sources.modulation.clocks(),
            };
            deck.show_grid(drawn, &play, now, size, scene)
        })
        .unwrap_or_default();
    let post = if play.blackout() {
        xhape_render::Post::default()
    } else {
        composition_post(drawn, clock, dt).with_graph_mixer(
            &drawn.graphs,
            xhape_render::Time {
                seconds: clock.seconds,
                beats,
            },
            bpm,
            sources.modulation.bands(),
        )
    };
    let mut looks = play.group_looks(drawn);
    looks.extend(play.transition_looks(drawn, now));
    GridFrame {
        shown,
        looks,
        routes: route_looks_for(&play, drawn, sources.slices),
        time: xhape_render::Time {
            seconds: clock.seconds,
            beats,
        },
        post,
    }
}

/// A layer's inputs and visual settings before it is mixed with its neighbours.
#[derive(Clone)]
pub(crate) struct RouteLook {
    id: String,
    /// A slice cuts this layer: it is drawn into a route of its own.
    sliced: bool,
    /// The groups the layer is in that a slice cuts, whose pictures are kept in routes.
    cut_groups: Vec<String>,
    source: Option<String>,
    mask: Option<String>,
    mask_by: xhape_project::vj::MaskBy,
    route_only: bool,
    opacity: f32,
    blend: xhape_project::vj::Blend,
    mixer: Option<xhape_project::vj::LayerMixer>,
    group: Option<String>,
    transform: xhape_project::vj::Transform,
    effects: Vec<xhape_project::vj::Effect>,
    effects_wet: f32,
}

pub(super) fn route_looks(
    play: &xhape_video::GridPlay,
    vj: &xhape_project::vj::Vj,
) -> Vec<RouteLook> {
    route_looks_for(play, vj, &Default::default())
}

/// The route a slice cutting the layer `id` reads: its place from the top of the grid.
pub(crate) fn layer_route(vj: &xhape_project::vj::Vj, id: &str) -> Option<usize> {
    vj.layers.iter().rev().position(|layer| layer.id == id)
}

/// The route a slice cutting the group `id` reads: after the layers' routes, in the groups' order.
pub(crate) fn group_route(vj: &xhape_project::vj::Vj, id: &str) -> Option<usize> {
    let at = vj.groups.iter().position(|group| group.id == id)?;
    Some(xhape_render::MAX_LAYERS + at)
}

/// The route a slice cuts instead of the composition, when it still exists.
pub(crate) fn source_route(
    vj: Option<&xhape_project::vj::Vj>,
    source: &xhape_project::mapping::SliceSource,
) -> Option<usize> {
    use xhape_project::mapping::SliceSource;
    match (vj?, source) {
        (_, SliceSource::Composition) => None,
        (vj, SliceSource::Layer(id)) => layer_route(vj, id),
        (vj, SliceSource::Group(id)) => group_route(vj, id),
    }
}

pub(super) fn route_looks_for(
    play: &xhape_video::GridPlay,
    vj: &xhape_project::vj::Vj,
    slices: &xhape_project::mapping::SliceSources,
) -> Vec<RouteLook> {
    let sliced = |layer: &xhape_project::vj::Layer| {
        slices.layers.contains(&layer.id)
            || vj
                .group_chain(layer.group.as_deref())
                .any(|group| slices.groups.contains(&group.id))
    };
    if !vj.layers.iter().any(|layer| {
        layer.route_only
            || layer.source_layer.is_some()
            || layer.mask_layer.is_some()
            || sliced(layer)
    }) {
        return Vec::new();
    }
    vj.layers
        .iter()
        .rev()
        .map(|layer| RouteLook {
            id: layer.id.clone(),
            sliced: slices.layers.contains(&layer.id),
            cut_groups: vj
                .group_chain(layer.group.as_deref())
                .filter(|group| slices.groups.contains(&group.id))
                .map(|group| group.id.clone())
                .collect(),
            source: layer.source_layer.clone(),
            mask: layer.mask_layer.clone(),
            mask_by: layer.mask_by,
            route_only: layer.route_only,
            opacity: play.level(vj, layer),
            blend: layer.blend,
            mixer: layer.mixer.clone(),
            group: layer.group.clone(),
            transform: layer.transform,
            effects: xhape_project::vj_effects::active_effects(&layer.effects)
                .filter(|_| layer.effects_wet > 0.0)
                .cloned()
                .collect(),
            effects_wet: layer.effects_wet,
        })
        .collect()
}

/// The mixer graph `mixer` names, when it is in `library`: what mixes a picture or a group in
/// place of its blend. Without the graph, the blend draws.
fn mixer_source<'a>(
    library: Option<&'a xhape_project::graph::Library>,
    mixer: Option<&'a xhape_project::vj::LayerMixer>,
    progress: f32,
) -> Option<xhape_render::MixerSource<'a>> {
    let mixer = mixer?;
    Some(xhape_render::MixerSource {
        patch: library?.mixer(&mixer.patch)?,
        values: &mixer.values,
        progress,
    })
}

pub(super) fn masks_of(masks: &[xhape_project::mapping::Mask]) -> Vec<Mask> {
    masks
        .iter()
        .filter(|mask| !mask.hidden)
        .map(|mask| Mask {
            points: mask.outline().iter().map(|p| [p.x, p.y]).collect(),
            invert: mask.invert,
        })
        .collect()
}

/// The triangles of the shapes last drawn, which take long to make for one that bends the picture: any edit of the
/// project asks for the quads again, and few of them change a shape.
#[derive(Default)]
pub(super) struct Cuts(Vec<(SliceShape, Arc<[ShapeVertex]>)>);

impl Cuts {
    fn of(&mut self, shape: &SliceShape) -> Arc<[ShapeVertex]> {
        if let Some((_, triangles)) = self.0.iter().find(|(known, _)| known == shape) {
            return Arc::clone(triangles);
        }
        let triangles: Arc<[ShapeVertex]> = shape.triangles().into();
        self.0.push((shape.clone(), Arc::clone(&triangles)));
        triangles
    }

    /// Forgets the shapes no slice of `slices` has any more.
    pub(super) fn keep<'a>(&mut self, slices: impl Iterator<Item = &'a Slice> + Clone) {
        self.0.retain(|(known, _)| {
            slices
                .clone()
                .any(|slice| slice.shape.as_ref() == Some(known))
        });
    }
}

pub(super) fn quad_of(
    slice: &Slice,
    vj: Option<&xhape_project::vj::Vj>,
    aspect: f32,
    cuts: &mut Cuts,
) -> Quad {
    let r = &slice.input;
    Quad {
        source: source_route(vj, &slice.source),
        input: [r.x, r.y, r.width, r.height],
        rotation: slice.rotation,
        aspect,
        corners: slice.corners.map(|p| [p.x, p.y]),
        mesh: slice.mesh.clone(),
        shape: slice.shape.as_ref().map(|shape| cuts.of(shape)),
        soft: [
            slice.soft_edge.left,
            slice.soft_edge.right,
            slice.soft_edge.top,
            slice.soft_edge.bottom,
        ],
        gamma: slice.soft_edge.gamma,
    }
}

/// How the groups and the layers mixing a transition are drawn `now`.
pub(super) fn looks_of(
    play: &xhape_video::GridPlay,
    vj: &xhape_project::vj::Vj,
    now: xhape_project::playhead::Tick,
) -> Vec<xhape_video::GroupLook> {
    let mut looks = play.group_looks(vj);
    looks.extend(play.transition_looks(vj, now));
    looks
}

/// The slices an outline generator draws: the visible ones of the enabled screens.
pub(crate) fn outlines(session: &SharedSession) -> Vec<xhape_project::mapping::OutlineInput> {
    let screens = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .video_screens();
    xhape_project::mapping::outline_inputs(&screens)
}

/// The composition: the size the clips are sized into, the slices cut and the card drawn.
pub(crate) fn composition_size(session: &SharedSession, probes: &VideoProbes) -> (u32, u32) {
    probes
        .picture_size(session)
        .filter(|&(w, h)| {
            let sides = xhape_project::mapping::COMPOSITION_SIDES;
            sides.contains(&w) && sides.contains(&h)
        })
        .unwrap_or(CARD_SIZE)
}

/// The groups `group` is in according to `looks`, the outermost first; a group that has no look ends them.
fn path_of<'a>(looks: &'a [xhape_video::GroupLook], group: Option<&str>) -> Vec<&'a str> {
    let look = |id: &str| looks.iter().find(|look| look.id == id);
    let mut path: Vec<&str> =
        std::iter::successors(group.and_then(look), |inner| look(inner.parent.as_deref()?))
            .take(looks.len())
            .map(|look| look.id.as_str())
            .collect();
    path.reverse();
    path
}

/// The part of `looks` the group `id` is drawn alone with: it, and the groups inside it, as if it were in none.
pub(super) fn looks_within(looks: &mut Vec<xhape_video::GroupLook>, id: &str) {
    let inside: Vec<bool> = looks
        .iter()
        .map(|look| path_of(looks, Some(&look.id)).contains(&id))
        .collect();
    let mut inside = inside.into_iter();
    looks.retain(|_| inside.next().unwrap_or(false));
    for look in looks.iter_mut().filter(|look| look.id == id) {
        look.parent = None;
    }
}

/// Whether `group` is `outer` or inside it, as `looks` tell.
pub(super) fn is_within(
    looks: &[xhape_video::GroupLook],
    group: Option<&str>,
    outer: &str,
) -> bool {
    group == Some(outer) || path_of(looks, group).contains(&outer)
}

/// The pictures of neighbouring layers of one group, the bottom first, and the groups they are in from the outermost.
struct Leaf<'a> {
    path: Vec<&'a str>,
    pictures: Vec<Picture<'a>>,
}

/// Mixes the groups that are inside others: each into a route of its own, which is then a picture of the group it is in.
struct Nest<'a> {
    looks: &'a [xhape_video::GroupLook],
    library: Option<&'a xhape_project::graph::Library>,
    composition: (u32, u32),
    time: xhape_render::Time,
    /// The groups whose picture a slice cuts.
    cut: Vec<&'a str>,
    /// The routes, each after those it is made from.
    routes: Vec<xhape_render::Item<'a>>,
}

impl<'a> Nest<'a> {
    /// The pictures, the bottom first, that `leaves` (topmost first) make in the group of level `depth` they share.
    fn mix(&mut self, leaves: Vec<Leaf<'a>>, depth: usize) -> Vec<Picture<'a>> {
        let mut out: Vec<Vec<Picture<'a>>> = Vec::new();
        let mut leaves = leaves.into_iter().peekable();
        while let Some(leaf) = leaves.next() {
            let Some(id) = leaf.path.get(depth).copied() else {
                out.push(leaf.pictures);
                continue;
            };
            let mut inside = vec![leaf];
            while let Some(next) = leaves.next_if(|next| next.path.get(depth) == Some(&id)) {
                inside.push(next);
            }
            let pictures = self.mix(inside, depth + 1);
            let look = self.looks.iter().find(|look| look.id == id);
            if let Some(look) = look.filter(|_| !pictures.is_empty()) {
                out.push(vec![self.route(look, pictures)]);
            }
        }
        out.into_iter().rev().flatten().collect()
    }

    /// Draws a group of `pictures` into its route; the answer is the picture that puts it in the group around it.
    fn route(
        &mut self,
        look: &'a xhape_video::GroupLook,
        pictures: Vec<Picture<'a>>,
    ) -> Picture<'a> {
        let route = |index, pictures| xhape_render::Item::Route {
            index,
            pictures,
            mask: None,
            opacity: 1.0,
            transition: None,
        };
        let index = 2 * xhape_render::MAX_LAYERS + look.at;
        self.routes.push(route(index, pictures));
        let effects = xhape_render::Effects::new(&look.effects, self.time);
        let graph_effects = stack_effects(&look.effects, self.library, self.time, look.effects_wet);
        let drawn = |index| routed(index, self.composition);
        // A stack of effects runs on a route with one picture, and a slice cuts the group alone, as it is drawn but over
        // nothing: both are a second route.
        let alone = graph_effects.is_some() || self.cut.contains(&look.id.as_str());
        let picture = Picture {
            opacity: look.opacity,
            effects,
            graph_effects,
            ..drawn(index)
        };
        let picture = if alone {
            let kept = xhape_render::MAX_LAYERS + look.at;
            self.routes.push(route(kept, vec![picture]));
            drawn(kept)
        } else {
            picture
        };
        Picture {
            blend: blend(look.blend),
            mixer: mixer_source(self.library, look.mixer.as_ref(), 1.0),
            ..picture
        }
    }
}

fn mask_by(by: xhape_project::vj::MaskBy) -> xhape_render::MaskBy {
    match by {
        xhape_project::vj::MaskBy::Luminance => xhape_render::MaskBy::Luminance,
        xhape_project::vj::MaskBy::Shape => xhape_render::MaskBy::Alpha,
    }
}

/// The picture the route `index` keeps, over the whole composition.
fn routed<'a>(index: usize, composition: (u32, u32)) -> Picture<'a> {
    Picture {
        id: 0,
        width: composition.0,
        height: composition.1,
        pixels: Pixels::Routed(index),
        graph: None,
        graph_effects: None,
        projection: None,
        place: [0.0, 0.0, 1.0, 1.0],
        opacity: 1.0,
        blend: xhape_render::Blend::Alpha,
        mixer: None,
        effects: Default::default(),
        nearest: false,
    }
}

/// What to draw of `shown` (topmost first) in a composition of `composition` pixels, the bottom
/// first: from the top down to the first picture that hides everything under it. The pictures of
/// a group are drawn as one item, with the group's look in `looks`; a group that has none (it is
/// bypassed or left out by the solos) shows nothing. The groups inside others are drawn into routes first.
pub(crate) fn items<'a>(
    shown: &'a [xhape_video::Shown],
    media: &'a [Vec<GraphMedia<'a>>],
    looks: &'a [xhape_video::GroupLook],
    library: Option<&'a xhape_project::graph::Library>,
    composition: (u32, u32),
    time: xhape_render::Time,
    keep_underlay: bool,
) -> Vec<xhape_render::Item<'a>> {
    use xhape_render::{Group, Item};
    let mut items = Vec::new();
    let mut first = 0;
    let mut nest = Nest {
        looks,
        library,
        composition,
        time,
        cut: Vec::new(),
        routes: Vec::new(),
    };
    let top = |shown: &xhape_video::Shown| {
        path_of(looks, shown.layer.group.as_deref())
            .first()
            .copied()
    };
    for run in shown.chunk_by(|a, b| match (top(a), top(b)) {
        (None, None) => a.layer.group == b.layer.group,
        (a, b) => a == b,
    }) {
        let look = top(&run[0]).and_then(|id| looks.iter().find(|look| look.id == id));
        // A transition mixes the two pictures, so the one arriving does not hide the other.
        let keep = (keep_underlay && run[0].layer.group.is_none())
            || look.is_some_and(|look| look.transition.is_some());
        let mut leaves = Vec::new();
        let mut hides = false;
        for same in run.chunk_by(|a, b| a.layer.group == b.layer.group) {
            let path = path_of(looks, same[0].layer.group.as_deref());
            let (pictures, covers) = run_pictures(
                same,
                media.get(first..).unwrap_or_default(),
                composition,
                library,
                time.beats,
                keep,
            );
            first += same.len();
            // A picture deeper in is under its group's opacity, blend and effects, so it does not say.
            hides |= covers && path.len() < 2;
            leaves.push(Leaf { path, pictures });
        }
        let inner = nest.mix(leaves, 1);
        match &run[0].layer.group {
            None => items.extend(inner.into_iter().rev().map(Item::Picture)),
            Some(_) => {
                let Some(look) = look else {
                    continue;
                };
                if inner.is_empty() {
                    continue;
                }
                let effects = xhape_render::Effects::new(&look.effects, time);
                let graph_effects = stack_effects(&look.effects, library, time, look.effects_wet);
                let mixer = mixer_source(library, look.mixer.as_ref(), 1.0);
                let transition = look
                    .transition
                    .as_ref()
                    .and_then(|mix| mixer_source(library, Some(&mix.mixer), mix.progress));
                hides &= graph_effects.is_none()
                    && mixer.is_none()
                    && look.blend == xhape_project::vj::Blend::Alpha
                    && look.opacity >= 1.0
                    && effects.is_identity();
                items.push(Item::Group(Group {
                    route: None,
                    pictures: inner,
                    graph_effects,
                    opacity: look.opacity,
                    blend: blend(look.blend),
                    mixer,
                    transition,
                    effects,
                }));
            }
        }
        if hides && !keep_underlay {
            break;
        }
    }
    items.reverse();
    nest.routes.extend(items);
    nest.routes
}

/// Draw the referenced layers in dependency order, then mix their pictures in grid order.
#[allow(clippy::too_many_arguments)]
pub(crate) fn routed_items<'a>(
    shown: &'a [xhape_video::Shown],
    media: &'a [Vec<GraphMedia<'a>>],
    looks: &'a [xhape_video::GroupLook],
    routes: &'a [RouteLook],
    library: Option<&'a xhape_project::graph::Library>,
    composition: (u32, u32),
    (time, keep_underlay): (xhape_render::Time, bool),
    scope: Option<&Scope>,
) -> Vec<xhape_render::Item<'a>> {
    use xhape_render::{Group, Item};
    if routes.is_empty() {
        return items(
            shown,
            media,
            looks,
            library,
            composition,
            time,
            keep_underlay,
        );
    }
    let route_index = |id: &str| routes.iter().position(|route| route.id == id);
    let mut inputs = vec![None; routes.len()];
    let mut outputs = Vec::new();
    let bare = |index| routed(index, composition);
    let mut by_track = std::collections::HashMap::new();
    let mut at = 0;
    for run in shown.chunk_by(|a, b| a.layer.track == b.layer.track) {
        by_track.insert(
            run[0].layer.track.as_str(),
            (run, media.get(at..).unwrap_or_default()),
        );
        at += run.len();
    }
    let run_pictures_for = |id: &str| {
        by_track
            .get(id)
            .map(|(shown, media)| {
                run_pictures(shown, media, composition, library, time.beats, true).0
            })
            .unwrap_or_default()
    };
    for (index, route) in routes.iter().enumerate() {
        let source = route.source.as_deref().and_then(route_index);
        let mask = route.mask.as_deref().and_then(route_index);
        let needed = source.is_some()
            || mask.is_some()
            || route.sliced
            || routes.iter().any(|other| {
                other.source.as_deref() == Some(&route.id)
                    || other.mask.as_deref() == Some(&route.id)
            });
        if !needed {
            continue;
        }
        let transition = by_track
            .get(route.id.as_str())
            .filter(|_| source.is_none())
            .and_then(|(shown, _)| shown[0].layer.group.as_deref())
            .filter(|id| route.group.as_deref() != Some(*id))
            .and_then(|id| looks.iter().find(|look| look.id == id));
        let mut pictures = Vec::new();
        if route.opacity > 0.0 {
            if let Some(source) = source {
                if let Some(projection) = xhape_render::Projection::new(
                    [0.0, 0.0, 1.0, 1.0],
                    Default::default(),
                    route.transform,
                    [0.0; 4],
                    composition,
                ) {
                    pictures.push(Picture {
                        projection: Some(projection),
                        opacity: route.opacity,
                        effects: xhape_render::Effects::new(&route.effects, time),
                        graph_effects: stack_effects(
                            &route.effects,
                            library,
                            time,
                            route.effects_wet,
                        ),
                        ..bare(source)
                    });
                }
            } else {
                pictures = run_pictures_for(&route.id);
                for (i, picture) in pictures.iter_mut().enumerate() {
                    picture.mixer = None;
                    if transition.is_none() || i == 0 {
                        picture.blend = xhape_render::Blend::Alpha;
                    }
                }
            }
        }
        let opacity = transition.map_or(1.0, |look| look.opacity);
        let transition = transition
            .and_then(|look| look.transition.as_ref())
            .and_then(|mix| mixer_source(library, Some(&mix.mixer), mix.progress));
        inputs[index] = Some((
            [source, mask],
            Item::Route {
                index,
                pictures,
                mask: mask.map(|mask| (mask, mask_by(route.mask_by))),
                opacity,
                transition,
            },
        ));
    }
    let captured = inputs.iter().map(Option::is_some).collect::<Vec<_>>();
    // At most the grid's layer count, and a valid project never has a cycle.
    let mut completed = vec![false; routes.len()];
    while let Some(index) = inputs.iter().position(|entry| {
        entry.as_ref().is_some_and(|(dependencies, _)| {
            dependencies.iter().flatten().all(|index| completed[*index])
        })
    }) {
        if let Some((_, item)) = inputs[index].take() {
            outputs.push(item);
            completed[index] = true;
        }
    }
    let mut shown_items = Vec::new();
    let mut nest = Nest {
        looks,
        library,
        composition,
        time,
        cut: routes
            .iter()
            .flat_map(|route| route.cut_groups.iter().map(String::as_str))
            .collect(),
        routes: Vec::new(),
    };
    let top = |route: &RouteLook| path_of(looks, route.group.as_deref()).first().copied();
    for run in routes.chunk_by(|a, b| match (top(a), top(b)) {
        (None, None) => a.group == b.group,
        (a, b) => a == b,
    }) {
        let mut grouped = Vec::new();
        for route in run {
            let selected = match scope {
                Some(Scope::Layer(id)) => &route.id == id,
                Some(Scope::Group(id)) => is_within(looks, route.group.as_deref(), id),
                None => true,
            };
            if !selected
                || (route.route_only && !matches!(scope, Some(Scope::Layer(_))))
                || route.opacity <= 0.0
            {
                continue;
            }
            let Some(index) = route_index(&route.id) else {
                continue;
            };
            let isolated = matches!(scope, Some(Scope::Layer(_)));
            let pictures = if captured[index] {
                vec![Picture {
                    blend: if isolated {
                        xhape_render::Blend::Alpha
                    } else {
                        blend(route.blend)
                    },
                    mixer: if isolated {
                        None
                    } else {
                        mixer_source(library, route.mixer.as_ref(), 1.0)
                    },
                    ..bare(index)
                }]
            } else if route.group.is_none() && !isolated {
                if let Some((shown, media)) = by_track.get(route.id.as_str()) {
                    let mut layer = items(shown, media, looks, library, composition, time, true);
                    layer.reverse();
                    shown_items.extend(layer);
                }
                continue;
            } else {
                run_pictures_for(&route.id)
            };
            if route.group.is_some() && !isolated {
                grouped.push(Leaf {
                    path: path_of(looks, route.group.as_deref()),
                    pictures,
                });
            } else {
                shown_items.extend(pictures.into_iter().rev().map(Item::Picture));
            }
        }
        let pictures = nest.mix(grouped, 1);
        if !pictures.is_empty()
            && let Some(look) = top(&run[0]).and_then(|id| looks.iter().find(|look| look.id == id))
        {
            shown_items.push(Item::Group(Group {
                route: nest
                    .cut
                    .contains(&look.id.as_str())
                    .then_some(xhape_render::MAX_LAYERS + look.at),
                pictures,
                graph_effects: stack_effects(&look.effects, library, time, look.effects_wet),
                opacity: look.opacity,
                blend: blend(look.blend),
                mixer: mixer_source(library, look.mixer.as_ref(), 1.0),
                transition: None,
                effects: xhape_render::Effects::new(&look.effects, time),
            }));
        }
    }
    if shown_items.is_empty() {
        return shown_items;
    }
    outputs.extend(nest.routes);
    outputs.extend(shown_items.into_iter().rev());
    outputs
}

/// The pictures of `shown` (topmost first) without groups, the bottom first.
#[cfg(test)]
pub(super) fn pictures(
    shown: &[xhape_video::Shown],
    composition: (u32, u32),
    beats: f64,
) -> Vec<Picture<'_>> {
    run_pictures(shown, &[], composition, None, beats, false).0
}

/// The pictures of the media nodes of each of `shown`'s graphs, which [`items`] draws them with:
/// built first, because the pictures borrow them.
pub(crate) fn graph_media(shown: &[xhape_video::Shown]) -> Vec<Vec<GraphMedia<'_>>> {
    shown
        .iter()
        .map(|shown| media_pictures(&shown.layer.clip, &shown.media))
        .collect()
}

/// The pictures of `media`, the media nodes of the graph clip `clip`.
pub(crate) fn media_pictures<'a>(
    clip: &str,
    media: &'a [xhape_video::ShownMedia],
) -> Vec<GraphMedia<'a>> {
    media
        .iter()
        .filter_map(|media| {
            let frame = media.frame.as_ref()?;
            let mut hash = DefaultHasher::new();
            (clip, &media.node, frame.index).hash(&mut hash);
            Some(GraphMedia {
                node: &media.node,
                id: hash.finish(),
                width: frame.width,
                height: frame.height,
                pixels: frame_pixels(frame),
            })
        })
        .collect()
}

fn frame_pixels(frame: &xhape_video::Frame) -> Pixels<'_> {
    if let Some(shared) = &frame.shared {
        return Pixels::Shared(shared);
    }
    match &frame.drawing {
        Some(Drawing::Strokes(strokes)) => return Pixels::Strokes(strokes),
        Some(Drawing::Letters(letters)) => return Pixels::Letters(letters),
        Some(Drawing::Shapes(shapes)) => return Pixels::Shapes(shapes),
        Some(Drawing::People(people)) => return Pixels::People(people),
        None => {}
    }
    match &frame.texture {
        Some((xhape_video::Texture::Bc1, blocks)) => Pixels::Bc1(blocks),
        Some((xhape_video::Texture::Bc3, blocks)) => Pixels::Bc3(blocks),
        Some((xhape_video::Texture::Bc7, blocks)) => Pixels::Bc7(blocks),
        Some((xhape_video::Texture::Ycocg, blocks)) => Pixels::Ycocg(blocks),
        Some((xhape_video::Texture::YcocgAlpha, blocks)) => Pixels::YcocgAlpha(blocks),
        Some((xhape_video::Texture::Yuv(format), planes)) => Pixels::Yuv(planes, *format),
        None => Pixels::Rgba(&frame.rgba),
    }
}

fn run_pictures<'a>(
    shown: &'a [xhape_video::Shown],
    media: &'a [Vec<GraphMedia<'a>>],
    composition: (u32, u32),
    library: Option<&'a xhape_project::graph::Library>,
    beats: f64,
    keep_underlay: bool,
) -> (Vec<Picture<'a>>, bool) {
    let mut pictures = Vec::new();
    let mut hides = false;
    static NO_VALUES: std::collections::BTreeMap<String, f32> = std::collections::BTreeMap::new();
    for (at, shown) in shown.iter().enumerate() {
        let layer = &shown.layer;
        let graph = shown.graph.as_ref().map(|patch| xhape_render::GraphSource {
            media: media.get(at).map_or(&[], Vec::as_slice),
            patch,
            values: match &layer.generator {
                Some(xhape_project::generator::Generator::Graph { values, .. }) => values,
                _ => &NO_VALUES,
            },
            time: xhape_render::Time {
                seconds: layer.frame as f64 / 1000.0,
                beats,
            },
        });
        let (index, width, height, pixels, alpha) = match (&shown.frame, graph) {
            (Some(frame), _) => (
                frame.index,
                frame.width,
                frame.height,
                frame_pixels(frame),
                frame.alpha,
            ),
            (None, Some(_)) => (0, composition.0, composition.1, Pixels::Rgba(&[]), true),
            (None, None) => continue,
        };
        let mut hash = DefaultHasher::new();
        (&layer.clip, index).hash(&mut hash);
        let fit = xhape_render::placement(sizing(layer.fit), (width, height), composition);
        let clip = layer.clip_transform;
        let simple = clip.scale_x == 1.0
            && clip.scale_y == 1.0
            && clip.rotation == 0.0
            && clip.anchor == [0.0; 2]
            && layer.layer_transform == Default::default()
            && layer.crop == [0.0; 4];
        let (place, projection) = if simple {
            if clip.scale == 0.0 {
                continue;
            }
            (
                xhape_render::transformed(fit, clip.scale, clip.position),
                None,
            )
        } else {
            let Some(projection) = xhape_render::Projection::new(
                fit,
                clip,
                layer.layer_transform,
                layer.crop,
                composition,
            ) else {
                continue;
            };
            (fit, Some(projection))
        };
        let time = xhape_render::Time {
            seconds: layer.elapsed.as_secs_f64(),
            beats,
        };
        let effects = xhape_render::Effects::new(&layer.effects, time);
        let graph_effects =
            xhape_render::GraphEffects::with_mix(&layer.effects, library, time, layer.effect_mix);
        let mixer = mixer_source(library, layer.mixer.as_ref(), 1.0);
        pictures.push(Picture {
            id: hash.finish(),
            width,
            height,
            pixels,
            graph,
            graph_effects,
            projection,
            place,
            opacity: layer.opacity,
            blend: blend(layer.blend),
            mixer,
            effects,
            nearest: false,
        });
        let alpha_blend = layer.blend == xhape_project::vj::Blend::Alpha;
        // Effects can leave parts of the picture clear (a zoom out, a blur's soft edge), so a
        // picture with any hides nothing below it.
        if !keep_underlay
            && alpha_blend
            && mixer.is_none()
            && layer.opacity >= 1.0
            && !alpha
            && projection.map_or_else(
                || covers(place),
                xhape_render::Projection::covers_composition,
            )
            && effects.is_identity()
            && graph_effects.is_none()
        {
            hides = true;
            break;
        }
    }
    pictures.reverse();
    (pictures, hides)
}

/// What the composition's effects of `vj` come to at `clock`, `dt` seconds after the last frame;
/// none while they are bypassed.
pub(super) fn composition_post(
    vj: &xhape_project::vj::Vj,
    clock: xhape_project::vj_modulation::Clock,
    dt: f32,
) -> xhape_render::Post {
    if vj.composition_bypass {
        return xhape_render::Post::default();
    }
    let time = xhape_render::Time {
        seconds: clock.seconds,
        beats: clock.beats,
    };
    xhape_render::Post::new(&vj.composition_effects, time, dt)
        .with_effect_graphs(&vj.composition_effects, &vj.graphs, time)
        .with_wet(vj.composition_effects_wet)
}

fn stack_effects<'a>(
    effects: &'a [xhape_project::vj::Effect],
    library: Option<&'a xhape_project::graph::Library>,
    time: xhape_render::Time,
    wet: f32,
) -> Option<xhape_render::GraphEffects<'a>> {
    let mix = (wet > 0.0 && wet < 1.0).then_some((effects.len(), [wet, 1.0]));
    xhape_render::GraphEffects::with_mix(effects, library, time, mix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::mapping::{Point, ShapePoint};

    #[test]
    fn a_shape_should_be_cut_again_only_when_it_changes() {
        let shape = |x| SliceShape {
            points: [(0.0, 0.0), (x, 0.0), (1.0, 1.0)]
                .map(|(x, y)| ShapePoint {
                    input: Point { x, y },
                    output: Point { x, y },
                    curved: false,
                })
                .to_vec(),
            added: Vec::new(),
        };
        let mut cuts = Cuts::default();
        let first = cuts.of(&shape(1.0));
        assert!(Arc::ptr_eq(&first, &cuts.of(&shape(1.0))));
        assert!(!Arc::ptr_eq(&first, &cuts.of(&shape(0.5))));
        cuts.keep(std::iter::empty());
        assert!(!Arc::ptr_eq(&first, &cuts.of(&shape(1.0))));
    }
}
