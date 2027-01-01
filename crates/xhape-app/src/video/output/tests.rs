use super::menu::display_at;
use super::*;

#[test]
fn monitor_cache_is_invalidated_on_both_blackout_transitions() {
    let mut frames = MonitorFrames::default();
    for blackout in [true, false] {
        frames
            .pictures
            .insert(String::new(), (Instant::now(), 1, vec![1]));
        frames.sync_blackout(!blackout);
        assert_eq!(frames.pictures.len(), 1, "unchanged state keeps the cache");
        frames.sync_blackout(blackout);
        assert!(frames.pictures.is_empty());
    }
}

#[test]
fn a_picture_is_shared_only_while_young_and_of_the_same_revision() {
    assert!(picture_is_fresh(FRESH / 2, 3, 3));
    assert!(!picture_is_fresh(FRESH * 2, 3, 3));
    assert!(!picture_is_fresh(FRESH / 2, 3, 4));
}

fn display(id: &str) -> Display {
    Display {
        id: id.into(),
        width: 1920,
        height: 1080,
        main: false,
    }
}

#[test]
fn display_at_should_count_from_one_in_the_order_of_the_system() {
    let list = [display("a"), display("b")];
    assert_eq!(display_at(&list, 1).map(|d| d.id.as_str()), Some("a"));
    assert_eq!(display_at(&list, 2).map(|d| d.id.as_str()), Some("b"));
    assert!(display_at(&list, 0).is_none());
    assert!(display_at(&list, 3).is_none());
}

#[test]
fn controls_should_start_off_and_flip_one_flag_at_a_time() {
    let controls = Controls::default();
    assert!(!controls.disabled.load(Ordering::Relaxed));
    assert!(!controls.card.load(Ordering::Relaxed));
    assert!(!controls.disabled.fetch_xor(true, Ordering::Relaxed));
    assert!(controls.disabled.load(Ordering::Relaxed));
    assert!(!controls.card.load(Ordering::Relaxed));
}

#[test]
fn card_caption_should_name_the_screen_and_the_window_size() {
    assert_eq!(card_caption("Main", 1920, 1080), "Main  1920 x 1080");
}
use xhape_project::playhead::Tick;
use xhape_project::vj::{Blend, Clip, Layer, Playback, Side, Trigger, Vj};
use xhape_project::{VideoFit, vj::Direction};
use xhape_render::Item;
use xhape_video::{GridPlay, Rate, Shown};

fn clip(id: &str) -> Clip {
    Clip {
        id: id.into(),
        column: Some("c1".into()),
        slot: None,
        asset: "v1".into(),
        audio_removed: false,
        keep_pitch: false,
        ignore_column: false,
        transition: None,
        timecode: None,
        thumbnail: None,
        generator: None,
        name: None,
        playback: Playback::Loop,
        trigger: Trigger::Normal,
        speed: 1.0,
        duration: xhape_project::vj::DEFAULT_DURATION,
        direction: Direction::default(),
        tempo: Default::default(),
        region: Default::default(),
        cues: Default::default(),
        fit: Some(VideoFit::Fill),
        transform: xhape_project::vj::Transform {
            scale: 0.5,
            position: [0.1, 0.0],
            ..Default::default()
        },
        crop: [0.0; 4],
        effects: Vec::new(),
        effects_wet: 1.0,
        modulation: Default::default(),
        dashboard: Vec::new(),
    }
}

fn layer(id: &str, clips: Vec<Clip>) -> Layer {
    Layer {
        id: id.into(),
        name: None,
        global: false,
        master: 0.4,
        opacity: 0.3,
        volume: 1.0,
        blend: Blend::Add,
        mixer: None,
        source_layer: None,
        mask_layer: None,
        mask_by: Default::default(),
        route_only: false,
        fit: VideoFit::Fit,
        transition: 2.0,
        transition_effect: Default::default(),
        transition_mixer: None,
        transition_values: Default::default(),
        transition_random: false,
        autopilot: Default::default(),
        crossfade: Some(Side::A),
        bypass: true,
        solo: false,
        collapsed: false,
        group: None,
        color: None,
        transform: Default::default(),
        effects: Vec::new(),
        effects_wet: 1.0,
        modulation: Default::default(),
        dashboard: Vec::new(),
        clips,
    }
}

