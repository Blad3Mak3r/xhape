use super::*;

pub(super) fn transport_stopped(output: &SharedOutput) -> bool {
    !crate::transport::is_playing(output)
        && crate::transport::snapshot(output).is_none_or(|(position, _)| {
            position.state == xhape_engine::transport::TransportState::Stopped
        })
}

pub(super) fn invalidate_preview(state: &VoiceState) {
    state.preview_epoch.fetch_add(1, Ordering::AcqRel);
    let previous = state
        .preview
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    drop(previous);
}

pub(super) fn stop_preview(state: &VoiceState) {
    let _gate = state.control.lock().unwrap_or_else(PoisonError::into_inner);
    invalidate_preview(state);
}

impl VoiceState {
    /// Sends a transport command to the running output. A take being recorded holds `Play` back,
    /// and any audition is silenced first.
    pub(crate) fn send_transport(
        &self,
        output: &SharedOutput,
        command: xhape_engine::transport::Command,
    ) -> std::result::Result<(), xhape_engine::output::OutputError> {
        let _gate = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(command, xhape_engine::transport::Command::Play)
            && self
                .recording
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        {
            return Err(xhape_engine::output::OutputError::Recording);
        }
        invalidate_preview(self);
        crate::transport::send(output, command)
    }

    /// Sends a command to the show that runs, with the same gate as [`Self::send_transport`].
    pub(crate) fn send_show(
        &self,
        output: &SharedOutput,
        command: xhape_engine::show::ShowCommand,
    ) -> std::result::Result<(), xhape_engine::output::OutputError> {
        let _gate = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if self
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
        {
            return Err(xhape_engine::output::OutputError::Recording);
        }
        invalidate_preview(self);
        crate::transport::show_send(output, command)
    }
}
