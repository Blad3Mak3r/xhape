use super::*;
use crate::Event;

impl Preferences {
    /// Resolve capture destinations the same way for the preferences window and the writers.
    pub fn snapshot_folder(&self, paths: &crate::Paths) -> std::path::PathBuf {
        crate::video::snapshot::folder(
            self.snapshot_dir.as_deref(),
            dirs::picture_dir(),
            &paths.data,
        )
    }

    pub fn recordings_folder(&self, paths: &crate::Paths) -> std::path::PathBuf {
        crate::video::record::folder(
            self.recordings_dir.as_deref(),
            dirs::video_dir(),
            &paths.data,
        )
    }

    /// What the window is sent: these preferences with the keys every action has now.
    pub(super) fn sent(mut self) -> Self {
        self.keymap = xhape_project::keymap::view(&self.shortcuts);
        self
    }
}

impl App {
    fn read_preferences<T>(&self, get: impl FnOnce(&Preferences) -> T) -> T {
        let mut guard = self
            .preferences
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        get(guard.get_or_insert_with(|| load(&file(&self.paths))))
    }

    /// What the audio analysis listens to now, loading the preferences if they are not yet.
    pub fn analysis_source(&self) -> AnalysisSource {
        self.read_preferences(|prefs| prefs.analysis.clone().unwrap_or_default())
    }

    pub fn timecode_inputs(&self) -> (Option<Microphone>, Option<String>) {
        self.read_preferences(|prefs| (prefs.ltc_in.clone(), prefs.mtc_in.clone()))
    }

    pub fn preferences_get(&self) -> Result<Preferences, String> {
        Ok(self.read_preferences(Clone::clone).sent())
    }

    /// Applies `change`, saves, and announces the new preferences.
    pub fn preferences_change(&self, change: Change) -> Result<Preferences, String> {
        let path = file(&self.paths);
        let mut guard = self
            .preferences
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let current = guard.get_or_insert_with(|| load(&path));
        let mut next = current.clone();
        next.apply(change)?;
        next.warning = None;
        save(&path, &next)?;
        next.revision = current.revision + 1;
        *current = next.clone();
        drop(guard);
        let next = next.sent();
        self.events
            .emit(Event::PreferencesChanged(Box::new(next.clone())));
        Ok(next)
    }
}

/// The outputs a project resolves to with the preferences of this installation.
#[derive(Serialize)]
pub struct ResolvedOutputs {
    choices: Vec<xhape_project::routing::AudioChoice>,
    live: OutputConfig,
    edit: OutputConfig,
    audition: bool,
}

impl App {
    /// The outputs of the active timeline of `project`, live and as edited (with the audition).
    pub fn preferences_resolve(
        &self,
        project: xhape_project::Project,
    ) -> Result<ResolvedOutputs, String> {
        project.validate().map_err(|e| e.to_string())?;
        let timeline = self
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_timeline(&project)
            .map_err(|e| e.to_string())?
            .clone();
        let prefs = self.preferences_get()?;
        let audition = prefs.preview.is_some();
        Ok(ResolvedOutputs {
            choices: xhape_project::routing::choices(&project),
            live: prefs.resolve_project(&project, &timeline, false),
            edit: prefs.resolve_project(&project, &timeline, audition),
            audition,
        })
    }
}