fn grid() -> Vj {
    Vj {
        layers: vec![
            layer("l1", vec![clip("a"), clip("b")]),
            layer("l2", vec![clip("c")]),
        ],
        ..Default::default()
    }
}

fn shown(vj: &Vj, play: &GridPlay, tick: Tick) -> Vec<Shown> {
    let probe = |_: &str| Some((Rate::new(25, 1), 100));
    play.layers(vj, tick, &probe)
        .into_iter()
        .map(|layer| Shown {
            graph: None,
            media: Vec::new(),
            frame: Some(Arc::new(xhape_video::Frame {
                texture: None,
                shared: None,
                strokes: None,
                index: layer.frame,
                width: 1920,
                height: 800,
                rgba: Arc::default(),
                alpha: false,
            })),
            layer,
        })
        .collect()
}

#[test]
fn preview_grid_should_keep_only_the_clip_at_full_strength() {
    let vj = preview_grid(&grid(), "a").unwrap();
    assert_eq!(vj.layers.len(), 1);
    assert_eq!(vj.layers[0].clips.len(), 1);
    assert!(!vj.layers[0].bypass && vj.layers[0].crossfade.is_none());
    assert!(preview_grid(&grid(), "nope").is_none());
}

#[test]
fn a_route_only_layer_feeds_an_empty_layer_below_it() {
    let mut vj = grid();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
        layer.transition = 0.0;
        layer.blend = Blend::Alpha;
    }
    vj.layers[0].source_layer = Some("l2".into());
    vj.layers[1].route_only = true;
    let tick = Tick::default();
    let mut play = GridPlay::default();
    play.launch(&vj, "c", tick);
    let shown = shown(&vj, &play, tick);
    let looks = looks_of(&play, &vj, tick);
    let routes = route_looks(&play, &vj);
    let drawn = routed_items(
        &shown,
        &[],
        &looks,
        &routes,
        None,
        (1920, 1080),
        (Default::default(), false),
        None,
    );
    let [
        Item::Route { index: 0, .. },
        Item::Route {
            index: 1, pictures, ..
        },
        Item::Picture(result),
    ] = &drawn[..]
    else {
        panic!("one source, one router and only the router composited");
    };
    assert!(matches!(
        pictures[0].pixels,
        xhape_render::Pixels::Routed(0)
    ));
    assert!(matches!(result.pixels, xhape_render::Pixels::Routed(1)));
}

#[test]
fn a_layer_cut_by_a_slice_is_drawn_into_its_own_route() {
    let mut vj = grid();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
        layer.transition = 0.0;
        layer.blend = Blend::Alpha;
    }
    let tick = Tick::default();
    let mut play = GridPlay::default();
    play.launch(&vj, "c", tick);
    let shown = shown(&vj, &play, tick);
    let looks = looks_of(&play, &vj, tick);
    // Nothing is cut by a slice: the plain path, with no routes.
    assert!(route_looks(&play, &vj).is_empty());
    let slices = xhape_project::mapping::SliceSources {
        layers: vec!["l2".into()],
        groups: Vec::new(),
    };
    let routes = route_looks_for(&play, &vj, &slices);
    assert_eq!(routes.len(), vj.layers.len());
    let drawn = routed_items(
        &shown,
        &[],
        &looks,
        &routes,
        None,
        (1920, 1080),
        (Default::default(), false),
        None,
    );
    let at = layer_route(&vj, "l2").unwrap();
    assert!(
        drawn
            .iter()
            .any(|item| matches!(item, Item::Route { index, .. } if *index == at)),
        "the layer a slice cuts has a route"
    );
    // The slice's quad reads that route; a layer that is gone, or the composition, reads none.
    use xhape_project::mapping::SliceSource;
    assert_eq!(
        source_route(Some(&vj), &SliceSource::Layer("l2".into())),
        Some(at)
    );
    assert_eq!(
        source_route(Some(&vj), &SliceSource::Layer("gone".into())),
        None
    );
    assert_eq!(source_route(Some(&vj), &SliceSource::Composition), None);
    assert_eq!(source_route(None, &SliceSource::Layer("l2".into())), None);
}

