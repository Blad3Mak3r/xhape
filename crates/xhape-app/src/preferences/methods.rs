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

/// Looks for NDI sources on the computers at `addresses` too. Text that is not addresses, which only
/// a file edited by hand holds, is none.
fn look_for_ndi(addresses: &str) {
    xhape_ndi::look_at(&xhape_ndi::addresses(addresses).unwrap_or_default());
}

fn use_network(interface: Option<NetworkInterface>) {
    match &interface {
        Some(NetworkInterface { name, address }) => {
            log::info!("Art-Net and sACN leave by {name} ({address})");
        }
        None => log::info!("Art-Net and sACN leave by the interface the system chooses"),
    }
    xhape_engine::network::choose(interface);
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

    /// Sends the lights by the interface the user chose, and looks for NDI sources where the user
    /// said, from the start.
    pub(crate) fn restore_network(&self) {
        look_for_ndi(&self.read_preferences(|prefs| prefs.ndi_addresses.clone()));
        if let Some(interface) = self.read_preferences(|prefs| prefs.lighting_network.clone()) {
            use_network(Some(interface));
        }
    }

    pub fn preferences_get(&self) -> Result<Preferences, String> {
        Ok(self.read_preferences(Clone::clone).sent())
    }

    /// Applies `change`, saves, and announces the new preferences.
    pub fn preferences_change(&self, change: Change) -> Result<Preferences, String> {
        let path = file(&self.paths);
        // A change of a route asks the audio driver for its devices, which can take seconds, and every window reads the
        // preferences: it is made on a copy, again when another change came first.
        let (mut guard, mut next) = loop {
            let read = self.read_preferences(Clone::clone);
            let revision = read.revision;
            let mut next = read;
            next.apply(change.clone())?;
            let guard = self
                .preferences
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if guard.as_ref().is_some_and(|now| now.revision == revision) {
                break (guard, next);
            }
        };
        let current = guard.get_or_insert_with(|| load(&path));
        next.warning = None;
        save(&path, &next)?;
        next.revision = current.revision + 1;
        if next.lighting_network != current.lighting_network {
            use_network(next.lighting_network.clone());
        }
        if next.ndi_addresses != current.ndi_addresses {
            look_for_ndi(&next.ndi_addresses);
        }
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
