//! Credentials and speech workers. Provider responses and secrets never reach diagnostics. The
//! methods block (they read files, call the provider or open a device): the caller picks the thread.

use crate::App;
use crate::transport::SharedOutput;
use crate::voice_jobs::{JobStore, Recording, Snapshot, StoredJob};
use serde::Serialize;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use xhape_project::{GeneratedVoice, OperatorOp, Project, ProjectState, TrackKind, VoiceView};

pub use xhape_voice::Voice;

pub mod activity;
pub mod jobs;
pub mod operator;
pub mod preview;
pub mod provider;
pub mod recording;
mod transport;

use self::jobs::*;
use self::provider::*;
use self::transport::*;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "code", rename_all = "camelCase")]
pub enum Error {
    MissingKey,
    SecureStore,
    Busy,
    Stopped,
    MissingVoice,
    InvalidInput,
    Obsolete,
    Storage,
    Audio,
    Capture,
    Limit,
    MissingRoute,
    Output,
    Provider { error: xhape_voice::Error },
}

impl Error {
    /// The key of the message that says what went wrong (`voice.error.*` of the language tables).
    pub fn message_key(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or_default();
        let code = match value["code"].as_str() {
            Some("provider") => value["error"]["code"].as_str().unwrap_or("provider"),
            Some(code) => code,
            None => "provider",
        };
        format!("voice.error.{code}")
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// What the voice work holds: the provider key, the take being recorded, the job being made and
/// the audition that sounds. One lock orders them (`control`).
#[derive(Default)]
pub struct VoiceState {
    key: Mutex<Option<String>>,
    recording: Mutex<Option<recording::ActiveRecording>>,
    session_only: Mutex<bool>,
    pending: Mutex<Option<Pending>>,
    serial: AtomicU64,
    preview: Mutex<Option<xhape_engine::output::Output>>,
    control: Mutex<()>,
    preview_epoch: AtomicU64,
    voices: Mutex<std::collections::HashMap<String, String>>,
    transitioning: AtomicBool,
}

struct Pending {
    token: u64,
    unsaved: Option<Arc<Unsaved>>,
    saving: bool,
}

struct Unsaved {
    origin: xhape_project::operator::RecordingOrigin,
    extension: String,
    voice_name: Option<String>,
    snapshot: Snapshot,
    session_id: String,
    bytes: Vec<u8>,
    samples: u64,
}

/// A worker unwinding must release its reservation without losing an already received response.
struct Reservation<'a> {
    state: &'a VoiceState,
    token: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut pending = self
            .state
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if pending
            .as_ref()
            .is_some_and(|p| p.token == self.token && p.unsaved.is_none())
        {
            *pending = None;
        }
    }
}

impl VoiceState {
    fn reserve(&self) -> Result<u64> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.is_some() || self.transitioning.load(Ordering::Acquire) {
            return Err(Error::Busy);
        }
        let token = self.serial.fetch_add(1, Ordering::Relaxed) + 1;
        *pending = Some(Pending {
            token,
            unsaved: None,
            saving: false,
        });
        Ok(token)
    }

    pub(crate) fn begin_transition(&self) -> xhape_project::Result<VoiceTransition<'_>> {
        let _gate = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
            || self.transitioning.swap(true, Ordering::AcqRel)
        {
            return Err(xhape_project::ProjectError::Invalid(
                "voice work must finish and be saved before closing".into(),
            ));
        }
        invalidate_preview(self);
        Ok(VoiceTransition(self))
    }
}

/// Held while a document is replaced or closed: voice work cannot start meanwhile.
pub struct VoiceTransition<'a>(&'a VoiceState);

impl Drop for VoiceTransition<'_> {
    fn drop(&mut self) {
        self.0.transitioning.store(false, Ordering::Release);
    }
}

const MAX_VOICE_FRAMES: u64 = xhape_core::ENGINE_RATE as u64 * 3600;

fn decode_recording(bytes: Vec<u8>, extension: &str) -> Result<xhape_audio::Decoded> {
    xhape_audio::decode_limited(bytes, Some(extension), MAX_VOICE_FRAMES).map_err(|error| {
        if matches!(error, xhape_audio::AudioError::Limit) {
            Error::Limit
        } else {
            Error::Audio
        }
    })
}

fn snapshot(project: &Project, id: &str, local: Option<&str>) -> Result<Snapshot> {
    for timeline in &project.timelines {
        for track in &timeline.tracks {
            if let TrackKind::Operator { orders, .. } = &track.kind
                && let Some(order) = orders.iter().find(|o| o.id == id)
            {
                let voice = xhape_project::operator::effective_voice(project, track, local)
                    .0
                    .ok_or(Error::MissingVoice)?;
                if order.dialogue.trim().is_empty() && local != Some("recorded") {
                    return Err(Error::InvalidInput);
                }
                return Ok(Snapshot {
                    mode: order.mode,
                    synthesis_text: order.synthesis_text.clone(),
                    project: project.meta.id.clone(),
                    timeline: timeline.id.clone(),
                    order: id.into(),
                    dialogue: order.dialogue.clone(),
                    voice: voice.into(),
                    previous_asset: order.generated.as_ref().map(|g| g.asset.clone()),
                });
            }
        }
    }
    Err(Error::Obsolete)
}

impl App {
    /// Starts replacing or closing the project: fails while voice work is unsaved and keeps any
    /// more from starting until the guard drops.
    pub fn voice_transition(&self) -> xhape_project::Result<VoiceTransition<'_>> {
        self.voice.begin_transition()
    }
}

#[cfg(test)]
mod tests;