#[test]
fn a_routed_transition_draws_the_arriving_clip_over_the_leaving_clip() {
    let mut vj = grid();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
    }
    vj.layers[0].route_only = true;
    vj.layers[0].transition_effect = Blend::Add;
    vj.layers[0].clips[1].transform.position[0] = 0.3;
    vj.layers[1].source_layer = Some("l1".into());
    let tick = |seconds| Tick {
        time: Duration::from_secs(seconds),
        beats: 0.0,
    };
    let mut play = GridPlay::default();
    play.launch(&vj, "a", tick(0));
    play.launch(&vj, "b", tick(5));
    let shown = shown(&vj, &play, tick(6));
    let looks = looks_of(&play, &vj, tick(6));
    let routes = route_looks(&play, &vj);
    let drawn = routed_items(
        &shown,
        &[],
        &looks,
        &routes,
        None,
        (1920, 1080),
        (Default::default(), false),
        None,
    );
    let Some(Item::Route {
        index: 1, pictures, ..
    }) = drawn.first()
    else {
        panic!("the source layer is evaluated before the router");
    };
    let [leaving, arriving] = &pictures[..] else {
        panic!("the source has both pictures during its transition");
    };
    assert!(leaving.place[0] < arriving.place[0]);
    assert_eq!(leaving.blend, xhape_render::Blend::Alpha);
    assert_eq!(arriving.blend, xhape_render::Blend::Add);
}

#[test]
fn preview_should_place_a_clip_as_the_output_does() {
    let size = (1920, 1080);
    let tick = Tick::default();
    let mut source = grid();
    source.layers[0].transform.scale_x = 1.5;
    source.layers[0].clips[0].transform.rotation = 90.0;
    source.layers[0].clips[0].crop[0] = 0.25;
    let mut on_air = source.clone();
    on_air.layers[0] = Layer {
        bypass: false,
        crossfade: None,
        opacity: 1.0,
        master: 1.0,
        transition: 0.0,
        blend: Blend::Alpha,
        ..on_air.layers[0].clone()
    };
    let mut play = GridPlay::default();
    play.launch(&on_air, "a", tick);
    let output = shown(&on_air, &play, tick);

    let cut = preview_grid(&source, "a").unwrap();
    let mut preview_play = GridPlay::default();
    preview_play.launch(&cut, "a", tick);
    let preview = shown(&cut, &preview_play, tick);

    assert_eq!(preview.len(), 1, "a bypassed layer still previews");
    let (p, o) = (
        &pictures(&preview, size, 0.0)[0],
        &pictures(&output, size, 0.0)[0],
    );
    assert_eq!(p.place, o.place);
    assert!(o.projection.is_some());
    assert_eq!(p.projection, o.projection);
    assert_eq!(p.opacity, 1.0);
}

#[test]
fn preview_should_start_at_the_clip_start_and_again_when_launched_again() {
    let cut = preview_grid(&grid(), "a").unwrap();
    let mut play = GridPlay::default();
    let later = Tick {
        time: Duration::from_secs(1),
        beats: 2.0,
    };
    play.launch(&cut, "a", Tick::default());
    assert!(shown(&cut, &play, later)[0].layer.frame > 0, "it plays");
    play.launch(&cut, "a", later);
    assert_eq!(shown(&cut, &play, later)[0].layer.frame, 0, "it restarts");
}

