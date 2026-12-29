use super::*;
use crate::Event;
use std::sync::atomic::Ordering;

impl App {
    /// Opens the devices the project names and starts the lanes that report to `sinks`. The previous
    /// output is dropped outside the lock, because stopping it waits for threads that read the state.
    pub fn output_start(
        &self,
        project: Project,
        advance: bool,
        audition: bool,
        setlist_id: Option<String>,
        sinks: OutputSinks,
    ) -> Result<OutputInfo, OutputError> {
        project.validate()?;
        let prefs = self.preferences_get().map_err(OutputError::Stream)?;
        let audition = audition && prefs.preview.is_some();
        let started = self.start_output(project, advance, audition, setlist_id, sinks, prefs);
        if let Err(err) = &started {
            log::error!("output could not start: {err}");
            self.watch_audio_service(err);
        }
        started
    }

    fn start_output(
        &self,
        project: Project,
        advance: bool,
        audition: bool,
        setlist_id: Option<String>,
        sinks: OutputSinks,
        prefs: crate::preferences::Preferences,
    ) -> Result<OutputInfo, OutputError> {
        let session = &self.session;
        let _transition = transition();
        session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ensure_not_running()?;
        let previous = lock(&self.output).take();
        let parked = previous.as_ref().map(|r| {
            (
                r.setup.timeline_id.clone(),
                r.setup.timecode.clone(),
                r.output.reader().position(),
            )
        });
        drop(previous);

        let show = if let Some(id) = &setlist_id {
            Some(crate::show::prepare_plan(self, &project, id)?)
        } else {
            None
        };
        let timeline = if let Some(plan) = &show {
            &plan.entries[0].timeline
        } else {
            self.active_timeline(&project)?
        };
        let mut resolved = prefs.resolve_project(&project, timeline, audition);
        if let Some(plan) = &show {
            for entry in &plan.entries {
                let other = prefs.resolve_project(&project, &entry.timeline, false);
                for route in other.track_routes {
                    if !resolved
                        .track_routes
                        .iter()
                        .any(|r| r.track_id == route.track_id)
                    {
                        resolved.track_routes.push(route);
                    }
                }
            }
        }
        let list = self.cue_list(&project, timeline);
        let programme = self.programme(&project, timeline, &list);
        let mut output =
            Output::start(&resolved, timeline, programme, !audition && show.is_none())?;
        if let Some(plan) = &show {
            output.install_show(Arc::clone(plan), &resolved.osc)?;
        }
        if let Some((id, timecode, position)) = parked
            && setlist_id.is_none()
            && id == timeline.id
            && timecode == timeline.timecode
        {
            output.send(Command::Restore {
                samples: position.position_samples,
                paused: position.state == TransportState::Paused,
            })?;
        }
        let setup = OutputSetup {
            timeline_id: timeline.id.clone(),
            timecode: timeline.timecode.clone(),
            output: resolved,
            advance,
            audition,
        };
        let info = output.info().clone();
        logging::output_started(&info);
        let cues = SharedCues::new(list);
        // With `advance`, the show running to its end makes the next timeline the active one.
        let advance = (advance && setlist_id.is_none()).then(|| Advance {
            events: self.events.clone(),
            session: Arc::clone(session),
        });
        *lock(&self.output) = Some(Running::new(
            output,
            setup,
            prefs,
            cues,
            self.context(),
            advance,
            sinks,
        )?);
        // The grid goes on playing across a restart of the output.
        self.vj_refresh_sound();
        Ok(info)
    }

    pub(super) fn context(&self) -> Context {
        Context {
            events: self.events.clone(),
            session: Arc::clone(&self.session),
            reopen_pace: Arc::clone(&self.reopen_pace),
        }
    }

    /// When `err` says the system audio service is down, waits on a thread of its own until audio
    /// answers again and then tells the window to open the output, as it does for a returning device.
    fn watch_audio_service(&self, err: &OutputError) {
        if !matches!(err, OutputError::AudioService)
            || WATCHING_AUDIO_SERVICE.swap(true, Ordering::AcqRel)
        {
            return;
        }
        log::warn!("the system audio service is not running; waiting for it");
        let events = self.events.clone();
        let spawned = thread::Builder::new()
            .name("xhape-audio-service".into())
            .spawn(move || {
                while !xhape_engine::devices::audio_service_available(None) {
                    thread::sleep(Duration::from_secs(2));
                }
                log::info!("the system audio service is back");
                WATCHING_AUDIO_SERVICE.store(false, Ordering::Release);
                events.emit(Event::OutputDeviceBack);
            });
        if spawned.is_err() {
            WATCHING_AUDIO_SERVICE.store(false, Ordering::Release);
        }
    }

