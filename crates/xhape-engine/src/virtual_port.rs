//! Xhape's own MIDI port, which the other programs of the computer see without a loopback driver. There is one for the
//! whole app, in both directions: what Xhape sends to it reaches every program that listens to it, and what they send
//! to it is heard by whatever in Xhape has it as its input. It lives as long as the app, so other programs keep it.
//!
//! ALSA and CoreMIDI offer this. On Windows it is Windows MIDI Services that does, from Windows 11 25H2 ([`xhape_midi2`]);
//! where it does not, there is no such port and it is never listed.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use crate::midi_cue::MidiWrite;

/// What the port is called for the other programs, in Xhape's own lists and in what is saved.
pub const NAME: &str = "Xhape virtual port";

type Listener = Box<dyn FnMut(&[u8]) + Send>;

static PORT: LazyLock<Result<VirtualPort, String>> = LazyLock::new(VirtualPort::create);
static LISTENERS: Mutex<Vec<(u64, Listener)>> = Mutex::new(Vec::new());

#[cfg(unix)]
struct VirtualPort {
    output: Mutex<midir::MidiOutputConnection>,
    _input: Mutex<midir::MidiInputConnection<()>>,
}
#[cfg(windows)]
struct VirtualPort(xhape_midi2::Port);

#[cfg(unix)]
impl VirtualPort {
    fn create() -> Result<Self, String> {
        use midir::os::unix::{VirtualInput, VirtualOutput};

        const CLIENT: &str = "Xhape";
        // First, since ALSA tools that are given a name take the first client that has it.
        let output = midir::MidiOutput::new(CLIENT)
            .map_err(|err| err.to_string())?
            .create_virtual(NAME)
            .map_err(|err| err.to_string())?;
        let mut input = midir::MidiInput::new(CLIENT).map_err(|err| err.to_string())?;
        // The timecode input needs the time messages and the SysEx.
        input.ignore(midir::Ignore::ActiveSense);
        let input = input
            .create_virtual(NAME, |_, bytes, ()| deliver(bytes), ())
            .map_err(|err| err.to_string())?;
        Ok(Self {
            output: Mutex::new(output),
            _input: Mutex::new(input),
        })
    }

    fn send(&self, bytes: &[u8]) -> bool {
        lock(&self.output).send(bytes).is_ok()
    }
}

#[cfg(windows)]
impl VirtualPort {
    fn create() -> Result<Self, String> {
        xhape_midi2::Port::open(NAME, deliver).map(Self)
    }

    fn send(&self, bytes: &[u8]) -> bool {
        self.0.send(bytes)
    }
}

/// Whether the port is there through the preview of Windows MIDI Services that Xhape ships, which people are told.
pub fn uses_preview() -> bool {
    #[cfg(windows)]
    return is_ready() && xhape_midi2::Port::is_preview();
    #[cfg(not(windows))]
    false
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the port is there by now. It never waits for it: the MIDI service of Windows can take a minute to start, or
/// not answer at all, and the other inputs must not wait with it.
pub(crate) fn is_ready() -> bool {
    LazyLock::get(&PORT).is_some_and(Result::is_ok)
}

/// Creates the port unless it is there already, which can take long on Windows. The error says why there is none.
pub fn open() -> Result<(), &'static str> {
    PORT.as_ref().map(|_| ()).map_err(String::as_str)
}

/// Whether the system lists `name` for the port itself: ALSA puts the client before it and its numbers after.
pub(crate) fn is_own(name: &str) -> bool {
    name.contains(NAME)
}

/// Sends to the programs that listen to the port.
pub(crate) struct VirtualOut;

impl MidiWrite for VirtualOut {
    fn write(&mut self, bytes: &[u8]) -> bool {
        PORT.as_ref().is_ok_and(|port| port.send(bytes))
    }
}

fn deliver(bytes: &[u8]) {
    for (_, listener) in lock(&LISTENERS).iter_mut() {
        listener(bytes);
    }
}

/// Hears the port until it is dropped.
pub(crate) struct Listening(u64);

/// Calls `on` with each message other programs send to the port.
pub(crate) fn listen(on: impl FnMut(&[u8]) + Send + 'static) -> Listening {
    let mut listeners = lock(&LISTENERS);
    let id = listeners.last().map_or(0, |(id, _)| id + 1);
    listeners.push((id, Box::new(on)));
    Listening(id)
}

impl Drop for Listening {
    fn drop(&mut self) {
        lock(&LISTENERS).retain(|(id, _)| *id != self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn every_listener_should_hear_a_message_until_it_is_dropped() {
        let hear = |tx: mpsc::Sender<Vec<u8>>| {
            listen(move |bytes| {
                let _ = tx.send(bytes.to_vec());
            })
        };
        let ((a, heard_a), (b, heard_b)) = (mpsc::channel(), mpsc::channel());
        let first = hear(a);
        let _second = hear(b);

        deliver(&[0x90, 60, 100]);
        drop(first);
        deliver(&[0x80, 60, 0]);

        assert_eq!(heard_a.iter().collect::<Vec<_>>(), [[0x90, 60, 100]]);
        assert_eq!(
            heard_b.try_iter().collect::<Vec<_>>(),
            [[0x90, 60, 100], [0x80, 60, 0]]
        );
    }

    #[test]
    fn listing_the_ports_should_not_wait_for_the_port_to_open() {
        assert!(crate::devices::with_virtual(std::iter::empty()).is_empty());
        assert!(
            LazyLock::get(&PORT).is_none(),
            "listing must leave opening it to `open`"
        );
    }

    #[test]
    fn is_own_should_know_the_port_as_alsa_and_coremidi_list_it() {
        assert!(is_own("Xhape:Xhape virtual port 128:0"));
        assert!(is_own("Xhape virtual port"));
        assert!(!is_own("Midi Through:Midi Through Port-0 14:0"));
    }
}
