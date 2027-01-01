use super::*;

impl VideoOutput {
    pub(super) fn close(&self) {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(live) = live {
            self.end(live);
        }
    }

    fn end(&self, mut live: Live) {
        live.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = live.thread.take() {
            patience::join_within(thread, patience::PATIENCE);
        }
        if let Surface::Window(window) = live.surface {
            self.windows.forget(window.label());
            window.close();
        }
    }

    /// Whether its drawing panicked and it is time to start it again: at once when it had drawn for a while, later
    /// and later when it fails over and over.
    pub(super) fn due(&self, now: Instant) -> bool {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let mut revival = self.revival.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(live) = live.as_ref().filter(|live| live.broken()) else {
            revival.at = None;
            return false;
        };
        let Revival { pace, at } = &mut *revival;
        let lived = now.saturating_duration_since(live.since);
        let due = now >= *at.get_or_insert_with(|| now + pace.lost_after(lived));
        if due {
            *at = None;
        }
        due
    }

    fn take_broken(&self) -> Option<Live> {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take_if(|live| live.broken())
    }

    /// What was broken could not start again: it is kept, to be tried later.
    fn keep_broken(&self, mut live: Live) {
        live.since = Instant::now();
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = Some(live);
    }

    /// Reopens only when the connected display or fullscreen mode changes, or its thread broke down.
    pub(super) fn apply(
        self: &Arc<Self>,
        app: &App,
        route: &super::outputs::Route,
        target: Option<&(Display, Monitor)>,
    ) {
        let Some((display, monitor)) = target else {
            self.close();
            *self.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
            return;
        };
        let fullscreen = route.fullscreen.unwrap_or(!display.main);
        {
            let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(live) = live.as_mut()
                && display.id == live.display
                && fullscreen == live.fullscreen
                && !live.broken()
            {
                if live.name != route.name {
                    if let Surface::Window(window) = &live.surface {
                        window.set_title(&title(&route.name));
                    }
                    live.name.clone_from(&route.name);
                }
                return;
            }
        }
        // The window of one that broke goes on covering its display until there is another.
        let broken = self.take_broken();
        self.close();
        let name = &route.name;
        let result = self.open(app, display, monitor, route, fullscreen);
        match broken {
            Some(broken) if result.is_err() => self.keep_broken(broken),
            Some(broken) => self.end(broken),
            None => {}
        }
        if let Err(err) = &result {
            log::warn!(
                "video output {name} could not open on {}: {err}",
                display.id
            );
        } else {
            log::info!("video output {name} open on {}", display.id);
        }
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = result.err();
    }

    fn open(
        self: &Arc<Self>,
        app: &App,
        display: &Display,
        monitor: &Monitor,
        route: &super::outputs::Route,
        fullscreen: bool,
    ) -> Result<(), String> {
        let name = &route.name;
        let scale = monitor.scale;
        let (x, y) = (f64::from(monitor.x) / scale, f64::from(monitor.y) / scale);
        // On the editor's own display it is a window that can be moved aside, so a single screen
        // is not covered; on any other it fills the display.
        let label = format!("{LABEL_PREFIX}{}", uuid::Uuid::new_v4());
        let spec = if !fullscreen {
            // Each screen a little further in, so windows on one display do not hide each other.
            let step = 80.0 + 40.0 * route.index as f64;
            WindowSpec {
                display: display.id.clone(),
                label,
                title: title(name),
                position: (x + step, y + step),
                size: (960.0, 540.0),
                fullscreen: false,
            }
        } else {
            WindowSpec {
                display: display.id.clone(),
                label,
                title: title(name),
                position: (x, y),
                size: (
                    f64::from(display.width) / scale,
                    f64::from(display.height) / scale,
                ),
                fullscreen: true,
            }
        };
        let window = app.windowing().open(&spec)?;

        let surface = Surface::Window(Arc::clone(&window));
        let result = self.start_render(app, surface, &display.id, name, fullscreen);
        if result.is_err() {
            self.windows.forget(window.label());
            window.close();
        }
        result
    }

