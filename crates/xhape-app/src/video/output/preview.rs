use super::*;

/// The width of the composition the editor's monitor shows; its height keeps the shape.
pub(super) const MONITOR_WIDTH: u32 = 480;

/// A deck that opens the videos of the open project.
fn new_deck(app: &App) -> Result<VideoDeck, String> {
    let probes = Arc::clone(app.video_probes());
    let session = Arc::clone(app.session());
    Ok(VideoDeck::new(move |asset| {
        let session = session.lock().unwrap_or_else(PoisonError::into_inner);
        // A sound has no picture: its clip is only heard, and its layer shows nothing.
        if session.video_copy(asset)?.is_sound() {
            return None;
        }
        session.video_file(asset, probes.cache()).ok()
    }))
}

/// Makes the deck every screen draws from, when no window has yet.
pub(crate) fn ensure_deck(deck: &SharedDeck, app: &App) -> Result<(), String> {
    let mut deck = deck.lock().unwrap_or_else(PoisonError::into_inner);
    if deck.is_none() {
        *deck = Some(new_deck(app)?);
    }
    Ok(())
}

/// The pictures of the media nodes of `patch` for the Graph Editor's preview, from the deck the
/// outputs draw from: a text block, the picture of a file, and a device only when a clip has it
/// open. The files are decoded here, off the deck's lock, and kept in `stills`.
pub(crate) fn preview_media(
    app: &App,
    patch: &xhape_project::graph::Patch,
    size: (u32, u32),
    stills: &mut xhape_video::Stills,
) -> Vec<xhape_video::ShownMedia> {
    if patch.media_nodes().is_empty() {
        return Vec::new();
    }
    let outputs = app.video_output();
    if ensure_deck(outputs.deck(), app).is_err() {
        return Vec::new();
    }
    let (mut media, wanted) = {
        let mut deck = outputs
            .deck()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        deck.as_mut()
            .map(|deck| deck.preview_media(patch, size, stills))
            .unwrap_or_default()
    };
    for want in wanted {
        let Some(frame) = xhape_video::decode_still(&want.path, want.offset) else {
            continue;
        };
        let frame = std::sync::Arc::new(frame);
        if stills.len() >= 16 {
            stills.clear();
        }
        stills.insert((want.asset, want.offset.to_bits()), frame.clone());
        if let Some(shown) = media.iter_mut().find(|m| m.node == want.node) {
            shown.frame = Some(frame);
        }
    }
    media
}

/// The monitor's picture of `shown` through the composition's effects: its width and height as
/// two little-endian u16, then its RGBA pixels (no encoding to wait for on either side), or, when
/// `gpu` asks for a texture and the shared device can draw one, that texture. The output and the
/// preview monitors both come from here, so a clip looks the same in each.
#[allow(clippy::too_many_arguments)]
fn monitor_picture(
    shown: &[xhape_video::Shown],
    looks: &[xhape_video::GroupLook],
    routing: (&[RouteLook], Option<&Scope>),
    vj: &xhape_project::vj::Vj,
    size: (u32, u32),
    width: u32,
    clock: xhape_project::vj_modulation::Clock,
    last: &mut Option<Instant>,
    history: &mut xhape_render::History,
    with_post: bool,
    graph_clock: (f64, xhape_project::vj_modulation::Bands),
    with_mixer: bool,
    gpu: Option<(&mut monitor_gpu::MonitorGpu, &str, bool, bool)>,
) -> MonitorFrame {
    let height = (u64::from(width) * u64::from(size.1) / u64::from(size.0.max(1))).max(1) as u32;
    let at = Instant::now();
    let dt = last
        .replace(at)
        .map_or(1.0 / 60.0, |last| at.duration_since(last).as_secs_f32());
    let mut post = if with_post {
        composition_post(vj, clock, dt)
    } else {
        xhape_render::Post::default()
    };
    let time = xhape_render::Time {
        seconds: clock.seconds,
        beats: clock.beats,
    };
    let (bpm, bands) = graph_clock;
    if with_mixer {
        post = post.with_graph_mixer(&vj.graphs, time, bpm, bands);
    } else {
        post = post.with_mixer_clock(time, bpm, bands);
    }
    let media = graph_media(shown);
    let items = routed_items(
        shown,
        &media,
        looks,
        routing.0,
        Some(&vj.graphs),
        size,
        (time, post.has_graph_mixer()),
        routing.1,
    );
    if let Some((gpu, key, wait, textured)) = gpu {
        if textured && let Some(texture) = gpu.draw_texture(key, &items, (width, height), &post) {
            trace::gpu();
            return MonitorFrame::Texture(texture);
        }
        if let Some(picture) = gpu.draw(key, &items, (width, height), &post, wait) {
            trace::gpu();
            return MonitorFrame::Pixels(picture);
        }
    }
    trace::cpu();
    let rgba = xhape_render::composite_items(&items, width, height, &post, history);
    MonitorFrame::Pixels(monitor_gpu::pack_picture((width, height), &rgba))
}

