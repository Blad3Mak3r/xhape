//! The MIDI port of the controller, reopened when it is unplugged and plugged back.

use super::*;

/// How often the port is looked for, and so how long a controller takes to work again.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How long opening the port is waited for, to answer with how it went. The MIDI service of Windows can take far longer to
/// start, and the keyboard, OSC and DMX must not wait with it.
const FIRST_LOOK: Duration = Duration::from_secs(2);

/// How the port is doing, written by the thread that watches it and read by the preferences.
pub(super) type SharedLinkState = Arc<Mutex<LinkState>>;

pub(super) fn read(state: &SharedLinkState) -> LinkState {
    state.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// A MIDI input port that is wanted: open while the controller is connected. Dropping it stops the
/// watch and closes the port.
pub(super) struct MidiLink {
    state: SharedLinkState,
    /// Dropped to wake and end the thread.
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl MidiLink {
    /// Opens the port if it is connected, on a thread that watches it from then on.
    pub(super) fn start(name: String, index: usize, inputs: mpsc::Sender<Input>) -> Self {
        let open = {
            let name = name.clone();
            move || {
                let listener = MidiListener::open(&name, index, inputs.clone())?;
                let port = listener.name().to_owned();
                // The receiver is gone while the inputs are being replaced.
                let _ = inputs.send(Input::Port(port.clone()));
                Ok((port, listener))
            }
        };
        let mut port = Port::new(open);
        let state = SharedLinkState::default();
        let (stop, stopped) = mpsc::channel();
        let (looked, first_look) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("xhape-control-midi".into())
            .spawn({
                let state = Arc::clone(&state);
                move || {
                    let tell = |port: &LinkState| {
                        report(&name, port);
                        state
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .clone_from(port);
                    };
                    port.look(true);
                    tell(&port.state);
                    let _ = looked.send(());
                    while stopped.recv_timeout(LOOK_EVERY) == Err(RecvTimeoutError::Timeout) {
                        // MIDI that cannot be listed says nothing about the port.
                        let Ok(connected) = MidiListener::is_connected(&name, index) else {
                            continue;
                        };
                        if port.look(connected) {
                            tell(&port.state);
                        }
                    }
                }
            })
            .inspect_err(|err| log::warn!("remote control: the MIDI port is not watched: {err}"))
            .ok();
        let _ = first_look.recv_timeout(FIRST_LOOK);
        Self {
            state,
            stop: Some(stop),
            thread,
        }
    }

    pub(super) fn state(&self) -> SharedLinkState {
        Arc::clone(&self.state)
    }
}

impl Drop for MidiLink {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            patience::join_within(thread, patience::CLOSING);
        }
    }
}

fn report(name: &str, state: &LinkState) {
    match state {
        LinkState::Listening(port) => {
            log::info!("remote control: listening to the MIDI port {port}");
        }
        LinkState::Missing => {
            log::warn!("remote control: the MIDI port {name} is not connected");
        }
        LinkState::Error(err) => log::warn!("remote control: {err}"),
        LinkState::Off => {}
    }
}

/// The port, open or not, and how to open it.
struct Port<L, F> {
    open: F,
    listener: Option<L>,
    state: LinkState,
}

impl<L, F: FnMut() -> Result<(String, L), ListenError>> Port<L, F> {
    fn new(open: F) -> Self {
        Self {
            open,
            listener: None,
            state: LinkState::Off,
        }
    }

    /// Follows whether the port is connected: closes it when it went, opens it when it is back or
    /// was busy. `true` when its state changed.
    fn look(&mut self, connected: bool) -> bool {
        let state = if !connected {
            self.listener = None;
            LinkState::Missing
        } else if self.listener.is_some() {
            return false;
        } else {
            match (self.open)() {
                Ok((name, listener)) => {
                    self.listener = Some(listener);
                    LinkState::Listening(name)
                }
                Err(ListenError::Missing) => LinkState::Missing,
                Err(err @ ListenError::Unavailable(_)) => LinkState::Error(err.to_string()),
            }
        };
        let changed = self.state != state;
        self.state = state;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_should_be_reopened_when_the_controller_is_plugged_back() {
        let mut opened = 0;
        let mut port = Port::new(|| {
            opened += 1;
            Ok((format!("APC {opened}"), ()))
        });
        assert!(port.look(true));
        assert!(!port.look(true), "an open port is left alone");
        assert!(port.look(false));
        assert_eq!(port.state, LinkState::Missing);
        assert!(port.listener.is_none(), "the dead port is closed");
        assert!(!port.look(false), "told once");
        assert!(port.look(true));
        assert_eq!(port.state, LinkState::Listening("APC 2".into()));
    }

    #[test]
    fn a_busy_port_should_be_tried_again() {
        let mut busy = true;
        let mut port = Port::new(|| {
            if std::mem::take(&mut busy) {
                Err(ListenError::Unavailable("in use".into()))
            } else {
                Ok(("APC".into(), ()))
            }
        });
        assert!(port.look(true));
        assert!(matches!(port.state, LinkState::Error(_)));
        assert!(port.look(true));
        assert_eq!(port.state, LinkState::Listening("APC".into()));
    }
}
