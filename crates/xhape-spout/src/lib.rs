//! Spout: video shared between the programs of a Windows computer through textures of the GPU.
//! [`sources`] lists what the other programs send, a [`Receiver`] keeps the newest picture of one of
//! them on a thread of its own, and a [`Sender`] offers a picture to the rest.
//!
//! It speaks the protocol of the Spout SDK (<https://spout.zeal.co>, BSD-2-Clause, Lynn Jarvis)
//! without its code: a list of names and a description of each sender in shared memory, and beside
//! each texture a mutex and a semaphore that counts its pictures. Elsewhere than on Windows
//! everything here answers that there is nothing. Nothing here logs.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

use xhape_core::{SharedPicture, SharedTarget};

mod protocol;
#[cfg(windows)]
#[path = "windows.rs"]
mod sys;
#[cfg(not(windows))]
#[path = "elsewhere.rs"]
mod sys;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this system has Spout, which only Windows does. There is nothing to install.
pub const fn available() -> bool {
    cfg!(windows)
}

/// The names of what other programs, and this one, are sending, in order.
pub fn sources() -> Vec<String> {
    sys::sources()
}

/// One picture received, still in the GPU or packed RGBA (rows without padding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Counts up with each picture, so a caller can tell a new one from the one it has.
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// The picture in a texture of the GPU, with `rgba` empty, for the screens that can open it.
    pub shared: Option<Arc<dyn SharedPicture>>,
    /// The texture has transparency; the colours are not multiplied by it.
    pub alpha: bool,
}

/// A sender being received: a thread keeps its newest picture. A sender that is not there is a
/// normal state: it is looked for until it appears. Dropping it stops the thread.
pub struct Receiver {
    latest: Arc<Mutex<Option<Frame>>>,
    /// Dropping this tells the thread to stop.
    _stop: mpsc::Sender<()>,
}

impl Receiver {
    /// Receives the sender called `name` (as [`sources`] lists it). It returns at once.
    pub fn start(name: &str) -> Self {
        let (stop, stopped) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        sys::receive(name.to_owned(), stopped, Arc::clone(&latest));
        Self {
            latest,
            _stop: stop,
        }
    }

    /// The newest picture, `None` until the first one arrives.
    pub fn latest(&self) -> Option<Frame> {
        locked(&self.latest).clone()
    }
}

/// A texture to draw the next picture into.
pub enum Target {
    Ready(SharedTarget),
    /// The GPU is still busy with the pictures before: this one is left out.
    Busy,
    /// The screen is not on the GPU the pictures are shared through: they go through memory.
    Elsewhere,
}

/// A picture offered to the other programs until it is dropped.
pub struct Sender(Mutex<sys::Sender>);

impl Sender {
    /// Offers a source called `name`, or `name_1` and so on when another program has it. It is listed
    /// from its first picture. `None` where there is no Spout or no GPU to share with.
    ///
    /// It is on the system's first GPU, where the other programs look for it unless they are told.
    pub fn new(name: &str) -> Option<Self> {
        Some(Self(Mutex::new(sys::Sender::new(name, None)?)))
    }

    /// [`Self::new`] on the adapter `luid` (a Windows LUID, high part first).
    pub fn on_adapter(name: &str, luid: u64) -> Option<Self> {
        Some(Self(Mutex::new(sys::Sender::new(name, Some(luid))?)))
    }

    /// Shares an opaque picture of `rgba` packed pixels; `false` when it could not. A picture that is
    /// not `width * height` is left out.
    pub fn video(&self, (width, height): (u32, u32), rgba: &[u8]) -> bool {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return false;
        }
        locked(&self.0).video((width, height), rgba)
    }

    /// A texture for a screen on the adapter `adapter_luid` to draw a picture of `size` into, opaque,
    /// to be given to [`Self::share`] when the GPU is done with it.
    pub fn target(&self, size: (u32, u32), adapter_luid: u64) -> Target {
        locked(&self.0).target(size, adapter_luid)
    }

    /// Shares the picture drawn into `target`, with no copy to memory; `false` when it could not.
    pub fn share(&self, target: &SharedTarget) -> bool {
        locked(&self.0).share(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[cfg(windows)]
    use std::time::Instant;

    #[test]
    fn a_sender_not_there_should_show_nothing() {
        let receiver = Receiver::start("nobody sends this");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(receiver.latest(), None);
        assert!(!sources().iter().any(|name| name == "nobody sends this"));
    }

    /// Waits until `receiver` has a picture that is `wanted`.
    #[cfg(windows)]
    fn wait(receiver: &Receiver, wanted: impl Fn(&Frame) -> bool) -> Option<Frame> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(frame) = receiver.latest().filter(&wanted) {
                return Some(frame);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    /// The pixels of a picture, wherever it is.
    #[cfg(windows)]
    fn rgba(frame: &Frame) -> Arc<[u8]> {
        match &frame.shared {
            Some(shared) => shared.planes().expect("the picture read to memory"),
            None => Arc::clone(&frame.rgba),
        }
    }

    /// Shares pictures and receives them back in this process, on the system's software GPU where
    /// there is no other.
    #[test]
    #[cfg(windows)]
    fn a_picture_sent_should_be_listed_and_received() {
        const NAME: &str = "Xhape test";
        let sender = Sender::new(NAME).expect("a Direct3D 11 device");
        let receiver = Receiver::start(NAME);
        // Two rows of different colours, in a width whose rows have padding in memory.
        let picture = |top: [u8; 4], bottom: [u8; 4]| [top.repeat(30), bottom.repeat(30)].concat();

        assert!(sender.video((30, 2), &picture([200, 30, 60, 0], [1, 2, 3, 255])));
        assert!(sources().iter().any(|name| name == NAME));
        let first = wait(&receiver, |_| true).expect("the picture");
        assert_eq!((first.width, first.height), (30, 2));
        assert_eq!(rgba(&first)[..4], [200, 30, 60, 255], "sent opaque");
        assert_eq!(rgba(&first)[30 * 4..][..4], [1, 2, 3, 255]);

        assert!(sender.video((30, 2), &picture([9; 4], [9; 4])));
        let next = wait(&receiver, |frame| rgba(frame)[0] == 9).expect("a new picture");
        assert!(next.index > first.index);

        // Another size is another texture.
        assert!(sender.video((4, 4), &[7; 64]));
        assert!(wait(&receiver, |frame| (frame.width, frame.height) == (4, 4)).is_some());

        // The same name again gets another one.
        let second = Sender::new(NAME).expect("a Direct3D 11 device");
        assert!(second.video((4, 4), &[7; 64]));
        assert!(sources().iter().any(|name| name == "Xhape test_1"));

        drop(second);
        drop(sender);
        assert!(!sources().iter().any(|name| name.starts_with(NAME)));

        // It comes back by itself.
        let again = Sender::new(NAME).expect("a Direct3D 11 device");
        let shown = Instant::now();
        while receiver.latest().is_none_or(|frame| rgba(&frame)[0] != 42) {
            assert!(
                shown.elapsed() < Duration::from_secs(10),
                "not received again"
            );
            assert!(again.video((4, 4), &[42; 64]));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