/// The grid cut down to `clip`'s layer, with that layer at full strength and its clip alone: what
/// the preview plays, so the clip is drawn as it is placed and not as the layer is mixed.
pub(super) fn preview_grid(
    vj: &xhape_project::vj::Vj,
    clip: &str,
) -> Option<xhape_project::vj::Vj> {
    // The preview draws the colours the master colours stand for, as the output does.
    let vj = &*xhape_project::vj::resolved(vj);
    let (layer, _) = vj.find_clip(clip)?;
    let mut layer = layer.clone();
    layer.clips.retain(|c| c.id == clip);
    layer.master = 1.0;
    layer.opacity = 1.0;
    layer.blend = xhape_project::vj::Blend::Alpha;
    layer.mixer = None;
    layer.source_layer = None;
    layer.mask_layer = None;
    layer.route_only = false;
    layer.transition_mixer = None;
    layer.transition_values.clear();
    layer.transition = 0.0;
    layer.crossfade = None;
    layer.bypass = false;
    layer.solo = false;
    layer.group = None;
    layer.modulation.clear();
    let mut vj = vj.clone();
    vj.layers = vec![layer];
    Some(vj)
}

/// How long the preview goes on without being asked for a picture before it lets go of its decoders.
const PREVIEW_IDLE: Duration = Duration::from_secs(1);

/// What the editor's preview monitor plays: the selected clip alone, on a clock and decoders of its
/// own, so previewing never changes what is on air.
#[derive(Default)]
pub(super) struct Preview {
    clip: Option<String>,
    /// Its own clock and playhead (the grid's type, with only the clip launched).
    grid: crate::vj::Grid,
    deck: Option<VideoDeck>,
    /// The session's revision and the clip the cut-down grid was made for, and the grid.
    cut: Option<(u64, String, String, xhape_project::vj::Vj)>,
    drawn: Option<xhape_project::vj::Vj>,
    gpu: monitor_gpu::MonitorGpu,
    history: xhape_render::History,
    last: Option<Instant>,
    polled: Option<Instant>,
    /// A thread is watching for the preview to go unasked.
    watching: bool,
}

impl Preview {
    /// Lets go of the clip and its decoders.
    fn stop(&mut self) {
        *self = Self {
            watching: self.watching,
            ..Self::default()
        };
    }
}

/// Stops `preview` once nobody has asked for a picture for [`PREVIEW_IDLE`]; ends with it.
pub(super) fn watch(preview: Arc<Mutex<Preview>>) {
    let _ = thread::Builder::new()
        .name("xhape-vj-preview".into())
        .spawn(move || {
            loop {
                thread::sleep(PREVIEW_IDLE / 2);
                let mut preview = preview.lock().unwrap_or_else(PoisonError::into_inner);
                if preview.polled.is_none_or(|at| at.elapsed() >= PREVIEW_IDLE) {
                    preview.stop();
                    preview.watching = false;
                    return;
                }
            }
        });
}

impl VideoOutputs {
    pub(crate) fn release_monitor_gpu(&self) {
        let mut monitor = self.monitor.lock().unwrap_or_else(PoisonError::into_inner);
        monitor.gpu = monitor_gpu::MonitorGpu::default();
        monitor.scoped_gpu = monitor_gpu::MonitorGpu::default();
        monitor.history = xhape_render::History::default();
        monitor.last = None;
        monitor.pictures.clear();
        *self
            .mapping_monitor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = MonitorFrames::default();
    }

