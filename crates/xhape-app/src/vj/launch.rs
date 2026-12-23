use super::*;
use crate::App;

impl App {
    /// Where `clip` is, 0 to 1 of its video, for the picture of a new thumbnail: in the preview when it is there, as
    /// that is what the operator looks at, else where the grid plays it, else its start. Changes nothing on air.
    pub fn vj_clip_place(&self, clip: &str) -> Result<f32> {
        if let Some(place) = self.video_output().preview_place(self, clip) {
            return Ok(place as f32);
        }
        let mut place = None;
        let state = play(self, |_, vj, _| {
            let (_, found) = vj
                .find_clip(clip)
                .ok_or_else(|| ProjectError::Invalid(format!("no clip {clip}")))?;
            place = Some(found.region.start);
            Ok(())
        })?;
        Ok(state
            .playing
            .iter()
            .find(|playing| playing.clip == clip)
            .and_then(|playing| playing.position)
            .map(|position| position as f32)
            .or(place)
            .unwrap_or(0.0))
    }

    /// Plays a clip of the grid on its layer from its first frame; a playing clip starts again.
    pub fn vj_launch(&self, clip: &str) -> Result<GridState> {
        play(self, |play, vj, now| {
            if play.request_clip(vj, clip, now) {
                Ok(())
            } else {
                Err(ProjectError::Invalid(format!("no clip {clip}")))
            }
        })
    }

    /// Moves the playhead of the clip playing on a layer to `position`, a fraction of the clip's
    /// length (brought into its region), as the hand scrubs.
    pub fn vj_scrub(&self, layer: &str, position: f64) -> Result<GridState> {
        if !position.is_finite() {
            return Err(ProjectError::Invalid("a position is a number".into()));
        }
        play(self, |play, _, now| {
            if play.scrub(layer, position.clamp(0.0, 1.0), now) {
                Ok(())
            } else {
                Err(ProjectError::Invalid(format!("no clip plays on {layer}")))
            }
        })
    }

    /// Seeks the named clip, launching it if necessary, never scrubbing a different clip on its layer.
    pub fn vj_seek_clip(&self, clip: &str, position: f64) -> Result<GridState> {
        if !position.is_finite() {
            return Err(ProjectError::Invalid("a position is a number".into()));
        }
        play(self, |play, vj, now| {
            play.seek_clip(vj, clip, position.clamp(0.0, 1.0), now)
                .ok_or_else(|| ProjectError::Invalid(format!("no clip {clip}")))
        })
    }

    /// Jumps to cue number `index` (0 to 7) of a clip: the clip's playhead moves there if it plays,
    /// and the clip is launched there if it does not.
    pub fn vj_cue(&self, clip: &str, index: usize) -> Result<GridState> {
        play(self, |play, vj, now| {
            play.cue(vj, clip, index, now).ok_or_else(|| {
                ProjectError::Invalid(format!("clip {clip} has no cue {}", index + 1))
            })
        })
    }

    /// Lets go of a clip: one triggered as a piano key stops.
    pub fn vj_release(&self, clip: &str) -> Result<GridState> {
        play(self, |play, vj, now| {
            if play.release(vj, clip, now) {
                Ok(())
            } else {
                Err(ProjectError::Invalid(format!("no clip {clip}")))
            }
        })
    }

    /// Launches every clip of a column; the deck layers without a clip in it stop, global layers
    /// play on.
    pub fn vj_launch_column(&self, column: &str) -> Result<GridState> {
        play(self, |play, vj, now| {
            if play.request_column(vj, column, None, now) {
                Ok(())
            } else {
                Err(ProjectError::Invalid(format!("no column {column}")))
            }
        })
    }

    /// Launches the clips of a column on the layers of a group only, as the group's own column
    /// trigger.
    pub fn vj_launch_group_column(&self, group: &str, column: &str) -> Result<GridState> {
        play(self, |play, vj, now| {
            if play.request_column(vj, column, Some(group), now) {
                Ok(())
            } else {
                Err(ProjectError::Invalid(format!(
                    "no group {group} or column {column}"
                )))
            }
        })
    }

    /// Stops a layer, or every layer without one.
    pub fn vj_stop(&self, layer: Option<&str>) -> Result<GridState> {
        play(self, |play, vj, now| {
            play.stop(vj, layer, now);
            Ok(())
        })
    }

    /// Stops the layers of a group, those of the groups inside it included.
    pub fn vj_stop_group(&self, group: &str) -> Result<GridState> {
        play(self, |play, vj, now| {
            for layer in vj.group_layers(group) {
                play.stop(vj, Some(&layer.id), now);
            }
            Ok(())
        })
    }

    /// Moves the crossfader: 0 is all side A, 1 all side B.
    pub fn vj_crossfader(&self, position: f32) -> Result<GridState> {
        play(self, |play, _, _| {
            play.set_crossfader(position);
            Ok(())
        })
    }

    /// Puts the crossfader back in the middle.
    pub fn vj_crossfader_reset(&self) -> Result<GridState> {
        play(self, |play, _, _| {
            play.set_crossfader(GridPlay::CROSSFADER_DEFAULT);
            Ok(())
        })
    }

    /// Moves the composition master, leaving individual layer levels untouched.
    pub fn vj_master(&self, value: f32) -> Result<GridState> {
        play(self, |play, _, _| {
            play.set_master(value);
            Ok(())
        })
    }

    /// Blacks out the composition's picture or restores it, without stopping its playback.
    pub fn vj_toggle_blackout(&self) -> Result<GridState> {
        play(self, |play, _, _| {
            play.set_blackout(None);
            Ok(())
        })
    }
}