#[test]
fn items_should_mix_a_layer_and_a_transition_with_their_graphs_and_keep_what_is_below() {
    use xhape_project::vj::LayerMixer;
    let tick = Tick::default();
    let mut vj = grid();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
        layer.blend = Blend::Alpha;
    }
    vj.layers[0].transition = 2.0;
    vj.layers[0].transition_mixer = Some("builtin/wipe".into());
    vj.layers[0].transition_values = [("mask.a".to_owned(), 90.0)].into();
    let mut play = GridPlay::default();
    play.launch(&vj, "a", tick);
    play.launch(&vj, "c", tick);
    let later = Tick {
        time: Duration::from_secs(5),
        beats: 0.0,
    };
    play.launch(&vj, "b", later);
    let during = Tick {
        time: Duration::from_secs(6),
        beats: 0.0,
    };
    let library = xhape_project::graph::Library::default();
    let (media, composition) = (Vec::new(), (1920, 1080));
    let time = xhape_render::Time::default();
    let on_air = shown(&vj, &play, during);
    let looks = looks_of(&play, &vj, during);
    let drawn = items(
        &on_air,
        &media,
        &looks,
        Some(&library),
        composition,
        time,
        false,
    );
    // The transition is one group of the layer's two clips, mixed by the graph at half way, over
    // the layer above; neither clip hides what is below.
    let [Item::Group(group), Item::Picture(above)] = &drawn[..] else {
        panic!("a group and a picture, the bottom first: {}", drawn.len());
    };
    assert_eq!(group.pictures.len(), 2);
    let transition = group.transition.expect("a graph transition");
    assert_eq!(transition.patch.id, "builtin/wipe");
    assert_eq!(transition.values["mask.a"], 90.0, "the layer's own value");
    assert!((transition.progress - 0.5).abs() < 1e-3);
    assert!(above.mixer.is_none());

    // A layer with its own mixer is drawn with it, with the layer's values, and hides nothing; a
    // graph that is missing leaves the layer to its blend.
    let mut vj = grid();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
        layer.transition = 0.0;
    }
    vj.layers[1].mixer = Some(LayerMixer {
        patch: "builtin/circle-reveal".into(),
        values: [("mask.a".to_owned(), 0.3)].into(),
    });
    let mut play = GridPlay::default();
    play.launch(&vj, "a", tick);
    play.launch(&vj, "c", tick);
    let on_air = shown(&vj, &play, tick);
    let looks = looks_of(&play, &vj, tick);
    let drawn = items(
        &on_air,
        &media,
        &looks,
        Some(&library),
        composition,
        time,
        false,
    );
    assert_eq!(
        drawn.len(),
        2,
        "the mixed layer does not hide the one below"
    );
    let Item::Picture(top) = &drawn[1] else {
        panic!("a picture");
    };
    let mixer = top.mixer.expect("the graph mixes it");
    assert_eq!(
        (
            mixer.patch.id.as_str(),
            mixer.values["mask.a"],
            mixer.progress
        ),
        ("builtin/circle-reveal", 0.3, 1.0)
    );
    vj.layers[1].mixer.as_mut().unwrap().patch = "missing".into();
    let on_air = shown(&vj, &play, tick);
    let drawn = items(
        &on_air,
        &media,
        &looks,
        Some(&library),
        composition,
        time,
        false,
    );
    let Item::Picture(top) = &drawn[drawn.len() - 1] else {
        panic!("a picture");
    };
    assert!(top.mixer.is_none());
}

#[test]
fn a_grid_frame_is_shared_only_while_young_and_for_the_same_revision_and_size() {
    let made = Instant::now();
    let last = SharedGrid {
        at: made,
        revision: 7,
        size: (1920, 1080),
        frame: Arc::default(),
    };
    let soon = made + SHARED_FRAME / 2;
    // Each window copies the grid for itself: the copies are different `Arc`s of one revision.
    let (a, b) = (
        Arc::new(xhape_project::vj::Vj::default()),
        Arc::new(xhape_project::vj::Vj::default()),
    );
    assert!(!Arc::ptr_eq(&a, &b));
    assert!(last.serves(7, (1920, 1080), soon));
    assert!(!last.serves(7, (1920, 1080), made + SHARED_FRAME * 2));
    assert!(!last.serves(7, (1280, 720), soon), "another size");
    assert!(!last.serves(8, (1920, 1080), soon), "another revision");
}

