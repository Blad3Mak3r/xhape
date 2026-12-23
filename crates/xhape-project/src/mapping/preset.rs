//! A portable copy of the output mapping and its display assignments.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{
    Composition, Fixture, VideoScreen, link_fixtures, used_fixtures, validate_fixtures,
    validate_screens,
};
use crate::{Project, ProjectError, Result, ShowOutputs};

const VERSION: u32 = 1;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPreset {
    version: u32,
    composition: Option<Composition>,
    screens: Vec<VideoScreen>,
    /// The fixtures the slices use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fixtures: Vec<Fixture>,
}

impl OutputPreset {
    pub fn from_output(output: &ShowOutputs) -> Self {
        Self {
            version: VERSION,
            composition: output.composition,
            screens: output.screens.clone(),
            fixtures: used_fixtures(&output.fixtures, &output.screens),
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        let preset: Self = serde_json::from_slice(&crate::limits::read_document(path)?)
            .map_err(crate::vj_presets::invalid)?;
        preset.validate()?;
        Ok(preset)
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(crate::vj_presets::invalid)?;
        crate::vj_presets::write_atomic(path, &bytes)
    }

    pub fn apply(self, project: &mut Project) -> Result<()> {
        self.validate()?;
        let mut screens = self.screens;
        for slice in screens.iter_mut().flat_map(|screen| &mut screen.slices) {
            let card = &mut slice.test_card;
            if !card.logo.is_empty() && !project.videos.iter().any(|asset| asset.id == card.logo) {
                card.logo.clear();
                card.show_logo = false;
            }
        }
        project.output.composition = self.composition;
        project.output.screens = screens;
        // A fixture the show already has stays as the show has it.
        for fixture in self.fixtures {
            if !project.output.fixtures.iter().any(|f| f.id == fixture.id) {
                project.output.fixtures.push(fixture);
            }
        }
        link_fixtures(&project.output.fixtures, &mut project.output.screens);
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.version != VERSION {
            return Err(ProjectError::Invalid(format!(
                "unsupported video output preset version {}",
                self.version
            )));
        }
        if let Some(size) = self.composition {
            size.validate()?;
        }
        validate_fixtures(&self.fixtures)?;
        validate_screens(&self.screens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Session, mapping::MAIN_SCREEN};
    use xhape_core::FrameRate;

    #[test]
    fn output_preset_should_round_trip_and_replace_only_video_output() {
        let mut session = Session::default();
        let mut source = session.new_project("Source", FrameRate::Fps25);
        source.output.composition = Some(Composition::parse("1600", "800").unwrap());
        let screen = super::super::screen_mut(&mut source.output.screens, MAIN_SCREEN).unwrap();
        screen.display = Some("Projector".into());
        screen.fullscreen = Some(false);
        super::super::apply(&mut screen.slices, super::super::MappingOp::Add, || {
            "slice".into()
        })
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stage.xhapeoutput");
        let preset = OutputPreset::from_output(&source.output);
        preset.write(&path).unwrap();
        let imported = OutputPreset::read(&path).unwrap();
        assert_eq!(imported, preset);

        let mut target = session.new_project("Target", FrameRate::Fps25);
        let mut expected = target.clone();
        expected.output.composition = source.output.composition;
        expected.output.screens = source.output.screens;
        imported.apply(&mut target).unwrap();
        assert_eq!(target, expected);
    }

    #[test]
    fn unsupported_preset_should_leave_project_unchanged() {
        let mut project = Session::default().new_project("Target", FrameRate::Fps25);
        let mut preset = OutputPreset::from_output(&project.output);
        preset.version += 1;
        let before = project.clone();
        assert!(preset.apply(&mut project).is_err());
        assert_eq!(project, before);
    }
}
