//! Draws the pictures of glyphs that take too long for an output to wait for them.

use std::sync::mpsc::{Receiver, Sender, channel};

use super::*;

/// A few, so a text full of emoji does not take the whole computer.
const THREADS: usize = 3;

/// A glyph of a face at an em.
type Job = (Arc<Face>, GlyphId, f32);

static LATE: AtomicU64 = AtomicU64::new(0);
/// What is asked for and not drawn yet.
static PENDING: LazyLock<Mutex<HashSet<(u64, GlyphId, u32)>>> = LazyLock::new(Mutex::default);

/// Changes when the pictures of glyphs that a text was waiting for are ready: it has to be drawn again.
pub fn late() -> u64 {
    LATE.load(Ordering::Acquire)
}

/// Has the picture of a glyph drawn and kept, once.
pub(super) fn ask(face: &Arc<Face>, id: GlyphId, em: f32) {
    static JOBS: LazyLock<Sender<Job>> = LazyLock::new(|| {
        let (sender, jobs) = channel();
        let jobs = Arc::new(Mutex::new(jobs));
        for _ in 0..THREADS {
            let jobs = Arc::clone(&jobs);
            std::thread::spawn(move || work(&jobs));
        }
        sender
    });
    if locked(&PENDING).insert((face.key, id, em.to_bits())) {
        // The threads never end.
        let _ = JOBS.send((Arc::clone(face), id, em));
    }
}

fn work(jobs: &Mutex<Receiver<Job>>) {
    loop {
        let job = locked(jobs).recv();
        let Ok((face, id, em)) = job else { return };
        keep_glyph(&face, id, em);
        let mut pending = locked(&PENDING);
        pending.remove(&(face.key, id, em.to_bits()));
        // All together: each change sends the pictures of the whole text to the GPU.
        if pending.is_empty() {
            LATE.fetch_add(1, Ordering::Release);
        }
    }
}