/// Three full layers, red under green under blue, after `change`: the colour that `scope` shows.
fn drawn_with(change: impl Fn(&mut Vj), scope: Option<&str>, cut: &[&str]) -> [u8; 3] {
    let mut vj = grid();
    let mut top = vj.layers[1].clone();
    top.id = "l3".into();
    top.clips[0].id = "top".into();
    vj.layers.push(top);
    let mut play = GridPlay::default();
    for layer in &mut vj.layers {
        (layer.bypass, layer.crossfade, layer.opacity, layer.master) = (false, None, 1.0, 1.0);
        (layer.transition, layer.blend) = (0.0, Blend::Alpha);
        layer.clips.truncate(1);
        layer.clips[0].transform = Default::default();
    }
    change(&mut vj);
    let clips: Vec<String> = vj.layers.iter().map(|l| l.clips[0].id.clone()).collect();
    for clip in &clips {
        play.launch(&vj, clip, Tick::default());
    }
    let mut shown = shown(&vj, &play, Tick::default());
    for shown in &mut shown {
        let mut pixel = [0, 0, 0, 255];
        let at = vj.layers.iter().position(|l| l.id == shown.layer.track);
        pixel[at.unwrap()] = 255;
        shown.frame = Some(Arc::new(xhape_video::Frame {
            texture: None,
            shared: None,
            strokes: None,
            index: 0,
            width: 2,
            height: 2,
            rgba: pixel.repeat(4).into(),
            alpha: false,
        }));
    }
    let scope = scope.map(|id| Scope::Group(id.into()));
    let mut looks = looks_of(&play, &vj, Tick::default());
    let slices = xhape_project::mapping::SliceSources {
        layers: Vec::new(),
        groups: cut.iter().map(|&id| id.to_owned()).collect(),
    };
    let routes = route_looks_for(&play, &vj, &slices);
    if let (Some(Scope::Group(id)), true) = (&scope, routes.is_empty()) {
        shown.retain(|s| is_within(&looks, s.layer.group.as_deref(), id));
    }
    if let Some(Scope::Group(id)) = &scope {
        looks_within(&mut looks, id);
    }
    let items = routed_items(
        &shown,
        &[],
        &looks,
        &routes,
        None,
        (2, 2),
        (Default::default(), false),
        scope.as_ref(),
    );
    let rgba =
        xhape_render::composite_items(&items, 2, 2, &Default::default(), &mut Default::default());
    [rgba[0], rgba[1], rgba[2]]
}

/// The group `id` in `parent`, at full strength.
fn nest(id: &str, parent: Option<&str>) -> xhape_project::vj_groups::Group {
    serde_json::from_value(serde_json::json!({ "id": id, "parent": parent })).unwrap()
}

#[test]
fn a_group_in_a_group_should_mix_alone_and_then_in_the_outer_one() {
    use xhape_project::vj_effects::Effect;
    // Green and blue in `b`, which is in `a`.
    let inner = |vj: &mut Vj| {
        vj.groups = vec![nest("a", None), nest("b", Some("a"))];
        vj.layers[1].group = Some("b".into());
        vj.layers[2].group = Some("b".into());
    };
    let near = |got: [u8; 3], want: [u8; 3]| {
        let close = got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(close, "{got:?} is not {want:?}");
    };
    // The same through the routes, which a slice that cuts the inner group turns on.
    let both = |change: &dyn Fn(&mut Vj), scope: Option<&str>, want| {
        near(drawn_with(change, scope, &[]), want);
        near(drawn_with(change, scope, &["b"]), want);
    };
    both(&inner, None, [0, 0, 255]);
    // Each fader is on the mix of what it holds: nothing of the green shows through the blue.
    let faded = |vj: &mut Vj| {
        inner(vj);
        vj.groups[0].opacity = 0.5;
        vj.groups[1].opacity = 0.5;
    };
    both(&faded, None, [191, 0, 64]);
    // The effects of the inner one, then its blend inside the outer one, over nothing there.
    let inverted = |vj: &mut Vj| {
        inner(vj);
        let invert = serde_json::json!({ "id": "fx", "effect": "invert", "amount": 1.0 });
        vj.groups[1].effects = vec![serde_json::from_value::<Effect>(invert).unwrap()];
        vj.groups[1].blend = Blend::Add;
    };
    both(&inverted, None, [255, 255, 0]);
    // Alone, a group is over nothing.
    let half = |vj: &mut Vj| {
        inner(vj);
        vj.groups[1].opacity = 0.5;
    };
    both(&half, None, [127, 0, 128]);
    both(&half, Some("a"), [0, 0, 128]);
}

