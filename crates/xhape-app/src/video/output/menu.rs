use super::*;

/// What the Output menu shows of the output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputState {
    /// Every screen is black.
    pub disabled: bool,
    /// Every screen shows the test card.
    pub test_card: bool,
    /// How many displays there are to put the output full screen on.
    pub displays: u32,
    /// The display (from 1) the main screen covers; absent while it is a window.
    pub fullscreen: Option<u32>,
    /// Display hosting the window. Both modes are absent for an unassigned or missing display.
    pub windowed: Option<u32>,
}

/// What the Output menu switches.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    Disable,
    TestCard,
}

/// The snapshot that was saved.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// The display `n` counts from 1, in the order the system lists them, as Resolume's
/// Output > Fullscreen > Display N.
pub(super) fn display_at(displays: &[Display], n: u32) -> Option<&Display> {
    displays.get(usize::try_from(n.checked_sub(1)?).ok()?)
}

impl VideoOutputs {
    pub(super) fn output_state(&self, app: &App) -> OutputState {
        let displays: Vec<Display> = displays(app).into_iter().map(|(d, _)| d).collect();
        let screens = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_screens();
        let route = screens
            .iter()
            .find(|s| s.id == xhape_project::mapping::MAIN_SCREEN)
            .and_then(|screen| {
                let id = screen.display.as_ref()?;
                let (index, display) = displays.iter().enumerate().find(|(_, d)| d.id == *id)?;
                Some((index as u32 + 1, screen.fullscreen.unwrap_or(!display.main)))
            });
        OutputState {
            disabled: self.controls.disabled.load(Ordering::Relaxed),
            test_card: self.controls.card.load(Ordering::Relaxed),
            displays: displays.len() as u32,
            fullscreen: route.filter(|r| r.1).map(|r| r.0),
            windowed: route.filter(|r| !r.1).map(|r| r.0),
        }
    }

    /// Saves the composition's picture as a PNG in `dir`.
    pub(super) fn snapshot(&self, app: &App, dir: &std::path::Path) -> Result<Snapshot, String> {
        let picture = self
            .draw_composition(app, None, None, false, false)?
            .ok_or("a snapshot needs a VJ show")?
            .pixels();
        let size = |at: usize| u32::from(u16::from_le_bytes([picture[at], picture[at + 1]]));
        let (width, height) = (size(0), size(2));
        let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string();
        let path = super::super::snapshot::save(dir, &stamp, &picture[4..], width, height)?;
        Ok(Snapshot {
            path: path.to_string_lossy().into_owned(),
            width,
            height,
        })
    }
}

impl VideoOutputs {
    /// Flips Disable Output or Show Test Card, and answers the state.
    pub fn toggle(&self, app: &App, control: Control) -> OutputState {
        let flag = match control {
            Control::Disable => &self.controls.disabled,
            Control::TestCard => &self.controls.card,
        };
        let on = !flag.fetch_xor(true, Ordering::Relaxed);
        log::info!(
            "video output: {control:?} {}",
            if on { "on" } else { "off" }
        );
        self.output_state(app)
    }
}

impl App {
    /// Sends whether the output is disabled or showing the test card, and where it is full screen,
    /// to `sink` whenever it changes (a display can be plugged in or out), until the watch `id` is
    /// stopped.
    pub fn video_output_watch(
        self: &Arc<Self>,
        id: u32,
        sink: impl FnMut(OutputState) -> bool + Send + 'static,
    ) {
        let app = Arc::clone(self);
        let mut changes = crate::watch::Changes::default();
        self.watches().start(
            id,
            Duration::from_millis(1500),
            move || changes.next(app.video_output.output_state(&app)),
            sink,
        );
    }

    /// Resolve on a worker. Apply the result against the current document on the UI thread.
    pub fn video_display_route(
        &self,
        n: u32,
        fullscreen: bool,
    ) -> xhape_project::Result<xhape_project::mapping::ScreenOp> {
        let all: Vec<_> = displays(self).into_iter().map(|(d, _)| d).collect();
        let display = display_at(&all, n).ok_or_else(|| {
            xhape_project::ProjectError::Invalid(format!("there is no display {n}"))
        })?;
        Ok(xhape_project::mapping::ScreenOp::RouteMain {
            display: display.id.clone(),
            fullscreen,
        })
    }

    /// Sets the main screen's display and fullscreen mode in the project.
    pub fn video_output_fullscreen(
        &self,
        project: xhape_project::Project,
        display: Option<u32>,
    ) -> xhape_project::Result<xhape_project::ProjectState> {
        use xhape_project::{ProjectError, mapping};
        let chosen = display
            .map(|n| {
                let all: Vec<_> = displays(self).into_iter().map(|(d, _)| d).collect();
                display_at(&all, n)
                    .cloned()
                    .ok_or_else(|| ProjectError::Invalid(format!("there is no display {n}")))
            })
            .transpose()?;
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project)?;
        session.change(|project, _| {
            let screen = mapping::screen_mut(&mut project.output.screens, mapping::MAIN_SCREEN)?;
            if let Some(chosen) = chosen {
                let already_fullscreen = screen.display.as_deref() == Some(chosen.id.as_str())
                    && screen.fullscreen.unwrap_or(!chosen.main);
                screen.display = Some(chosen.id);
                screen.fullscreen = Some(!already_fullscreen);
            } else {
                screen.fullscreen = Some(false);
            }
            Ok(())
        })
    }

    /// Saves a PNG of the composition in the snapshot folder of the preferences.
    pub fn video_output_snapshot(&self) -> Result<Snapshot, String> {
        let dir = self.preferences_get()?.snapshot_folder(self.paths());
        let saved = self.video_output.snapshot(self, &dir);
        match &saved {
            Ok(shot) => log::info!("video output: snapshot saved to {}", shot.path),
            Err(err) => log::warn!("video output: snapshot failed: {err}"),
        }
        saved
    }
}