    /// What a VJ project's grid sends to the screens now, before their mapping, drawn small:
    /// its width and height as two little-endian u16, then its RGBA pixels. `None` for a
    /// project that is not VJ. It decodes the playing clips itself,
    /// so it shows them with no screen open too.
    pub fn composition(&self, app: &App) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .draw_composition(app, Some(MONITOR_WIDTH), None, false, false)?
            .map(MonitorFrame::pixels))
    }

    /// [`Self::composition`] as a frame: a texture of the shared device when `textured` and the
    /// device is shared, else the packed pixels. `None` for a project that is not VJ.
    pub fn composition_frame(
        &self,
        app: &App,
        textured: bool,
    ) -> Result<Option<MonitorFrame>, String> {
        self.draw_composition(app, Some(MONITOR_WIDTH), None, false, textured)
    }

    /// The larger composition used by the Advanced Output canvas.
    pub fn mapping_composition(&self, app: &App) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .draw_composition(app, None, None, true, false)?
            .map(MonitorFrame::pixels))
    }

    /// What `scope` alone contributes to the composition, as the picture of [`Self::composition`]
    /// but without the composition's effects and feedback: a layer with its own effects, opacity
    /// and blend, or the layers of a group mixed as the group is. Empty when the layer or group
    /// is unknown. It reads the pictures the shared deck decodes for the grid, so it opens nothing.
    pub fn scoped(&self, app: &App, scope: &Scope) -> Result<Vec<u8>, String> {
        Ok(self.scoped_frame(app, scope, false)?.pixels())
    }

    /// [`Self::scoped`] as a frame (see [`Self::composition_frame`]).
    pub fn scoped_frame(
        &self,
        app: &App,
        scope: &Scope,
        textured: bool,
    ) -> Result<MonitorFrame, String> {
        Ok(self
            .draw_composition(app, Some(MONITOR_WIDTH), Some(scope), false, textured)?
            .unwrap_or(MonitorFrame::Pixels(Vec::new())))
    }

    /// The composition as [`Self::composition`] draws it, `width` pixels across (its own width
    /// when `None`, from a history of its own so the monitor's is left alone).
    pub(super) fn draw_composition(
        &self,
        app: &App,
        width: Option<u32>,
        scope: Option<&Scope>,
        mapping: bool,
        textured: bool,
    ) -> Result<Option<MonitorFrame>, String> {
        let session = Arc::clone(app.session());
        // The grid is copied again only when the session moved.
        let waiting = Instant::now();
        let monitor = if mapping {
            &self.mapping_monitor
        } else {
            &self.monitor
        };
        let mut guard = monitor.lock().unwrap_or_else(PoisonError::into_inner);
        trace::lock_waited(waiting.elapsed());
        let frames = &mut *guard;
        {
            let mut session = session.lock().unwrap_or_else(PoisonError::into_inner);
            let (revision, active) = session.revision();
            if frames
                .grid
                .as_ref()
                .is_none_or(|(r, a, _)| (*r, a.as_str()) != (revision, active))
            {
                if frames
                    .grid
                    .as_ref()
                    .is_none_or(|(_, timeline, _)| timeline != active)
                {
                    frames.gpu.forget_history();
                    frames.history = xhape_render::History::default();
                    frames.last = None;
                }
                frames.grid = Some((revision, active.to_owned(), session.grid_shared()));
                frames.timeline = if frames.grid.as_ref().is_some_and(|(_, _, vj)| vj.is_none()) {
                    session.active_timeline_copy()
                } else {
                    None
                };
                frames.drawn = None;
                frames.pictures.clear();
                frames.gpu.invalidate();
                frames.scoped_gpu.invalidate();
            }
        }
        let revision = frames.grid.as_ref().map_or(0, |(r, _, _)| *r);
        let key = scope_key(scope);
        if width == Some(MONITOR_WIDTH) && !textured {
            let blackout = app
                .grid()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .play
                .blackout();
            frames.sync_blackout(blackout);
            if let Some((at, rev, picture)) = frames.pictures.get(&key)
                && picture_is_fresh(at.elapsed(), *rev, revision)
            {
                trace::cached();
                return Ok(Some(MonitorFrame::Pixels(picture.clone())));
            }
        }
        let Some(vj) = frames.grid.as_ref().and_then(|(_, _, vj)| vj.clone()) else {
            if scope.is_some() || frames.timeline.is_none() || (width.is_none() && !mapping) {
                return Ok(None);
            }
            let reader = app
                .output()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map(|running| running.reader());
            ensure_deck(&self.deck, app)?;
            let size = composition_size(&session, app.video_probes());
            let (shown, time) = render::timeline_pictures(
                &self.deck,
                reader.as_ref(),
                frames.timeline.clone(),
                size,
            );
            frames.playing = !shown.is_empty();
            return Ok(Some(monitor_picture(
                &shown,
                &[],
                (&[], None),
                &Default::default(),
                size,
                width.unwrap_or(size.0),
                xhape_project::vj_modulation::Clock {
                    seconds: time.seconds,
                    beats: time.beats,
                },
                &mut frames.last,
                &mut frames.history,
                false,
                Default::default(),
                false,
                Some((&mut frames.gpu, "cue", false, textured)),
            )));
        };
        let known = match scope {
            Some(Scope::Layer(id)) => vj.layers.iter().any(|layer| &layer.id == id),
            Some(Scope::Group(id)) => vj.groups.iter().any(|group| &group.id == id),
            None => true,
        };
        if !known {
            return Ok(None);
        }
        ensure_deck(&self.deck, app)?;
        let bpm = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tempo_bpm();
        let (play, now, clock) = tick_grid(app.grid(), app.video_probes(), &vj, bpm);
        frames.sync_blackout(play.blackout());
        let modulation = Arc::clone(app.modulation());
        let drawn = modulation.draw(&vj, &mut frames.drawn, clock, || {
            play.launches(&vj, now, &app.video_probes().lengths())
        });
        let size = composition_size(&session, app.video_probes());
        let mut shown = self
            .deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .map(|deck| {
                deck.show_grid(
                    drawn,
                    &play,
                    now,
                    size,
                    xhape_video::Scene {
                        outlines: &outlines(&session),
                        sound: &modulation.sound(),
                        clocks: modulation.clocks(),
                    },
                )
            })
            .unwrap_or_default();
        frames.playing = !shown.is_empty();
        let mut looks = looks_of(&play, drawn, now);
        let routes = route_looks(&play, drawn);
        self.graph_feed
            .publish(revision, || graph_feed::GraphFrame {
                shown: shown.clone(),
                looks: looks.clone(),
                routes: routes.clone(),
                vj: Arc::clone(&vj),
                time: xhape_render::Time {
                    seconds: clock.seconds,
                    beats: clock.beats,
                },
                size,
            });
        if routes.is_empty() {
            match scope {
                Some(Scope::Layer(id)) => {
                    shown.retain(|s| &s.layer.track == id);
                    shown.iter_mut().for_each(|s| s.layer.group = None);
                    looks.clear();
                }
                Some(Scope::Group(id)) => {
                    shown.retain(|s| is_within(&looks, s.layer.group.as_deref(), id));
                }
                None => {}
            }
        }
        if let Some(Scope::Group(id)) = scope {
            looks_within(&mut looks, id);
        }
        let mut fresh = xhape_render::History::default();
        let mut scoped_last = None;
        let (history, last) = if (width.is_some() || mapping) && scope.is_none() {
            (&mut frames.history, &mut frames.last)
        } else {
            (&mut fresh, &mut scoped_last)
        };
        let picture = monitor_picture(
            &shown,
            &looks,
            (&routes, scope),
            drawn,
            size,
            width.unwrap_or(size.0),
            clock,
            last,
            history,
            scope.is_none() && !play.blackout(),
            (bpm, modulation.bands()),
            scope.is_none() && !play.blackout(),
            (width.is_some()
                || mapping
                || !drawn.graphs.is_empty()
                || drawn.has_silhouettes()
                || shown.iter().any(|layer| layer.graph.is_some()))
            .then(|| {
                let gpu = if scope.is_none() {
                    &mut frames.gpu
                } else {
                    &mut frames.scoped_gpu
                };
                (gpu, key.as_str(), width.is_none() && !mapping, textured)
            }),
        );
        if width == Some(MONITOR_WIDTH)
            && let MonitorFrame::Pixels(pixels) = &picture
        {
            frames
                .pictures
                .insert(key, (Instant::now(), revision, pixels.clone()));
        }
        Ok(Some(picture))
    }

    /// What `clip` alone looks like in the composition (see [`Self::composition`]), as that
    /// picture: its fit, scale, position and effects, at full strength on black. The clip plays on
    /// a clock of its own from its start, whatever is on air. `None` stops the preview, and so
    /// does going unasked for a second. Empty when there is no such clip.
    pub fn preview(&self, app: &App, clip: Option<&str>) -> Result<Vec<u8>, String> {
        Ok(self.preview_frame(app, clip, false)?.pixels())
    }

    /// Where the preview is in `clip`, 0 to 1 of its video; `None` when it is not showing it.
    pub(crate) fn preview_place(&self, app: &App, clip: &str) -> Option<f64> {
        let mut guard = self.preview.lock().unwrap_or_else(PoisonError::into_inner);
        let preview = &mut *guard;
        preview.clip.as_deref().filter(|shown| *shown == clip)?;
        let (_, _, _, vj) = preview.cut.as_ref()?;
        let bpm = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tempo_bpm();
        crate::vj::position(app, &mut preview.grid, vj, bpm, clip)
    }

    /// [`Self::preview`] as a frame (see [`Self::composition_frame`]).
    pub fn preview_frame(
        &self,
        app: &App,
        clip: Option<&str>,
        textured: bool,
    ) -> Result<MonitorFrame, String> {
        let waiting = Instant::now();
        let mut guard = self.preview.lock().unwrap_or_else(PoisonError::into_inner);
        trace::lock_waited(waiting.elapsed());
        let preview = &mut *guard;
        let Some(clip) = clip else {
            preview.stop();
            return Ok(MonitorFrame::Pixels(Vec::new()));
        };
        let session = Arc::clone(app.session());
        let bpm = {
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            let (revision, active) = session.revision();
            let current = preview.cut.as_ref().is_some_and(|(r, a, c, _)| {
                (*r, a.as_str(), c.as_str()) == (revision, active, clip)
            });
            if !current {
                if preview
                    .cut
                    .as_ref()
                    .is_none_or(|(_, timeline, id, _)| timeline != active || id != clip)
                {
                    preview.clip = None;
                }
                preview.cut = session
                    .grid_ref()
                    .and_then(|vj| preview_grid(vj, clip))
                    .map(|vj| (revision, active.to_owned(), clip.to_owned(), vj));
                preview.drawn = None;
                preview.gpu.invalidate();
            }
            session.tempo_bpm()
        };
        let Some((_, _, _, vj)) = preview.cut.as_ref() else {
            preview.stop();
            return Ok(MonitorFrame::Pixels(Vec::new()));
        };
        preview.polled = Some(Instant::now());
        if !preview.watching {
            preview.watching = true;
            watch(Arc::clone(&self.preview));
        }
        let tick = preview
            .grid
            .tick(vj, bpm, &|id| app.video_probes().probed(id));
        if preview.clip.as_deref() != Some(clip) {
            preview.clip = Some(clip.to_owned());
            // A new deck, so the last clip's decoders close and a file that failed to open is tried again.
            preview.deck = None;
            preview.history = xhape_render::History::default();
            preview.gpu.forget_history();
            preview.last = None;
            preview.grid.play = xhape_video::GridPlay::default();
            preview.grid.play.launch(vj, clip, tick);
        }
        if preview.deck.is_none() {
            preview.deck = Some(new_deck(app)?);
        }
        let clock = xhape_project::vj_modulation::Clock {
            seconds: tick.time.as_secs_f64(),
            beats: tick.beats,
        };
        let modulation = Arc::clone(app.modulation());
        let drawn = modulation.draw(vj, &mut preview.drawn, clock, || {
            preview
                .grid
                .play
                .launches(vj, tick, &app.video_probes().lengths())
        });
        let size = composition_size(&session, app.video_probes());
        let shown = preview
            .deck
            .as_mut()
            .map(|deck| {
                deck.show_grid(
                    drawn,
                    &preview.grid.play,
                    tick,
                    size,
                    xhape_video::Scene {
                        outlines: &outlines(&session),
                        sound: &modulation.sound(),
                        clocks: modulation.clocks(),
                    },
                )
            })
            .unwrap_or_default();
        let picture = monitor_picture(
            &shown,
            &looks_of(&preview.grid.play, drawn, tick),
            (&[], None),
            drawn,
            size,
            MONITOR_WIDTH,
            clock,
            &mut preview.last,
            &mut preview.history,
            true,
            (bpm, modulation.bands()),
            false,
            Some((&mut preview.gpu, "", false, textured)),
        );
        // The first picture makes the shaders, which can take longer than the preview may go unasked.
        preview.polled = Some(Instant::now());
        Ok(picture)
    }
}

