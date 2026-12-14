//! Auditions run on temporary outputs, independently of the show's clock and signals.
use super::{
    Error, Result, VoiceState, decode_recording, invalidate_preview, stop_preview,
    transport_stopped,
};
use crate::{App, transport::SharedOutput};
use std::sync::{Arc, PoisonError, atomic::Ordering};
use xhape_project::{Project, TrackKind};

fn preview_epoch(state: &VoiceState, output: &SharedOutput) -> Result<u64> {
    let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
    if !transport_stopped(output)
        || state.transitioning.load(Ordering::Acquire)
        || state
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    {
        return Err(Error::Stopped);
    }
    invalidate_preview(state);
    Ok(state.preview_epoch.load(Ordering::Acquire))
}

fn audition(
    state: &VoiceState,
    output: &SharedOutput,
    epoch: u64,
    decoded: xhape_audio::Decoded,
    route: xhape_project::AudioOutput,
    driver: Option<String>,
) -> Result<()> {
    let frames = decoded.frames() as u64;
    let project = Project::new("Preview", xhape_project::FrameRate::Fps25);
    let clip = xhape_engine::mixer::ClipPlayer::new(Arc::new(decoded), 0, 1.0, 0);
    let set = xhape_engine::mixer::ClipSet::new(vec![clip], vec![("preview".into(), 1.0)])
        .with_end(Some(frames));
    let config = xhape_project::OutputConfig {
        audio_routes: Vec::new(),
        track_routes: Vec::new(),
        driver,
        audio: Some(route),
        ..Default::default()
    };
    let preview = xhape_engine::output::Output::start(
        &config,
        &project.timelines[0],
        xhape_engine::mixer::Programme {
            set,
            warnings: vec![],
        },
        false,
    )
    .map_err(|_| Error::Output)?;
    let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
    if state.preview_epoch.load(Ordering::Acquire) != epoch
        || !transport_stopped(output)
        || state.transitioning.load(Ordering::Acquire)
    {
        return Err(Error::Obsolete);
    }
    preview
        .send(xhape_engine::transport::Command::Play)
        .map_err(|_| Error::Audio)?;
    *state.preview.lock().unwrap_or_else(PoisonError::into_inner) = Some(preview);
    Ok(())
}

impl App {
    /// Plays a spoken test on one of the audio outputs (`operator` when none is named).
    pub fn voice_test_output(&self, output_id: Option<String>) -> Result<()> {
        let epoch = preview_epoch(&self.voice, &self.output)?;
        let prefs = self.preferences_get().map_err(|_| Error::Storage)?;
        let route = match output_id.as_deref().unwrap_or("operator") {
            "programme" => prefs.audio.clone().or_else(|| {
                Some(xhape_project::AudioOutput {
                    device_name: String::new(),
                    channels: vec![1, 2],
                })
            }),
            "operator" => prefs.operator.clone(),
            id => prefs.audio_routes.get(id).cloned(),
        }
        .ok_or(Error::MissingRoute)?;
        audition(
            &self.voice,
            &self.output,
            epoch,
            decode_recording(
                include_bytes!("../../assets/operator-test.wav").to_vec(),
                "wav",
            )?,
            route,
            prefs.driver,
        )
    }

    /// Plays a saved job on the preview output.
    pub fn voice_job_preview(&self, job_id: String) -> Result<()> {
        let epoch = preview_epoch(&self.voice, &self.output)?;
        let prefs = self.preferences_get().map_err(|_| Error::Storage)?;
        let route = prefs
            .preview
            .or(prefs.audio)
            .unwrap_or(xhape_project::AudioOutput {
                device_name: String::new(),
                channels: vec![1, 2],
            });
        let store = self.job_store();
        let job = store.read(&job_id).map_err(|_| Error::Storage)?;
        let audio = decode_recording(
            std::fs::read(store.audio(&job_id).map_err(|_| Error::Storage)?)
                .map_err(|_| Error::Storage)?,
            &job.extension,
        )?;
        if audio.frames() as u64 != job.samples {
            return Err(Error::Audio);
        }
        audition(&self.voice, &self.output, epoch, audio, route, prefs.driver)
    }

    /// Plays the order `id` alone, as the show would, on the preview output.
    pub fn voice_preview(&self, project: Project, id: String) -> Result<()> {
        let (state, session, output) = (&self.voice, &self.session, &self.output);
        project.validate().map_err(|_| Error::InvalidInput)?;
        let epoch = preview_epoch(state, output)?;
        let session_id = session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recovery_revision()
            .0
            .to_owned();
        let prefs = self.preferences_get().map_err(|_| Error::Storage)?;
        let route = prefs
            .preview
            .or(prefs.audio)
            .unwrap_or(xhape_project::AudioOutput {
                device_name: String::new(),
                channels: vec![1, 2],
            });
        let mut timeline = project.timelines.iter().find(|t| t.tracks.iter().any(|track| matches!(&track.kind, TrackKind::Operator { orders, .. } if orders.iter().any(|o| o.id == id)))).cloned().ok_or(Error::Obsolete)?;
        timeline.timecode.start = 0;
        let mut samples = 0;
        timeline.tracks.retain_mut(|track| {
            if let TrackKind::Operator { orders, .. } = &mut track.kind {
                orders.retain(|o| o.id == id);
                if let Some(order) = orders.first_mut() {
                    order.at = 0;
                    order.alignment = xhape_project::Alignment::Start;
                    samples = order.play_samples().unwrap_or(0);
                    track.muted = false;
                    return true;
                }
            }
            false
        });
        if samples == 0 {
            return Err(Error::Audio);
        }
        let mut programme = xhape_engine::mixer::build(&project, &timeline, |a| {
            crate::audio::load(session, &self.audio, a)
        });
        if !programme.warnings.is_empty() {
            return Err(Error::Audio);
        }
        programme.set = programme.set.with_end(Some(samples));
        let config = xhape_project::OutputConfig {
            audio_routes: Vec::new(),
            track_routes: Vec::new(),
            driver: prefs.driver,
            audio: Some(route.clone()),
            operator: Some(route),
            ..Default::default()
        };
        let preview = xhape_engine::output::Output::start(&config, &timeline, programme, false)
            .map_err(|_| Error::Output)?;
        let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
        if state.preview_epoch.load(Ordering::Acquire) != epoch || !transport_stopped(output) {
            return Err(Error::Obsolete);
        }
        {
            let session = session.lock().unwrap_or_else(PoisonError::into_inner);
            if session.recovery_revision().0 != session_id
                || session
                    .document()
                    .is_none_or(|d| d.project.meta.id != project.meta.id || d.active != timeline.id)
            {
                return Err(Error::Obsolete);
            }
        }
        preview
            .send(xhape_engine::transport::Command::Play)
            .map_err(|_| Error::Audio)?;
        *state.preview.lock().unwrap_or_else(PoisonError::into_inner) = Some(preview);
        Ok(())
    }

    /// Silences the audition that sounds.
    pub fn voice_preview_stop(&self) {
        stop_preview(&self.voice);
    }
}
