use super::*;
use crate::events::Event;
use crate::watch::Changes;

impl VideoOutputs {
    /// The deck every screen draws from, which the recorder shares.
    pub(crate) fn deck(&self) -> &SharedDeck {
        &self.deck
    }

    /// The frames drawn once for every screen, which the recorder shares.
    pub(crate) fn stage(&self) -> &Arc<Stage> {
        &self.stage
    }

    /// The files that failed to open or to decode since the last call.
    fn take_failures(&self) -> Vec<std::path::PathBuf> {
        self.deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .map(xhape_video::VideoDeck::take_failures)
            .unwrap_or_default()
    }

    /// Media was relinked: clips and logos that could not be opened are tried again.
    pub fn retry_media(&self) {
        retry_logos();
        if let Some(deck) = self
            .deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            deck.retry_failed();
        }
    }

    /// Reconciles the open windows with the assigned screens in this document.
    fn sync(
        &self,
        app: &App,
        document: Option<&str>,
        routes: &[Route],
        displays: &[(Display, Monitor)],
    ) {
        let (gone, wanted) = {
            let mut outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
            if self.closing.load(Ordering::Relaxed) {
                return;
            }
            let gone: Vec<_> = outputs
                .extract_if(.., |id, output| {
                    Some(output.document.as_str()) != document
                        || !routes.iter().any(|route| &route.id == id)
                })
                .map(|(_, output)| output)
                .collect();
            let wanted: Vec<_> = document
                .into_iter()
                .flat_map(|document| routes.iter().map(move |route| (document, route)))
                .map(|(document, route)| {
                    let output = outputs.entry(route.id.clone()).or_insert_with(|| {
                        Arc::new(VideoOutput {
                            document: document.into(),
                            screen: route.id.clone(),
                            live: Mutex::default(),
                            revival: Mutex::default(),
                            error: Mutex::default(),
                            pattern: Arc::clone(&self.pattern),
                            controls: Arc::clone(&self.controls),
                            deck: Arc::clone(&self.deck),
                            frame: Arc::clone(&self.frame),
                            stage: Arc::clone(&self.stage),
                            windows: Arc::clone(&self.windows),
                        })
                    });
                    Arc::clone(output)
                })
                .collect();
            (gone, wanted)
        };
        for output in gone {
            output.close();
        }
        if document.is_none() {
            self.release_live();
        }
        self.apply(app, document, wanted.into_iter().zip(routes), displays);
    }

    /// Starts again the outputs whose drawing panicked, once it is their time. The others are left as they are:
    /// one the user closed stays closed.
    pub(super) fn revive(
        &self,
        app: &App,
        document: Option<&str>,
        routes: &[Route],
        displays: &[(Display, Monitor)],
        now: Instant,
    ) {
        let due: Vec<_> = {
            let outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
            routes
                .iter()
                .filter_map(|route| Some((outputs.get(&route.id)?, route)))
                .filter(|(output, _)| output.due(now))
                .map(|(output, route)| (Arc::clone(output), route))
                .collect()
        };
        self.apply(app, document, due, displays);
    }

    fn apply<'a>(
        &self,
        app: &App,
        document: Option<&str>,
        wanted: impl IntoIterator<Item = (Arc<VideoOutput>, &'a Route)>,
        displays: &[(Display, Monitor)],
    ) {
        let session = app.session().clone();
        for (output, route) in wanted {
            if self.closing.load(Ordering::Relaxed)
                || session
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .document_id()
                    != document
            {
                break;
            }
            if sending::available(&route.display).is_some() {
                output.apply_sent(app, route);
            } else {
                let display = displays.iter().find(|(d, _)| d.id == route.display);
                output.apply(app, route, display);
            }
            if self.closing.load(Ordering::Relaxed) {
                output.close();
            }
        }
    }

    pub fn status(&self, app: &App) -> VideoOutputStatus {
        let displays: Vec<Display> = displays(app).into_iter().map(|(d, _)| d).collect();
        let (document, screens) = {
            let session = app.session().clone();
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            (
                session.document_id().map(str::to_owned),
                session.video_screens(),
            )
        };
        let outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
        let screens = screens
            .into_iter()
            .map(|screen| {
                let chosen = screen.display;
                let missing = chosen.as_ref().is_some_and(|id| {
                    !sending::available(id).unwrap_or_else(|| displays.iter().any(|d| &d.id == id))
                });
                let output = outputs
                    .get(&screen.id)
                    .filter(|output| Some(output.document.as_str()) == document.as_deref());
                let (open, error) = output.map_or((false, None), |output| output.state());
                ScreenStatus {
                    id: screen.id,
                    name: screen.name,
                    chosen,
                    fullscreen: screen.fullscreen,
                    open,
                    missing,
                    error,
                    ndi: output.and_then(|output| output.audience()),
                }
            })
            .collect();
        let decoding = self
            .deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(xhape_video::VideoDeck::decoding)
            .map(decoding_name);
        VideoOutputStatus {
            displays,
            screens,
            decoding,
        }
    }

    /// Snapshots the counters of open output windows without retaining their locks.
    pub(crate) fn hardware_outputs(&self) -> Vec<HardwareOutput> {
        self.outputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|(screen, output)| {
                let live = output.live.lock().unwrap_or_else(PoisonError::into_inner);
                let live = live
                    .as_ref()
                    .filter(|live| !live.stop.load(Ordering::Relaxed))?;
                Some(HardwareOutput {
                    screen: screen.clone(),
                    frames: live.frames.load(Ordering::Relaxed),
                    window: matches!(live.surface, Surface::Window(_)),
                    gpu: live.gpu.clone(),
                })
            })
            .collect()
    }

    /// What the videos and the GPU hold, for the log: it tells which of them a process that grows
    /// is growing with.
    pub(crate) fn held(&self) -> String {
        let (playing, stopped) = self
            .deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(xhape_video::VideoDeck::open_players)
            .unwrap_or_default();
        let gpu = |memory: xhape_render::GpuMemory| {
            format!("{} of {} MiB", memory.used >> 20, memory.reserved >> 20)
        };
        format!(
            "videos open {playing} and {stopped} stopped, editor GPU {}, outputs GPU {}",
            super::monitor_gpu::shared_gpu_memory().map_or_else(|| "unknown".into(), gpu),
            gpu(xhape_render::shared_memory())
        )
    }

    /// Closes every window for good: the app is quitting.
    pub fn close_all(&self) {
        self.closing.store(true, Ordering::Relaxed);
        let outputs =
            std::mem::take(&mut *self.outputs.lock().unwrap_or_else(PoisonError::into_inner));
        for output in outputs.into_values() {
            output.close();
        }
        self.release_live();
    }

    /// Closes the cameras and sources the screens and monitors show. The deck drops one only as it draws
    /// without it, and with the show closed nothing draws.
    pub(super) fn release_live(&self) {
        if let Some(deck) = self
            .deck
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            deck.release_live();
        }
    }

    /// The platform says the window `label` now has this size inside, in physical pixels.
    pub fn window_resized(&self, label: &str, size: (u32, u32)) {
        if let Some(open) = self
            .windows
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(label)
        {
            open.size.store(pack(size), Ordering::Relaxed);
        }
    }

    /// The platform says the window `label` is gone. Closed by the user, it stays closed until the
    /// display is chosen again.
    pub fn window_gone(&self, label: &str) {
        let Some(open) = self.windows.forget(label) else {
            return;
        };
        open.stop.store(true, Ordering::Relaxed);
        if let Some(output) = open.output.upgrade()
            && let Ok(mut live) = output.live.try_lock()
            && live
                .as_ref()
                .is_some_and(|l| l.stop.load(Ordering::Relaxed))
        {
            *live = None;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Route {
    pub id: String,
    pub name: String,
    pub display: String,
    pub fullscreen: Option<bool>,
    pub index: usize,
}

/// Follows the open project and connected monitors, for as long as the app lives. No project means
/// no output windows.
pub fn restore(app: &Weak<App>) {
    let Some(outputs) = app.upgrade().map(|app| Arc::clone(app.video_output())) else {
        return;
    };
    let mut document = None;
    let mut routes = Vec::new();
    let mut screens = Vec::new();
    let mut revision = None;
    let mut awake = super::awake::Awake::default();
    let mut cutout_failed = false;
    while !outputs.closing.load(Ordering::Relaxed) {
        let Some(app) = app.upgrade() else {
            return;
        };
        for path in outputs.take_failures() {
            // One that is not there is offline, which the media pages show.
            if !xhape_project::media::is_file(&path) {
                continue;
            }
            log::warn!("video: {} could not be opened or decoded", path.display());
            let name = path.file_name().unwrap_or(path.as_os_str());
            app.events()
                .emit(Event::MediaFailed(name.to_string_lossy().into_owned()));
        }
        if !cutout_failed && let Some(why) = xhape_cutout::failure() {
            cutout_failed = true;
            log::warn!("cut-out: {why}");
            app.events().emit(Event::CutoutFailed);
        }
        let session = Arc::clone(app.session());
        let update = {
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            let key = (session.document_id(), session.revision().0);
            if revision
                .as_ref()
                .is_some_and(|(id, rev): &(Option<String>, u64)| (id.as_deref(), *rev) == key)
            {
                None
            } else {
                revision = Some((key.0.map(str::to_owned), key.1));
                Some(session.video_screens())
            }
        };
        let next_document = revision.as_ref().and_then(|(id, _)| id.as_deref());
        let new_document = document.as_deref() != next_document;
        let next_routes: Option<Vec<_>> = update.map(|current| {
            current
                .into_iter()
                .enumerate()
                .filter_map(|(index, screen)| {
                    Some(Route {
                        id: screen.id,
                        name: screen.name,
                        display: screen.display?,
                        fullscreen: screen.fullscreen,
                        index,
                    })
                })
                .collect()
        });
        let wanted = next_routes.as_deref().unwrap_or(&routes);
        let available = if wanted.is_empty() {
            Vec::new()
        } else {
            displays(&app)
        };
        let next_screens: Vec<_> = available
            .iter()
            .map(|(display, _)| display.clone())
            .collect();
        if new_document {
            outputs.pattern.store(false, Ordering::Relaxed);
            outputs.controls.disabled.store(false, Ordering::Relaxed);
            outputs.controls.card.store(false, Ordering::Relaxed);
            document = next_document.map(str::to_owned);
        }
        if new_document || wanted != routes || next_screens != screens {
            outputs.sync(&app, next_document, wanted, &available);
            screens = next_screens;
        } else {
            outputs.revive(&app, next_document, wanted, &available, Instant::now());
        }
        if let Some(next_routes) = next_routes {
            routes = next_routes;
        }
        awake.keep(!outputs.hardware_outputs().is_empty());
        drop(app);
        thread::sleep(Duration::from_millis(400));
    }
}

impl App {
    /// Sends the displays and the state of each output screen to `sink` whenever they change,
    /// until the watch `id` is stopped.
    pub fn video_output_status_watch(
        self: &Arc<Self>,
        id: u32,
        sink: impl FnMut(VideoOutputStatus) -> bool + Send + 'static,
    ) {
        let app = Arc::clone(self);
        let mut changes = Changes::default();
        self.watches().start(
            id,
            Duration::from_secs(2),
            move || changes.next(app.video_output.status(&app)),
            sink,
        );
    }
}
