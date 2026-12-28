use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    generating: bool,
    unsaved: bool,
}

impl App {
    /// Whether a voice is being generated and whether a finished one is not saved yet.
    pub fn voice_activity(&self) -> Activity {
        let pending = self
            .voice
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Activity {
            generating: pending.as_ref().is_some_and(|p| p.unsaved.is_none()),
            unsaved: pending.as_ref().is_some_and(|p| p.unsaved.is_some()),
        }
    }

    /// The megabytes the decoded audio cache holds, after emptying it when `clear`.
    pub fn voice_cache(&self, clear: bool) -> String {
        if clear {
            self.audio.clear();
        }
        format!(
            "{:.1}",
            self.audio.retained_bytes() as f64 / (1024.0 * 1024.0)
        )
    }

    /// Pins the voice of this installation to the project, for the tracks that inherit one.
    pub fn operator_freeze(&self, project: Project) -> Result<ProjectState> {
        project.validate().map_err(|_| Error::InvalidInput)?;
        let local = self.local_voice()?;
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project).map_err(|_| Error::Obsolete)?;
        session
            .change(|project, _| xhape_project::operator::freeze_voices(project, local.as_deref()))
            .map_err(|_| Error::MissingVoice)
    }
}
