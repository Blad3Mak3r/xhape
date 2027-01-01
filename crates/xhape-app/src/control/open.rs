use super::*;

impl Control {
    /// Sends a key of the window, or what the web remote asks for, to the thread that carries it out.
    pub(super) fn send(&self, input: Input) {
        let keys = self.lock().running.keys.clone();
        if let Some(keys) = keys {
            // The thread is gone while the inputs are being replaced.
            let _ = keys.send(input);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn dmx_view(&self, wanted: Option<u16>) -> Option<DmxView> {
        self.lock().running.artnet.as_ref()?.view(wanted)
    }

    pub(super) fn view(&self) -> ControlView {
        let (inputs, midi_error) = match devices::list_midi_inputs() {
            Ok(ports) => (ports, None),
            Err(err) => (Vec::new(), Some(err.to_string())),
        };
        let engine = self.lock();
        ControlView {
            feedback_default: feedback_default(&engine.prefs),
            prefs: engine.prefs.clone(),
            midi: read(&engine.midi),
            osc: engine.osc.clone(),
            artnet: engine.artnet.clone(),
            artnet_packets: engine
                .running
                .artnet
                .as_ref()
                .map_or(0, ArtnetListener::packets),
            inputs,
            midi_error,
        }
    }

    /// Makes `prefs` the ones in use: keeps them and opens the inputs they ask for. The previous
    /// inputs are closed first, so that the same UDP port can be bound again.
    pub(super) fn apply(&self, app: &Arc<App>, prefs: ControlPrefs) {
        let prefs = normalize(prefs);
        if prefs.virtual_port && !self.virtual_port.swap(true, Ordering::Relaxed) {
            open_virtual_port();
        }
        if let Err(err) = save_json(&app.control_file(), &prefs) {
            log::warn!("the remote control preferences were not saved: {err}");
        }
        self.learning.store(false, Ordering::Relaxed);
        let _applying = self.applying.lock().unwrap_or_else(PoisonError::into_inner);
        let previous = std::mem::take(&mut self.lock().running);
        drop(previous);
        let (running, midi, osc, artnet) = open(app, &prefs, &self.learning, &self.vj_learn);
        *self.lock() = Engine {
            prefs,
            running,
            midi,
            osc,
            artnet,
        };
    }
}

/// Opens Xhape's own MIDI port on a thread that nothing waits for: the MIDI service of Windows can take a minute to
/// start, or not answer at all.
fn open_virtual_port() {
    let opened = thread::Builder::new()
        .name("xhape-virtual-port".into())
        .spawn(|| match virtual_port::open() {
            Ok(()) => log::info!(
                "the MIDI port \"{}\" is open{}",
                virtual_port::NAME,
                if virtual_port::uses_preview() {
                    ", through the preview of Windows MIDI Services"
                } else {
                    ""
                }
            ),
            Err(err) => log::info!("no virtual MIDI port: {err}"),
        });
    if let Err(err) = opened {
        log::warn!("no virtual MIDI port: the thread did not start: {err}");
    }
}

/// Opens the inputs `prefs` ask for and starts the thread that executes them. The state of each
/// is reported and logged here, on the caller's thread.
pub(super) fn open(
    app: &Arc<App>,
    prefs: &ControlPrefs,
    learning: &Arc<AtomicBool>,
    vj_learn: &SharedLearn,
) -> (Running, SharedLinkState, LinkState, LinkState) {
    let (tx, rx) = mpsc::channel();
    let mut running = Running::default();

    let midi = match (&prefs.midi.enabled, &prefs.midi.port_name) {
        (true, Some(name)) => {
            let link = MidiLink::start(name.clone(), prefs.midi.port_index, tx.clone());
            let state = link.state();
            running.midi = Some(link);
            state
        }
        _ => Arc::default(),
    };

    let osc = if prefs.osc.enabled {
        match OscServer::bind(
            Arc::clone(app),
            &prefs.osc.bind_address,
            prefs.osc.port,
            prefs.osc.tcp_enabled,
            tx.clone(),
        ) {
            Ok(listener) => {
                log::info!(
                    "remote control: listening to OSC on UDP port {}",
                    listener.port()
                );
                let state = LinkState::Listening(listener.port().to_string());
                running.osc = Some(listener);
                state
            }
            Err(err) => {
                log::warn!(
                    "remote control: OSC port {} is not available: {err}",
                    prefs.osc.port
                );
                LinkState::Error(err.to_string())
            }
        }
    } else {
        LinkState::Off
    };

    let artnet = if prefs.artnet.enabled {
        match ArtnetListener::bind(
            &prefs.artnet.bind_address,
            ARTNET_UDP_PORT,
            prefs.artnet.universe,
            tx.clone(),
        ) {
            Ok(listener) => {
                log::info!(
                    "remote control: listening to Art-Net on {}:{}",
                    prefs.artnet.bind_address,
                    listener.port()
                );
                let state = LinkState::Listening(format!(
                    "{}:{}",
                    prefs.artnet.bind_address,
                    listener.port()
                ));
                running.artnet = Some(listener);
                state
            }
            Err(err) => {
                log::warn!("remote control: Art-Net is not available: {err}");
                LinkState::Error(err.to_string())
            }
        }
    } else {
        LinkState::Off
    };

    if prefs.midi.enabled && prefs.midi.feedback {
        running.lights = prefs.midi.port_name.as_ref().and_then(|name| {
            Lights::start(
                Arc::clone(app),
                name.clone(),
                prefs.midi.port_index,
                prefs.midi.bindings.clone(),
            )
        });
    }

    // The inputs and `running.keys` hold the only senders, so the thread ends when they are
    // dropped. It always runs: the keyboard is an input that needs no preferences.
    running.keys = Some(tx);
    {
        let dispatcher = Dispatcher {
            app: Arc::clone(app),
            bindings: prefs.midi.bindings.clone(),
            learning: Arc::clone(learning),
            vj: VjRunner::new(Arc::clone(app), Arc::clone(vj_learn)),
        };
        running.worker = thread::Builder::new()
            .name("xhape-control".into())
            .spawn(move || dispatcher.run(&rx))
            .inspect_err(|err| log::warn!("remote control: the thread did not start: {err}"))
            .ok();
    }
    (running, midi, osc, artnet)
}

/// The values a binding without its own lights its pad with: those of the controller's preset.
pub(super) fn feedback_default(prefs: &ControlPrefs) -> Feedback {
    prefs
        .midi
        .port_name
        .as_deref()
        .map_or(Feedback::GENERIC, Feedback::preset)
}