/// A window that nothing can be drawn on.
struct NoSurface(String);

impl xhape_render::rwh::HasWindowHandle for NoSurface {
    fn window_handle(
        &self,
    ) -> Result<xhape_render::rwh::WindowHandle<'_>, xhape_render::rwh::HandleError> {
        Err(xhape_render::rwh::HandleError::Unavailable)
    }
}

impl xhape_render::rwh::HasDisplayHandle for NoSurface {
    fn display_handle(
        &self,
    ) -> Result<xhape_render::rwh::DisplayHandle<'_>, xhape_render::rwh::HandleError> {
        Err(xhape_render::rwh::HandleError::Unavailable)
    }
}

impl OutputWindow for NoSurface {
    fn label(&self) -> &str {
        &self.0
    }
    fn set_title(&self, _title: &str) {}
    fn size(&self) -> (u32, u32) {
        (16, 9)
    }
    fn close(&self) {}
}

/// Counts the windows asked for.
#[derive(Default)]
struct Asked(std::sync::atomic::AtomicUsize);

impl Windowing for Asked {
    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }
    fn open(&self, spec: &WindowSpec) -> Result<Arc<dyn OutputWindow>, String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(Arc::new(NoSurface(spec.label.clone())))
    }
    fn run_on_main(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        job();
        Ok(())
    }
}

#[test]
fn an_output_whose_drawing_panicked_should_be_opened_again_by_itself() {
    let (_dir, app) = crate::testing::vj_app();
    let asked = Arc::new(Asked::default());
    app.set_windowing(asked.clone());
    let opened = || asked.0.load(Ordering::Relaxed);
    let document = app
        .session()
        .lock()
        .unwrap()
        .document_id()
        .map(str::to_owned);
    let route = |id: &str| outputs::Route {
        id: id.into(),
        name: id.into(),
        display: "d".into(),
        fullscreen: None,
        index: 0,
    };
    let routes = [route("broken"), route("closed")];
    let monitor = Monitor {
        id: "d".into(),
        main: false,
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
    };
    let displays = [(display("d"), monitor)];
    let outputs = app.video_output();
    let output = |id: &str, live| {
        let output = Arc::new(VideoOutput {
            document: document.clone().unwrap(),
            screen: id.into(),
            live: Mutex::new(live),
            revival: Mutex::default(),
            error: Mutex::default(),
            pattern: Arc::default(),
            controls: Arc::default(),
            deck: Arc::default(),
            frame: Arc::default(),
            stage: Arc::default(),
            windows: Arc::default(),
        });
        let mut all = outputs.outputs.lock().unwrap();
        all.insert(id.into(), Arc::clone(&output));
        output
    };
    let thread = thread::spawn(|| {});
    while !thread.is_finished() {
        thread::yield_now();
    }
    let start = Instant::now();
    let broken = Live {
        surface: Surface::Window(Arc::new(NoSurface("old".into()))),
        display: "d".into(),
        name: "broken".into(),
        stop: Arc::default(),
        thread: Some(thread),
        since: start,
        gpu_errors: Default::default(),
        fullscreen: true,
        frames: Arc::default(),
        gpu: xhape_hardware::Gpu {
            name: String::new(),
            vendor: 0,
            device: 0,
        },
    };
    let output_broken = output("broken", Some(broken));
    output("closed", None);
    let revive = |after: u64| {
        let now = start + Duration::from_secs(after);
        outputs.revive(&app, document.as_deref(), &routes, &displays, now);
    };

    revive(60);
    assert_eq!(opened(), 1, "at once, and only the one that broke");
    let (open, error) = output_broken.state();
    assert!(
        !open && error.is_some(),
        "the new window could not be drawn on"
    );
    // It failed again just now: it waits a second, and then two.
    revive(0);
    assert_eq!(opened(), 1);
    revive(2);
    assert_eq!(opened(), 2, "it is not given up");
    revive(0);
    revive(1);
    assert_eq!(opened(), 2);
    revive(4);
    assert_eq!(opened(), 3);

    output_broken.close();
    revive(60);
    assert_eq!(opened(), 3, "closed, it stays closed");
}