    /// Sends the screen through NDI or Spout, starting again only when the way or its name, which the
    /// source has, changes.
    pub(super) fn apply_sent(self: &Arc<Self>, app: &App, route: &super::outputs::Route) {
        let (display, name) = (&route.display, &route.name);
        let sending = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|live| live.display == *display && live.name == *name && !live.broken());
        if sending {
            return;
        }
        // One that broke goes on with its source, so the programs that show it need not look for another.
        if let Some(broken) = self.take_broken() {
            if broken.display == *display && broken.name == *name {
                let result = self.start_render(app, broken.surface.clone(), display, name, false);
                match &result {
                    Ok(()) => log::info!("video output {name} sent through {display} again"),
                    Err(err) => {
                        log::warn!(
                            "video output {name} could not be sent through {display}: {err}"
                        );
                        self.keep_broken(broken);
                    }
                }
                *self.error.lock().unwrap_or_else(PoisonError::into_inner) = result.err();
                return;
            }
            self.end(broken);
        }
        self.close();
        // Where it cannot be sent the status says so (`missing`), which is not an error.
        let result = if sending::available(display) == Some(true) {
            sending::Sink::open(display, name)
                .ok_or_else(|| "the source was refused".to_owned())
                .and_then(|sink| {
                    self.start_render(app, Surface::Sent(sink.clone()), display, name, false)?;
                    if let sending::Sink::Ndi(sender) = &sink {
                        sending::send_sound(sender);
                    }
                    Ok(())
                })
                .inspect(|()| log::info!("video output {name} sent through {display}"))
                .inspect_err(|err| {
                    log::warn!("video output {name} could not be sent through {display}: {err}");
                })
        } else {
            log::warn!("video output {name} is set to {display}, which this computer lacks");
            Ok(())
        };
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = result.err();
    }

    /// Makes what the GPU draws on in `window`, on the main thread as macOS requires, and follows
    /// what the platform says of it from now on.
    fn target(
        self: &Arc<Self>,
        app: &App,
        window: &Arc<dyn OutputWindow>,
        size: &Arc<AtomicU64>,
        stop: &Arc<AtomicBool>,
    ) -> Result<xhape_render::Target, String> {
        // From now on the platform's word of this window (resized, closed) reaches it.
        self.windows
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                window.label().to_owned(),
                OpenWindow {
                    size: Arc::clone(size),
                    stop: Arc::clone(stop),
                    output: Arc::downgrade(self),
                },
            );

        let (target_tx, target_rx) = std::sync::mpsc::channel();
        let target = Arc::clone(window);
        super::render::make_surface(&*app.windowing(), move || {
            let _ = target_tx.send(Screen::target(target));
        })?;
        match target_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(target)) => Ok(target),
            Ok(Err(err)) => Err(err.to_string()),
            Err(_) => Err("the window did not answer".into()),
        }
    }

    fn start_render(
        self: &Arc<Self>,
        app: &App,
        surface: Surface,
        display: &str,
        name: &str,
        fullscreen: bool,
    ) -> Result<(), String> {
        let size = Arc::new(AtomicU64::new(pack(match &surface {
            Surface::Window(window) => window.size(),
            Surface::Sent(_) => CARD_SIZE,
        })));
        let stop = Arc::new(AtomicBool::new(false));
        // The device is started on the render thread, which answers once it can draw.
        let target = match &surface {
            Surface::Window(window) => Some(self.target(app, window, &size, &stop)?),
            Surface::Sent(_) => None,
        };
        let sink = match &surface {
            Surface::Window(_) => None,
            Surface::Sent(sink) => Some(sink.clone()),
        };

        let session = Arc::clone(app.session());
        let probes = Arc::clone(app.video_probes());
        ensure_deck(&self.deck, app)?;
        let deck = Arc::clone(&self.deck);
        let shared_frame = Arc::clone(&self.frame);
        let stage = Arc::clone(&self.stage);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (width, height) = unpack(size.load(Ordering::Relaxed));
        let transport = Arc::clone(app.output());
        let grid = Arc::clone(app.grid());
        let graph_feed = Arc::clone(&app.video_output().graph_feed);
        let modulation = Arc::clone(app.modulation());
        let render_stop = Arc::clone(&stop);
        let render_size = Arc::clone(&size);
        let frames = Arc::new(AtomicU64::new(0));
        let render_frames = Arc::clone(&frames);
        let pattern = Arc::clone(&self.pattern);
        let controls = Arc::clone(&self.controls);
        let screen_id = self.screen.clone();
        let document = self.document.clone();
        let assigned_display = display.to_owned();
        let render_windowing = app.windowing();
        let render = move |screen| Render {
            windowing: render_windowing,
            screen,
            sending: sink.map(sending::Sending::new),
            screen_id,
            document,
            assigned_display,
            deck,
            shared_frame,
            stage,
            pace: Default::default(),
            show: 0,
            session,
            probes,
            transport,
            size: render_size,
            stop: render_stop,
            pattern,
            controls,
            screen_name: String::new(),
            enabled: true,
            timeline: None,
            quads: Vec::new(),
            cuts: Cuts::default(),
            outlines: Vec::new(),
            slice_sources: Default::default(),
            masks: Vec::new(),
            seen: (u64::MAX, String::new()),
            reader: None,
            cards: None,
            card_size: CARD_SIZE,
            card_slices: Vec::new(),
            card_caption: String::new(),
            card_frames: Vec::new(),
            card_ids: Vec::new(),
            card_seq: 0,
            decoding: None,
            players: Default::default(),
            timing_logged: Instant::now(),
            d3d12_fallbacks: 0,
            loss_logged: false,
            window_spent: false,
            grid,
            graph_feed,
            modulation,
            vj: None,
            drawn: None,
            last_frame: None,
            frames: render_frames,
            metrics: frame_stats::WindowMetrics::new(),
        };
        let frame_latency = crate::graphics::output_frame_latency();
        if frame_latency != 1 {
            log::info!("video output: surface configured with frame latency {frame_latency}");
        }
        let screen_name = self.screen.clone();
        let thread = thread::Builder::new()
            .name("xhape-video-output".into())
            .spawn(move || {
                let creating = Instant::now();
                let screen = match target {
                    Some(target) => Screen::new(target, width, height, frame_latency),
                    None => Screen::offscreen_sharing(),
                };
                match screen {
                    Ok(screen) => {
                        if let Some(note) = xhape_render::backend_note() {
                            log::info!("{note}");
                        }
                        let adapter = screen.adapter();
                        log::info!(
                            "video output {screen_name}: GPU ready in {} ms on {} ({}){}",
                            creating.elapsed().as_millis(),
                            adapter.backend,
                            adapter.name,
                            compiler_note(&adapter.backend)
                        );
                        let gpu = xhape_hardware::Gpu {
                            name: adapter.name.clone(),
                            vendor: adapter.vendor,
                            device: adapter.device,
                        };
                        let _ = ready_tx.send(Ok((screen.errors(), gpu)));
                        render(screen).run();
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.to_string()));
                    }
                }
            })
            .map_err(|err| err.to_string())?;
        let started = ready_rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| Err("the graphics device did not answer".into()));
        let (gpu_errors, gpu) = match started {
            Ok(started) => started,
            Err(err) => {
                stop.store(true, Ordering::Relaxed);
                if let Surface::Window(window) = &surface {
                    self.windows.forget(window.label());
                }
                return Err(err);
            }
        };
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = Some(Live {
            surface,
            display: display.to_owned(),
            name: name.to_owned(),
            stop,
            thread: Some(thread),
            since: Instant::now(),
            gpu_errors,
            fullscreen,
            frames,
            gpu,
        });
        Ok(())
    }

    /// Who is watching the screen while it is sent through NDI.
    pub(super) fn audience(&self) -> Option<NdiAudience> {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let Surface::Sent(sending::Sink::Ndi(sender)) = &live.as_ref()?.surface else {
            return None;
        };
        let seen = sender.audience();
        Some(NdiAudience {
            receivers: seen.receivers,
            program: seen.program,
            preview: seen.preview,
        })
    }

    /// Whether the window is open, and the last error it met.
    pub(super) fn state(&self) -> (bool, Option<String>) {
        let (open, gpu_error) = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|live| !live.stop.load(Ordering::Relaxed))
            .map_or((false, None), |live| {
                if live.broken() {
                    return (
                        false,
                        Some("its drawing failed: it is starting again".into()),
                    );
                }
                let error = live
                    .gpu_errors
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                (true, error)
            });
        let error = self
            .error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .or(gpu_error);
        (open, error)
    }
}

/// What to add to the line that says a GPU is ready: on DX12, which shader compiler it has (DXC is
/// fast, the FXC it falls back to without `dxcompiler.dll` next to the executable takes seconds) and whether its device
/// is the one of the whole process, which cannot be replaced when it is lost.
pub(super) fn compiler_note(backend: &str) -> String {
    let compiler = match (backend, xhape_render::dxc_beside_exe()) {
        ("Dx12", true) => ", shader compiler DXC",
        ("Dx12", false) => ", shader compiler FXC (no dxcompiler.dll beside the executable)",
        _ => return String::new(),
    };
    let device = if xhape_core::independent_devices() {
        "independent device"
    } else {
        "device shared by the process"
    };
    format!("{compiler}, {device}")
}
