//! Microphone takes use the same durable job and attachment path as imported speech.
use super::*;

pub(super) struct ActiveRecording {
    capture: xhape_engine::recording::Capture,
    snapshot: Snapshot,
    session_id: String,
    token: u64,
}

fn capture_error(error: xhape_engine::recording::Error) -> Error {
    match error {
        xhape_engine::recording::Error::Storage => Error::Storage,
        _ => Error::Capture,
    }
}

/// How often the recording is looked at for a change.
const STATUS_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

impl App {
    /// The microphones that can record, on the audio `driver` (the default one when `None`).
    pub fn voice_inputs(
        &self,
        driver: Option<String>,
    ) -> Result<Vec<xhape_engine::recording::Input>> {
        xhape_engine::recording::inputs(driver.as_deref()).map_err(capture_error)
    }

    /// Starts recording the microphone the preferences name as the take of the order `id`.
    pub fn voice_record_start(&self, project: Project, id: String) -> Result<()> {
        let (state, session, output) = (&self.voice, &self.session, &self.output);
        project.validate().map_err(|_| Error::InvalidInput)?;
        let snapshot = snapshot(&project, &id, Some("recorded"))?;
        let prefs = self.preferences_get().map_err(|_| Error::Storage)?;
        let mic = prefs.microphone.ok_or(Error::InvalidInput)?;
        let directory = self.paths.cache.join("microphone");
        let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
        if !transport_stopped(output) {
            return Err(Error::Stopped);
        }
        let session_id = {
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            session.ensure_editable().map_err(|_| Error::Stopped)?;
            if session.document().is_none_or(|d| d.project != project) {
                return Err(Error::Obsolete);
            }
            session.recovery_revision().0.to_owned()
        };
        let token = state.reserve()?;
        let _reservation = Reservation { state, token };
        invalidate_preview(state);
        std::fs::create_dir_all(&directory).map_err(|_| Error::Storage)?;
        let path = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile_in(&directory)
            .map_err(|_| Error::Storage)?
            .into_temp_path()
            .keep()
            .map_err(|_| Error::Storage)?;
        let capture =
            xhape_engine::recording::Capture::start(mic.driver, mic.device, mic.channel, path)
                .map_err(capture_error)?;
        *state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(ActiveRecording {
            capture,
            snapshot,
            session_id,
            token,
        });
        // The recording, rather than a short-lived worker, now owns the reservation.
        std::mem::forget(_reservation);
        Ok(())
    }

    /// Sends how the recording goes (`None` while none runs) down `sink` whenever it changes, until
    /// [`crate::watch::Watches::stop`] on `id`.
    pub fn voice_record_watch(
        &self,
        id: u32,
        sink: impl FnMut(Option<xhape_engine::recording::Status>) -> bool + Send + 'static,
    ) {
        let state = Arc::clone(&self.voice);
        let mut changes = crate::watch::Changes::default();
        self.watches.start(
            id,
            STATUS_EVERY,
            move || {
                let status = state
                    .recording
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                    .map(|r| r.capture.status());
                changes.next(status)
            },
            sink,
        );
    }

    /// Ends the recording and saves the take as a job.
    pub fn voice_record_stop(&self) -> Result<String> {
        let state = &self.voice;
        let store = self.job_store();
        let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
        let active = state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(Error::Obsolete)?;
        let _reservation = Reservation {
            state,
            token: active.token,
        };
        let bytes = active.capture.finish().map_err(capture_error)?;
        let decoded = decode_recording(bytes.clone(), "wav")?;
        let audio = Unsaved {
            origin: xhape_project::operator::RecordingOrigin::Recorded,
            extension: "wav".into(),
            voice_name: None,
            snapshot: active.snapshot,
            session_id: active.session_id,
            samples: decoded.frames() as u64,
            bytes,
        };
        drop(decoded);
        state
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .filter(|p| p.token == active.token)
            .ok_or(Error::Obsolete)?
            .unsaved = Some(Arc::new(audio));
        persist_pending(state, &store)
    }

    pub fn voice_record_cancel(&self) -> Result<()> {
        let state = &self.voice;
        let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut active) = state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            active.capture.cancel();
            let mut pending = state.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if pending.as_ref().is_some_and(|p| p.token == active.token) {
                *pending = None;
            }
        }
        Ok(())
    }

    /// Discards a recorded job that no project holds.
    pub fn voice_job_discard(&self, job_id: String) -> Result<()> {
        let store = self.job_store();
        let _gate = self
            .voice
            .control
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let job = store.read(&job_id).map_err(|_| Error::Storage)?;
        let session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let doc = session.document().ok_or(Error::Obsolete)?;
        if doc.project.meta.id != job.snapshot.project
            || job.origin != xhape_project::operator::RecordingOrigin::Recorded
            || doc.project.assets.iter().any(|a| a.id == job_id)
        {
            return Err(Error::Obsolete);
        }
        store.discard(&job_id).map_err(|_| Error::Storage)
    }
}
