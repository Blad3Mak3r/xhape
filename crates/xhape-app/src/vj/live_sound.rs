//! The sound of the NDI sources that the Live input clips of the grid show. Each source heard has one
//! connection for its sound, whatever clips play it, kept for as long as one does.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use xhape_engine::live_sound::LiveSound;
use xhape_ndi::Listener;

/// Sources by name: the queue of each one's sound and the connection that fills it.
type Heard = HashMap<String, (Arc<LiveSound>, Listener)>;

static HEARD: Mutex<Option<Heard>> = Mutex::new(None);

/// The sound of the source called `name`, listening to it from now on if nothing did.
pub fn listen(name: &str) -> Arc<LiveSound> {
    let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
    let (sound, _) = heard
        .get_or_insert_default()
        .entry(name.to_owned())
        .or_insert_with(|| {
            let sound = Arc::new(LiveSound::default());
            let (asked, written) = (Arc::clone(&sound), Arc::clone(&sound));
            let listener = Listener::start(
                name,
                xhape_audio::ENGINE_RATE,
                move || asked.wanted(),
                move |planar| written.write(planar),
            );
            (sound, listener)
        });
    Arc::clone(sound)
}

/// Stops listening to the sources whose sound is not in `playing`.
pub fn keep(playing: &[Arc<LiveSound>]) {
    let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(heard) = heard.as_mut() {
        heard.retain(|_, (sound, _)| playing.iter().any(|kept| Arc::ptr_eq(kept, sound)));
    }
}