impl VideoOutputs {
    /// The composition through the screen's slices and masks, black while the screen is off.
    pub(crate) fn screen_frame(&self, app: &App, id: &str) -> Result<Vec<u8>, String> {
        let session = Arc::clone(app.session());
        let Some(found) = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_screens()
            .into_iter()
            .find(|s| s.id == id)
        else {
            return Ok(Vec::new());
        };
        let chosen = found.display.as_ref().and_then(|id| {
            let cached = self
                .monitor
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .display_sizes
                .get(id)
                .filter(|(at, _)| at.elapsed() < DISPLAY_SIZE_KEPT)
                .map(|(_, size)| *size);
            cached.unwrap_or_else(|| {
                let chosen = displays(app)
                    .into_iter()
                    .find(|(d, _)| &d.id == id)
                    .map(|(d, _)| (d.width.max(1), d.height.max(1)));
                self.monitor
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .display_sizes
                    .insert(id.clone(), (Instant::now(), chosen));
                chosen
            })
        });
        let (ow, oh) = chosen.unwrap_or_else(|| composition_size(&session, app.video_probes()));
        let off = !found.enabled || self.controls.disabled.load(Ordering::Relaxed);
        let height = |width| (u64::from(width) * u64::from(oh) / u64::from(ow)).max(1) as u32;
        let (width, rgba) = if off {
            let pixels = MONITOR_WIDTH * height(MONITOR_WIDTH);
            (MONITOR_WIDTH, [0, 0, 0, 255].repeat(pixels as usize))
        } else {
            let Some(frame) = self.composition(app)? else {
                return Ok(Vec::new());
            };
            let frame = self.carded(app, &found, frame);
            let size = composition_size(&session, app.video_probes());
            let (cw, ch) = (
                usize::from(u16::from_le_bytes([frame[0], frame[1]])),
                usize::from(u16::from_le_bytes([frame[2], frame[3]])),
            );
            let vj = session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .grid_shared();
            let mut quads: Vec<Quad> = if found.slices.is_empty() {
                vec![xhape_render::fitted_quad(size, (ow, oh))]
            } else {
                found
                    .slices
                    .iter()
                    .filter(|slice| !slice.hidden)
                    .map(|slice| {
                        let aspect = size.0 as f32 / size.1.max(1) as f32;
                        quad_of(slice, vj.as_deref(), aspect, &mut Cuts::default())
                    })
                    .collect()
            };
            let everywhere = self.cards_everywhere();
            let shown: Vec<_> = found.slices.iter().filter(|s| !s.hidden).collect();
            cut_cards(&mut quads, |at| {
                everywhere || shown.get(at).is_some_and(|s| s.test_card.show)
            });
            // The picture of each layer or group a slice cuts, as drawn before the composition's
            // effects; the rest cut the composition.
            let mut cut: Vec<(usize, Vec<u8>)> = Vec::new();
            for (slice, quad) in found.slices.iter().filter(|s| !s.hidden).zip(&quads) {
                let Some(route) = quad.source else {
                    continue;
                };
                if cut.iter().any(|(done, _)| *done == route) {
                    continue;
                }
                let scope = match &slice.source {
                    xhape_project::mapping::SliceSource::Layer(id) => Scope::Layer(id.clone()),
                    xhape_project::mapping::SliceSource::Group(id) => Scope::Group(id.clone()),
                    xhape_project::mapping::SliceSource::Composition => continue,
                };
                let picture = self.scoped(app, &scope)?;
                if picture.len() > 4 {
                    cut.push((route, picture));
                }
            }
            let size_of = |frame: &[u8]| {
                (
                    usize::from(u16::from_le_bytes([frame[0], frame[1]])),
                    usize::from(u16::from_le_bytes([frame[2], frame[3]])),
                )
            };
            let mut pictures = vec![(None, &frame[4..], (cw, ch))];
            pictures.extend(
                cut.iter()
                    .map(|(route, frame)| (Some(*route), &frame[4..], size_of(frame))),
            );
            // As sharp as the composition is: more than usual while it has the test card.
            let width = MONITOR_WIDTH.max(cw as u32);
            let rgba = xhape_render::map_screen_from(
                &pictures,
                &quads,
                &masks_of(&found.masks),
                (width as usize, height(width) as usize),
            );
            (width, rgba)
        };
        let mut out = Vec::with_capacity(rgba.len() + 4);
        out.extend_from_slice(&(width as u16).to_le_bytes());
        out.extend_from_slice(&(height(width) as u16).to_le_bytes());
        out.extend_from_slice(&rgba);
        Ok(out)
    }
}
