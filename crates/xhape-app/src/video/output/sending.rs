//! A screen sent to other programs, through NDI or Spout, instead of shown in a window: the pace of its
//! pictures, and the sound of the programme, which every screen sent through NDI carries.

use super::*;
use xhape_engine::analysis;
use xhape_ndi::Sender;

/// What a screen is sent with.
#[derive(Clone)]
pub(super) enum Sink {
    Ndi(Arc<Sender>),
    Spout(Arc<xhape_spout::Sender>),
}

/// Whether this computer can send a screen whose display is `display`; `None` when that is not a way
/// of sending but a display.
pub(super) fn available(display: &str) -> Option<bool> {
    match display {
        NDI_DISPLAY => Some(xhape_ndi::available()),
        SPOUT_DISPLAY => Some(xhape_spout::available()),
        _ => None,
    }
}

impl Sink {
    /// Offers the screen called `screen` to the other programs, as `display` says.
    pub(super) fn open(display: &str, screen: &str) -> Option<Self> {
        let name = format!("Xhape - {screen}");
        if display == SPOUT_DISPLAY {
            let sender = xhape_spout::Sender::new(&name)?;
            return Some(Self::Spout(Arc::new(sender)));
        }
        let sender = Arc::new(Sender::new(&name, env!("CARGO_PKG_VERSION"))?);
        Some(Self::Ndi(sender))
    }
}

/// What a render thread sends its pictures with.
pub(super) struct Sending {
    sink: Sink,
    /// Pictures a second, as numerator and denominator.
    rate: (u32, u32),
    /// When the next picture is due.
    due: Instant,
    /// Counts the pictures drawn, to tell them apart when they are read back.
    drawn: u64,
}

/// The rate a show of `fraction` frames a second is sent at: that one, or twice it from 24 to 30, so
/// that movement is smooth and every frame of the show still lasts whole pictures.
fn sent_rate((num, den): (u64, u64)) -> (u32, u32) {
    let double = if num <= den * 30 { 2 } else { 1 };
    ((num * double) as u32, den as u32)
}

impl Sending {
    pub(super) fn new(sink: Sink) -> Self {
        Self {
            sink,
            rate: (50, 1),
            due: Instant::now(),
            drawn: 0,
        }
    }

    pub(super) fn set_rate(&mut self, fraction: (u64, u64)) {
        self.rate = sent_rate(fraction);
    }

    /// Waits until the next picture is due. One that comes late does not make the next ones hurry.
    pub(super) fn pace(&mut self, stop: &AtomicBool) {
        let period = Duration::from_secs_f64(f64::from(self.rate.1) / f64::from(self.rate.0));
        self.due += period;
        let now = Instant::now();
        match self.due.checked_duration_since(now) {
            Some(wait) if !stop.load(Ordering::Relaxed) => thread::sleep(wait),
            Some(_) => {}
            None => self.due = now,
        }
    }

    /// Draws a picture of `size` and sends those already read back; whether one was sent.
    pub(super) fn send(
        &mut self,
        screen: &mut Screen,
        items: &[xhape_render::Item<'_>],
        size: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &xhape_render::Post,
    ) -> bool {
        self.drawn += 1;
        let ready = screen.capture_through(items, size, quads, masks, post, self.drawn);
        let mut sent = !ready.is_empty();
        for frame in &ready {
            let size = (frame.width, frame.height);
            match &self.sink {
                Sink::Ndi(sender) => sender.video(size, &frame.rgba, self.rate),
                Sink::Spout(sender) => sent &= sender.video(size, &frame.rgba),
            }
        }
        sent
    }
}

/// The screens the sound goes to, and whether the thread that sends it runs.
struct Sound {
    senders: Vec<Weak<Sender>>,
    running: bool,
}

static SOUND: Mutex<Sound> = Mutex::new(Sound {
    senders: Vec::new(),
    running: false,
});

/// The senders still open. With none left the thread is taken to have ended.
fn listening() -> Vec<Arc<Sender>> {
    let mut sound = SOUND.lock().unwrap_or_else(PoisonError::into_inner);
    sound.senders.retain(|sender| sender.strong_count() > 0);
    let open: Vec<_> = sound.senders.iter().filter_map(Weak::upgrade).collect();
    if open.is_empty() {
        analysis::set_programme_tap(false);
        sound.running = false;
    }
    open
}

/// Sends the sound of the programme with the pictures of `sender` for as long as it is open. There is
/// sound only while the audio output runs.
pub(super) fn send_sound(sender: &Arc<Sender>) {
    let mut sound = SOUND.lock().unwrap_or_else(PoisonError::into_inner);
    sound.senders.push(Arc::downgrade(sender));
    if sound.running {
        return;
    }
    let ring = analysis::programme_tap();
    ring.clear();
    analysis::set_programme_tap(true);
    let spawned = thread::Builder::new()
        .name("xhape-ndi-sound".into())
        .spawn(move || {
            let (mut block, mut planar) = (vec![0.0f32; 4096], Vec::new());
            loop {
                let senders = listening();
                if senders.is_empty() {
                    return;
                }
                let count = ring.pop(&mut block);
                if count > 0 {
                    planar.clear();
                    planar.extend(block[..count].iter().step_by(2));
                    planar.extend(block[1..count].iter().step_by(2));
                    for sender in &senders {
                        sender.audio(&planar, ring.rate());
                    }
                }
                drop(senders);
                if count < block.len() {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        });
    match spawned {
        Ok(_) => sound.running = true,
        Err(err) => log::warn!("the sound cannot be sent through NDI: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::sent_rate;

    #[test]
    fn a_show_should_be_sent_at_its_rate_or_twice_it() {
        assert_eq!(sent_rate((24, 1)), (48, 1));
        assert_eq!(sent_rate((25, 1)), (50, 1));
        assert_eq!(sent_rate((30_000, 1_001)), (60_000, 1_001));
        assert_eq!(sent_rate((30, 1)), (60, 1));
        assert_eq!(sent_rate((50, 1)), (50, 1));
    }
}
