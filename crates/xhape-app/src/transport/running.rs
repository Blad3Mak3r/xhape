use super::*;
use crate::Event;

/// How many times the graphics device and the output surface were lost.
fn render_faults() -> (u64, u64) {
    (
        xhape_render::device_resets(),
        xhape_render::surface_losses(),
    )
}

impl Running {
    /// Gives the output the sound of the VJ grid (see [`crate::vj::audio`]).
    pub fn set_grid_audio(&self, mix: xhape_engine::grid_audio::GridMix) {
        self.output.set_grid_audio(mix);
    }

    /// Reads where the transport is, for a thread of its own (the video output).
    pub fn reader(&self) -> xhape_engine::output::PositionReader {
        self.output.reader()
    }

    pub(super) fn new(
        output: Output,
        setup: OutputSetup,
        preferences: crate::preferences::Preferences,
        cues: SharedCues,
        context: Context,
        advance: Option<Advance>,
        sinks: OutputSinks,
    ) -> Result<Self, OutputError> {
        let OutputSinks {
            position: on_position,
            levels: on_levels,
            live: on_live,
            routing: on_audio_routing,
        } = sinks.clone();
        let (position_tx, position_rx) = mpsc::channel();
        let (levels_tx, levels_rx) = mpsc::channel();
        let (live_tx, live_rx) = mpsc::channel();
        let (audio_tx, audio_rx) = mpsc::channel();
        // Built before the lanes, so that failing to start one stops the other: `Drop` joins them.
        let mut running = Self {
            pending_audio: None,
            stationary_requested: false,
            sinks,
            context: context.clone(),
            advance: advance.clone(),
            desired_audio: Arc::new(Mutex::new(setup.output.clone())),
            on_audio_routing: audio_tx,
            output,
            setup,
            preferences,
            cues,
            on_position: position_tx,
            on_levels: levels_tx,
            on_live: live_tx,
            stop_lanes: Arc::new(AtomicBool::new(false)),
            lanes: Vec::new(),
        };

        let reader = running.output.reader();
        let active = running.setup.output.clone();
        let desired = Arc::clone(&running.desired_audio);
        running.spawn_lane(
            "xhape-audio-routing",
            report(
                audio_rx,
                on_audio_routing,
                move |lane: &mut AudioRoutingLane| {
                    let desired = desired.lock().unwrap_or_else(PoisonError::into_inner);
                    lane.next(AudioRoutingState {
                        active: reader.audio_routes(),
                        active_tracks: active.track_routes.clone(),
                        desired_tracks: desired.track_routes.clone(),
                        pending: desired.audio_routes != active.audio_routes
                            || desired.track_routes != active.track_routes,
                    })
                },
            ),
        )?;
        let reader = running.output.reader();
        running.spawn_lane(
            "xhape-position",
            report(position_rx, on_position, move |lane: &mut PositionLane| {
                lane.next(reader.position())
            }),
        )?;

        let (reader, cues) = (running.output.reader(), running.cues.clone());
        let live_session = Arc::clone(&context.session);
        running.spawn_lane(
            "xhape-live",
            report(live_rx, on_live, move |lane: &mut LiveLane| {
                let position = reader.position();
                lane.next(if let Some((plan, tick)) = reader.show() {
                    live_session
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .execution_select(&plan.entries[tick.entry].timeline.id);
                    plan.entries[tick.entry].cues.state_at(position.frame)
                } else {
                    cues.current().state_at(position.frame)
                })
            }),
        )?;

        if let Some(advance) = advance {
            let reader = running.output.reader();
            let mut end = EndLane::new(reader.shows_ended());
            running.spawn_lane("xhape-advance", move || {
                if end.ended(reader.shows_ended()) {
                    advance.run();
                }
            })?;
        }

        let (reader, device) = (running.output.reader(), running.output.programme_device());
        let events = context.events.clone();
        let mut back = DeviceLane::new(Instant::now(), Arc::clone(&context.reopen_pace));
        running.spawn_lane("xhape-device", move || {
            // A prepared show is not reopened under the operator: they leave it and prepare again.
            let lost = reader.position().device_lost && reader.show().is_none();
            if back.back(lost, Instant::now(), || device.is_present()) {
                log::info!("audio device is back");
                events.emit(Event::OutputDeviceBack);
            }
        })?;

        let reader = running.output.reader();
        let mut log = logging::LogLane::default();
        let mut streaming = logging::StreamLane::default();
        let (mut reset_logged, mut surface_logged) = render_faults();
        let mut previous_routes: Vec<xhape_engine::audio_routing::AudioRouteState> = Vec::new();
        running.spawn_lane("xhape-log", move || {
            for (level, line) in log.next(reader.position(), reader.faults(), Instant::now()) {
                log::log!(level, "{line}");
            }
            let (resets, losses) = render_faults();
            if resets != reset_logged {
                log::warn!("video: the graphics device was lost and replaced ({resets} so far)");
                reset_logged = resets;
            }
            if losses != surface_logged {
                log::warn!("video output: surface lost, reconfigured ({losses} so far)");
                surface_logged = losses;
            }
            let stats = crate::vj::stream::stats();
            if let Some((level, line)) = streaming.next(stats.misses, stats.bytes, Instant::now()) {
                log::log!(level, "{line}");
            }
            let routes = reader.audio_routes();
            for route in &routes {
                if previous_routes.iter().find(|r| r.id == route.id) != Some(route) {
                    log::info!(
                        "audio destination {}: {:?}, device {}, channels {:?}",
                        route.id,
                        route.status,
                        route.device,
                        route.channels
                    );
                }
            }
            previous_routes = routes;
        })?;

        let levels = running.output.levels();
        let levels_reader = running.output.reader();
        running.spawn_lane(
            "xhape-levels",
            report(levels_rx, on_levels, move |lane: &mut LevelsLane| {
                lane.next(if let Some((plan, tick)) = levels_reader.show() {
                    plan.entries[tick.entry].clips.levels().take_peaks()
                } else {
                    levels.current().take_peaks()
                })
            }),
        )?;
        Ok(running)
    }

    fn spawn_lane(
        &mut self,
        name: &str,
        mut step: impl FnMut() + Send + 'static,
    ) -> Result<(), OutputError> {
        let stop = Arc::clone(&self.stop_lanes);
        let lane = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    step();
                    thread::sleep(LANE_INTERVAL);
                }
            })
            .map_err(|err| OutputError::Stream(err.to_string()))?;
        self.lanes.push(lane);
        Ok(())
    }
}

/// A new subscriber receives the first reading even when nothing moved since the last tick.
pub(super) fn report<T, L: Default>(
    subscriptions: mpsc::Receiver<Sink<T>>,
    mut sink: Sink<T>,
    mut next: impl FnMut(&mut L) -> Option<T>,
) -> impl FnMut() {
    let mut lane = L::default();
    move || {
        if let Some(replacement) = subscriptions.try_iter().last() {
            sink = replacement;
            lane = L::default();
        }
        if let Some(value) = next(&mut lane) {
            let _ = sink(value);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop_lanes.store(true, Ordering::Relaxed);
        for lane in self.lanes.drain(..) {
            patience::join_within(lane, patience::CLOSING);
        }
    }
}
