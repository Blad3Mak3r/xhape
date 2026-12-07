use super::*;

impl App {
    pub(super) fn local_voice(&self) -> Result<Option<String>> {
        self.preferences_get()
            .map(|p| p.voice)
            .map_err(|_| Error::Storage)
    }

    pub fn operator_views(&self, project: Project) -> Result<Vec<VoiceView>> {
        project.validate().map_err(|_| Error::InvalidInput)?;
        Ok(xhape_project::operator::views(
            &project,
            self.local_voice()?.as_deref(),
        ))
    }

    pub fn operator_edit(&self, project: Project, op: OperatorOp) -> Result<ProjectState> {
        project.validate().map_err(|_| Error::InvalidInput)?;
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.sync(project).map_err(|_| Error::Obsolete)?;
        session.operator_edit(op).map_err(|_| Error::InvalidInput)
    }

    pub fn operator_preflight(&self, project: Project) -> Result<xhape_engine::preflight::Report> {
        if !transport_stopped(&self.output) {
            return Err(Error::Stopped);
        }
        project.validate().map_err(|_| Error::InvalidInput)?;
        let prefs = self.preferences_get().map_err(|_| Error::Storage)?;
        let session = &self.session;
        let mut routes = std::collections::HashMap::new();
        for timeline in &project.timelines {
            let resolved = prefs.resolve_project(&project, timeline, false);
            for bus in &resolved.audio_routes {
                let mut config = resolved.clone();
                config.operator = bus.route.clone();
                routes
                    .entry(bus.id.clone())
                    .or_insert_with(|| xhape_engine::preflight::probe(&config));
            }
        }
        let mut checked = std::collections::HashMap::new();
        let mut report = xhape_engine::preflight::check_routes(
            &project,
            prefs.voice.as_deref(),
            |_, track| {
                xhape_project::routing::target(track)
                    .and_then(|id| routes.get(id))
                    .copied()
                    .unwrap_or(xhape_engine::preflight::RouteCheck {
                        available: false,
                        ltc_conflict: false,
                    })
            },
            |asset| {
                *checked.entry(asset.id.clone()).or_insert_with(|| {
                    let bytes = session
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .asset_bytes(asset)
                        .ok()?;
                    let extension = std::path::Path::new(&asset.file)
                        .extension()
                        .and_then(|e| e.to_str())?;
                    Some(decode_recording(bytes, extension).ok()?.frames() as u64)
                })
            },
        );
        // Cue tracks and timecode outputs are the same for every timeline; the output config only
        // varies per timeline in its audio routes.
        let output = prefs.resolve(&project.output, false);
        let hardware = xhape_engine::preflight::Hardware::scan(output.driver.as_deref());
        report.extend(xhape_engine::preflight::check_hardware(
            &project, &output, &hardware,
        ));
        let uses_video = project.timelines.iter().any(|timeline| {
            timeline.tracks.iter().any(|track| {
                matches!(&track.kind, xhape_project::TrackKind::Video { clips } if !clips.is_empty())
            })
        });
        // A screen on a display that is not connected is reported first; otherwise whether any
        // screen opens at all.
        let chosen: Vec<String> = xhape_project::mapping::screens(&project.output.screens)
            .into_iter()
            .filter(|screen| screen.enabled)
            .filter_map(|screen| screen.display)
            .collect();
        let missing = chosen.iter().find(|id| !self.hooks().display_connected(id));
        report.check_video(
            uses_video,
            missing.or(chosen.first()).map(String::as_str),
            missing.is_none(),
        );
        Ok(report)
    }
}