    /// Brings the running output's LTC and MTC outputs in line with the project's, without touching
    /// the programme's stream, so the change applies while playing. `needsRestart` says the change
    /// reaches the programme's stream (its device, channels, the LTC on it, the metronome, the frame
    /// rate or start): nothing was touched and the output has to be started again.
    pub fn output_reconfigure(
        &self,
        project: Project,
        audition: bool,
    ) -> Result<Reconfigured, OutputError> {
        project.validate()?;
        if let Some(running) = lock(&self.output).as_ref()
            && running.output.reader().show().is_some()
        {
            return Ok(Reconfigured::Applied {
                info: Box::new(running.output.info().clone()),
            });
        }
        let prefs = self.preferences_get().map_err(OutputError::Stream)?;
        let audition = audition && prefs.preview.is_some();
        let done = self.reconfigure_output(&project, audition, prefs);
        match &done {
            Ok(Reconfigured::Applied { info }) => logging::output_reconfigured(info),
            Ok(Reconfigured::NeedsRestart) => log::info!("output settings changed, restart needed"),
            Err(err) => {
                log::warn!("the output could not be reconfigured: {err}");
                self.watch_audio_service(err);
            }
        }
        done
    }

    fn reconfigure_output(
        &self,
        project: &Project,
        audition: bool,
        prefs: crate::preferences::Preferences,
    ) -> Result<Reconfigured, OutputError> {
        let state = &self.output;
        let _transition = transition();
        let timeline = self.active_timeline(project)?;
        let resolved = prefs.resolve_project(project, timeline, audition);
        {
            let mut guard = lock(state);
            if let Some(running) = guard.as_mut()
                && running.setup.output == resolved
                && running.setup.timecode == timeline.timecode
                && running.setup.audition == audition
            {
                running.pending_audio = None;
                running.preferences = prefs.clone();
                *running
                    .desired_audio
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = resolved;
                return Ok(Reconfigured::Applied {
                    info: Box::new(running.output.info().clone()),
                });
            }
        }
        let list = self.cue_list(project, timeline);
        let programme = self.programme(project, timeline, &list);
        let done = match lock(state).as_mut() {
            Some(running) => {
                *running
                    .desired_audio
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = resolved.clone();
                let position = running.output.reader().position();
                let needs_restart = audition != running.setup.audition
                    || (running.output.playing_or_pending()
                        && !position.device_lost
                        && !prefs.same_routing(&running.preferences));
                let done = if needs_restart {
                    Reconfigured::NeedsRestart
                } else {
                    running.output.reconfigure(&resolved, timeline)
                };
                if matches!(done, Reconfigured::NeedsRestart) {
                    running.pending_audio = Some(PendingAudio {
                        config: resolved.clone(),
                        timeline: timeline.clone(),
                        programme,
                        preferences: prefs.clone(),
                        audition,
                    });
                } else {
                    running.pending_audio = None;
                }
                // The LTC and MTC outputs now play what the project asks for, so a window that
                // attaches later must find them as requested.
                if matches!(done, Reconfigured::Applied { .. }) {
                    running.setup.output = resolved;
                    running.preferences = prefs;
                }
                Ok(done)
            }
            None => Err(OutputError::NotRunning),
        };
        if matches!(done, Ok(Reconfigured::NeedsRestart)) && !is_playing(state) {
            apply_pending(state)?;
            let info = lock(state)
                .as_ref()
                .ok_or(OutputError::NotRunning)?
                .output
                .info()
                .clone();
            return Ok(Reconfigured::Applied {
                info: Box::new(info),
            });
        }
        done
    }