#[cfg(test)]
mod tests {
    use xhape_project::vj::{Generator, MasterColour, Vj, VjOp, reference};
    use xhape_project::{Project, ProjectMode};

    use super::preview_grid;

    #[test]
    fn the_preview_should_draw_the_colour_of_the_master_a_clip_follows() {
        let mut project = Project::new("Show", xhape_core::FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut n = 0;
        let mut ids = || {
            n += 1;
            format!("g{n}")
        };
        project.vj = Vj::starting(&mut ids);
        project.vj.master_colours.push(MasterColour {
            id: "m1".into(),
            name: "Brand".into(),
            colour: "#ff0000".into(),
        });
        let (layer, column) = (
            project.vj.layers[0].id.clone(),
            project.vj.decks[0].columns[0].id.clone(),
        );
        let place = VjOp::PlaceGenerator {
            generator: Generator::Solid {
                colour: reference("m1"),
            },
            layer,
            column,
        };
        xhape_project::vj::apply(&mut project, place, &mut ids).unwrap();
        let clip = project.vj.layers[0].clips[0].id.clone();
        let cut = preview_grid(&project.vj, &clip).expect("the clip's grid");
        assert!(matches!(
            &cut.layers[0].clips[0].generator,
            Some(Generator::Solid { colour }) if colour == "#ff0000"
        ));
    }
}
