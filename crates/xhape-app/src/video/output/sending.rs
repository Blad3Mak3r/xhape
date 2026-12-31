//! A screen sent to other programs, through NDI or Spout, instead of shown in a window: the pace of its
//! pictures, and the sound of the programme, which every screen sent through NDI carries.

use super::*;
use std::collections::VecDeque;
use std::sync::mpsc;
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
    /// The background is clear instead of black.
    transparent: bool,
    /// The show's timecode when each picture not read back yet was drawn.
    timecodes: VecDeque<(u64, Option<Duration>)>,
    /// The pictures drawn into textures that are shared as they are, once the GPU is done with them.
    finished: (
        mpsc::Sender<xhape_core::SharedTarget>,
        mpsc::Receiver<xhape_core::SharedTarget>,
    ),
    /// Whether the pictures go to Spout inside the GPU, or why not; `None` until the first one tells.
    in_gpu: Option<Result<(), String>>,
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
            transparent: false,
            timecodes: VecDeque::new(),
            finished: mpsc::channel(),
            in_gpu: None,
        }
    }

    pub(super) fn set_rate(&mut self, fraction: (u64, u64)) {
        self.rate = sent_rate(fraction);
    }

    /// Whether it needs a composition of its own, over nothing instead of black.
    pub(super) fn transparent(&self) -> bool {
        self.transparent
    }

    pub(super) fn set_transparent(&mut self, transparent: bool) {
        self.transparent = transparent;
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

    /// Draws a picture of `size` and shares those the GPU has finished, with no copy to memory; whether
    /// one was shared. `None` when they cannot be shared that way.
    fn send_in_gpu(
        &mut self,
        screen: &mut Screen,
        items: &[xhape_render::Item<'_>],
        size: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &xhape_render::Post,
    ) -> Option<bool> {
        let Sink::Spout(sender) = &self.sink else {
            return None;
        };
        if matches!(self.in_gpu, Some(Err(_))) {
            return None;
        }
        screen.settle();
        let mut sent = false;
        for target in self.finished.1.try_iter() {
            sent |= sender.share(&target);
        }
        let made = match screen.adapter_luid() {
            Some(luid) => sender.target(screen.captured_size(size), luid),
            None => xhape_spout::Target::Elsewhere,
        };
        let drawn = match made {
            xhape_spout::Target::Ready(target) => {
                let (finished, done) = (self.finished.0.clone(), target.clone());
                let done = move || {
                    let _ = finished.send(done);
                };
                screen
                    .draw_shared(items, size, quads, masks, post, &target, done)
                    .map_err(|refusal| refusal.to_string())
            }
            xhape_spout::Target::Busy => return Some(sent),
            xhape_spout::Target::Elsewhere => {
                Err("the screen and Spout are not on the same GPU".to_owned())
            }
        };
        match drawn {
            Ok(()) => {
                if self.in_gpu.replace(Ok(())).is_none() {
                    log::info!("video output: shared through Spout inside the GPU");
                }
                Some(sent)
            }
            Err(reason) => {
                log::info!("video output: shared through Spout by way of memory: {reason}");
                self.in_gpu = Some(Err(reason));
                None
            }
        }
    }

    /// Draws a picture of `size`, at `timecode` in the show, and sends those already read back; whether
    /// one was sent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn send(
        &mut self,
        screen: &mut Screen,
        items: &[xhape_render::Item<'_>],
        size: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &xhape_render::Post,
        timecode: Option<Duration>,
    ) -> bool {
        screen.set_transparent(self.transparent);
        if let Some(sent) = self.send_in_gpu(screen, items, size, quads, masks, post) {
            return sent;
        }
        self.drawn += 1;
        let ready = screen.capture_through(items, size, quads, masks, post, self.drawn);
        self.timecodes.push_back((self.drawn, timecode));
        let mut sent = !ready.is_empty();
        for frame in &ready {
            let size = (frame.width, frame.height);
            match &self.sink {
                Sink::Ndi(sender) => {
                    // Those before it were never read back.
                    while self
                        .timecodes
                        .front()
                        .is_some_and(|(drawn, _)| *drawn < frame.tag)
                    {
                        self.timecodes.pop_front();
                    }
                    let timecode = self.timecodes.front().and_then(|(_, timecode)| *timecode);
                    let sent = xhape_ndi::Sent {
                        rate: self.rate,
                        alpha: self.transparent,
                        timecode,
                    };
                    sender.video(size, &frame.rgba, sent);
                }
                Sink::Spout(sender) => sent &= sender.video(size, &frame.rgba),
            }
        }
        // The buffers in flight are a few: what is older is left over from pictures not drawn.
        while self.timecodes.len() > 8 {
            self.timecodes.pop_front();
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

    /// A picture that fills the composition.
    #[cfg(windows)]
    fn picture<'a>(
        id: u64,
        pixels: xhape_render::Pixels<'a>,
        (width, height): (u32, u32),
    ) -> xhape_render::Item<'a> {
        xhape_render::Item::Picture(xhape_render::Picture {
            id,
            width,
            height,
            pixels,
            place: [0.0, 0.0, 1.0, 1.0],
            projection: None,
            opacity: 1.0,
            blend: Default::default(),
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            nearest: true,
        })
    }

    /// Prints what a 4K screen shared through Spout costs, and one that receives it. Run it once as it
    /// is and once with `XHAPE_D3D12_DECODE=0`, which goes through memory:
    /// `cargo test --release -p xhape-app spout_costs -- --ignored --nocapture`
    #[test]
    #[ignore = "a measure, to be run on a real GPU"]
    #[cfg(windows)]
    fn spout_costs() {
        use super::*;
        use xhape_render::{Pixels, Post};

        const NAME: &str = "Xhape measure";
        let size = (3840, 2160);
        let (mut screen, mut other) = (Screen::offscreen().unwrap(), Screen::offscreen().unwrap());
        let sender = xhape_spout::Sender::new(NAME).expect("a Direct3D 11 device");
        let mut sending = Sending::new(Sink::Spout(Arc::new(sender)));
        sending.set_rate((60, 1));
        let receiver = xhape_spout::Receiver::start(NAME);
        let quads = [xhape_render::fitted_quad(size, size)];
        let (mut sent, mut drawn) = (Duration::ZERO, Duration::ZERO);
        let (mut turns, mut received, mut last) = (0u64, 0u64, 0);
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(10) {
            turns += 1;
            let colour = [turns as u8, 90, 200, 255];
            let start = Instant::now();
            let items = [picture(turns, Pixels::Rgba(&colour), (1, 1))];
            sending.send(
                &mut screen,
                &items,
                size,
                &quads,
                &[],
                &Post::default(),
                None,
            );
            sent += start.elapsed();
            if let Some(new) = receiver.latest().filter(|new| new.index > last) {
                last = new.index;
                received += 1;
                let start = Instant::now();
                let pixels = match &new.shared {
                    Some(shared) => Pixels::Shared(shared),
                    None => Pixels::Rgba(&new.rgba),
                };
                let items = [picture(last, pixels, size)];
                other.capture(&items, (320, 180), &Post::default(), last);
                drawn += start.elapsed();
            }
            sending.pace(&AtomicBool::new(false));
        }
        println!(
            "{size:?} inside the GPU: {:?}; {turns} sent, {:.2} ms each; {received} received, {:.2} ms each to draw",
            sending.in_gpu,
            sent.as_secs_f64() * 1000.0 / turns as f64,
            drawn.as_secs_f64() * 1000.0 / received.max(1) as f64,
        );
    }

    /// A screen drawn through Direct3D 12 is shared, received and drawn again without leaving the GPU,
    /// which on a runner is the system's software one.
    #[test]
    #[cfg(windows)]
    fn a_screen_should_go_through_spout_inside_the_gpu() {
        use super::*;
        use xhape_render::{Pixels, Post};

        const NAME: &str = "Xhape GPU test";
        let mut screen = Screen::offscreen().expect("a graphics adapter");
        let backend = screen.adapter().backend.clone();
        let opens = match xhape_core::vulkan_trial() {
            None => "Dx12",
            Some(_) => "Vulkan",
        };
        assert_eq!(backend, opens, "the one that opens shared textures");
        // A runner has two software adapters, and the first need not be the one screens choose.
        let adapter = screen.adapter_luid().expect("a Direct3D 12 adapter");
        let sender = xhape_spout::Sender::on_adapter(NAME, adapter).expect("a Direct3D 11 device");
        let mut sending = Sending::new(Sink::Spout(Arc::new(sender)));
        let receiver = xhape_spout::Receiver::start(NAME);
        let size = (64, 32);
        // The left half of one colour and the right of another.
        let colours = [[200, 30, 60, 255], [10, 220, 90, 255]];
        let quads = [xhape_render::fitted_quad(size, size)];
        let begun = Instant::now();
        let mut last = 0;
        for turn in 0..6u64 {
            let [left, right] = [0, 1].map(|at| colours[(at + turn as usize) % 2]);
            let sent = [left, right].concat();
            let items = [picture(turn + 1, Pixels::Rgba(&sent), (2, 1))];
            let frame = loop {
                assert!(begun.elapsed() < Duration::from_secs(60), "turn {turn}");
                sending.send(
                    &mut screen,
                    &items,
                    size,
                    &quads,
                    &[],
                    &Post::default(),
                    None,
                );
                thread::sleep(Duration::from_millis(5));
                let new = receiver.latest().filter(|new| new.index > last);
                let Some(new) = new else { continue };
                last = new.index;
                let shared = new.shared.as_ref().expect("a picture inside the GPU");
                if shared.planes().is_some_and(|rgba| rgba[..4] == left) {
                    break new;
                }
            };
            let shared = frame.shared.as_ref().expect("a picture inside the GPU");
            let adapters = (screen.adapter_luid(), shared.adapter_luid());
            assert_eq!(sending.in_gpu, Some(Ok(())), "{adapters:?}");
            assert_eq!((frame.width, frame.height), size);

            // Drawn by another screen it is what was sent, read from its texture.
            let mut other = Screen::offscreen().expect("a graphics adapter");
            let items = [picture(1, Pixels::Shared(shared), size)];
            let mut drawn = other.capture(&items, size, &Post::default(), 1);
            drawn.extend(other.capture_finish());
            assert_eq!(other.errors().lock().unwrap().take(), None);
            let stats = other.take_stats();
            let refusal = stats.shared_refusal.map(|refusal| refusal.to_string());
            assert_eq!((stats.shared, refusal), (1, None), "{adapters:?}");
            let rgba = &drawn[0].rgba;
            for (x, colour) in [(8, left), (56, right)] {
                let at = (16 * 64 + x) * 4;
                assert_eq!(rgba[at..at + 4], colour, "turn {turn}, column {x}");
            }
        }
        assert_eq!(screen.errors().lock().unwrap().take(), None);
    }

    #[test]
    fn a_show_should_be_sent_at_its_rate_or_twice_it() {
        assert_eq!(sent_rate((24, 1)), (48, 1));
        assert_eq!(sent_rate((25, 1)), (50, 1));
        assert_eq!(sent_rate((30_000, 1_001)), (60_000, 1_001));
        assert_eq!(sent_rate((30, 1)), (60, 1));
        assert_eq!(sent_rate((50, 1)), (50, 1));
    }
}