    /// Replaces a window's subscriptions without opening devices or sending transport commands.
    pub fn output_attach(&self, setup: OutputSetup, sinks: OutputSinks) -> Option<AttachedOutput> {
        let mut running = lock(&self.output);
        let running = running.as_mut()?;
        let position = running.output.reader().position();
        running.sinks = sinks.clone();
        let _ = running.on_position.send(sinks.position);
        let _ = running.on_levels.send(sinks.levels);
        let _ = running.on_live.send(sinks.live);
        let _ = running.on_audio_routing.send(sinks.routing);
        Some(AttachedOutput {
            info: running.output.info().clone(),
            position,
            timeline_id: running.setup.timeline_id.clone(),
            start: running.setup.timecode.start,
            matches: setup == running.setup,
        })
    }

    /// The audio of the timeline's clips, decoding what has not been decoded yet, and where the show
    /// ends according to `cues`. A file that cannot be read is left out and reported, never an error.
    pub fn programme(&self, project: &Project, timeline: &Timeline, cues: &CueList) -> Programme {
        let mut programme = mixer::build_with_video(
            project,
            timeline,
            |asset| load(&self.session, &self.audio, asset),
            |video| {
                self.video_probes
                    .load_audio(&self.session, &self.audio, video)
            },
            |id, audio, speed| self.audio.at_speed(id, audio, speed),
        );
        programme.set = programme.set.with_end(Some(cues.end_samples()));
        programme
    }

    /// Sends the project's current clips to the running output, after tracks were muted or clips
    /// moved. Returns the warnings about files that could not be used.
    pub fn output_set_clips(&self, project: Project) -> Result<Vec<String>, OutputError> {
        if lock(&self.output)
            .as_ref()
            .is_some_and(|r| r.output.reader().show().is_some())
        {
            return Ok(Vec::new());
        }
        let updated = (|| {
            let timeline = self.active_timeline(&project)?;
            let list = self.cue_list(&project, timeline);
            let Programme { set, mut warnings } = self.programme(&project, timeline, &list);
            let _transition = transition();
            let missing = lock(&self.output)
                .as_ref()
                .map(|running| running.output.missing_ports(timeline))
                .unwrap_or_default();
            let ports = CuePorts::open(missing);
            match lock(&self.output).as_mut() {
                Some(running) => {
                    running.cues.replace(list);
                    // The cue tracks follow the edit too (their schedules, and any new port).
                    warnings.extend(running.output.set_events(
                        timeline,
                        &project.output.osc,
                        &project.output.dmx,
                        ports,
                    ));
                    if let Some(pending) = &mut running.pending_audio {
                        pending.programme = Programme {
                            set: set.clone(),
                            warnings: warnings.clone(),
                        };
                        pending.timeline = timeline.clone();
                    }
                    running.output.set_clips(set).map(|()| warnings)
                }
                None => Err(OutputError::NotRunning),
            }
        })();
        match &updated {
            Ok(warnings) => logging::log_warnings(warnings),
            Err(err) => log::warn!("the clips could not be sent to the output: {err}"),
        }
        updated
    }

    /// Moves one track's fader on the running output, without rebuilding the programme, so it can
    /// follow a drag. The project keeps the value once the edit is committed.
    pub fn output_set_track_gain(&self, track_id: &str, gain_db: f32) -> Result<(), OutputError> {
        match lock(&self.output).as_ref() {
            Some(running) => {
                running
                    .output
                    .levels()
                    .current()
                    .set_gain_db(track_id, gain_db);
                Ok(())
            }
            None => Err(OutputError::NotRunning),
        }
    }

    /// Moves the metronome to the active timeline's tempo or click switch on the running output, so
    /// an edit is heard at once. No output, or none with a metronome, is not an error: the next
    /// output reads the tempo from the project.
    pub fn output_set_tempo(
        &self,
        tempo: Tempo,
        changes: &[xhape_project::TempoChange],
        frame_rate: xhape_project::FrameRate,
    ) {
        if let Some(running) = lock(&self.output).as_ref() {
            running.output.set_tempo(tempo, changes, frame_rate);
        }
    }

    /// Closes the running output, if any.
    pub fn output_stop(&self) {
        release(&self.output);
    }
}

/// Set while a thread waits for the system audio service to come back, so only one does.
static WATCHING_AUDIO_SERVICE: AtomicBool = AtomicBool::new(false);
