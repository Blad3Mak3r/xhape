//! The effects of a video or text clip of the timeline: a stack as one of the VJ grid's, applied to the picture of the
//! clip from the first to the last. The ones that need the whole composition, a graph or a table of the project are
//! not for a clip.

use std::collections::HashSet;

use serde_json::{Map, Value};
use uuid::Uuid;

use super::error::{ProjectError, Result};
use super::model::VideoClip;
use super::vj_effects::{
    Effect, EffectKind, EffectSpec, MAX_EFFECTS, ParamSpec, catalog, spec_of, validate_stack,
};

/// The effects a clip can have, in the order of the catalog.
pub fn clip_effects() -> impl Iterator<Item = &'static EffectSpec> {
    catalog().iter().filter(|spec| fits_clip(spec))
}

fn fits_clip(spec: &EffectSpec) -> bool {
    let table = |param: &ParamSpec| matches!(param, ParamSpec::Lut { .. });
    !spec.composition_only && !spec.params.iter().any(table)
}

pub(crate) fn validate(clip: &VideoClip) -> Result<()> {
    for effect in &clip.effects {
        if !spec_of(&effect.kind.name()).is_ok_and(fits_clip) || !effect.modulation.is_empty() {
            return Err(ProjectError::Invalid(format!(
                "clip {} has an effect that is not for a clip of the timeline",
                clip.id
            )));
        }
    }
    // An id is only of its clip: the halves of a split keep theirs, so the picture goes on through the cut.
    validate_stack(&clip.effects, false, &mut HashSet::new())
}

fn place(clip: &VideoClip, effect: &str) -> Result<usize> {
    let found = clip.effects.iter().position(|own| own.id == effect);
    found.ok_or_else(|| ProjectError::Invalid(format!("clip {} has no such effect", clip.id)))
}

pub(crate) fn add(clip: &mut VideoClip, name: &str) -> Result<String> {
    if clip.effects.len() >= MAX_EFFECTS {
        return Err(ProjectError::Invalid(format!(
            "a clip has at most {MAX_EFFECTS} effects"
        )));
    }
    let id = Uuid::new_v4().to_string();
    clip.effects.push(Effect {
        id: id.clone(),
        bypass: false,
        solo: false,
        modulation: Default::default(),
        kind: EffectKind::default_of(name)?,
    });
    Ok(id)
}

pub(crate) fn remove(clip: &mut VideoClip, effect: &str) -> Result<()> {
    let index = place(clip, effect)?;
    clip.effects.remove(index);
    Ok(())
}

/// Moves an effect `by` places down its stack, up when negative, as far as it goes.
pub(crate) fn shift(clip: &mut VideoClip, effect: &str, by: i32) -> Result<()> {
    let index = place(clip, effect)?;
    let last = clip.effects.len() - 1;
    let to = index
        .saturating_add_signed(isize::try_from(by).unwrap_or(0))
        .min(last);
    let moved = clip.effects.remove(index);
    clip.effects.insert(to, moved);
    Ok(())
}

pub(crate) fn toggle(clip: &mut VideoClip, effect: &str) -> Result<()> {
    let index = place(clip, effect)?;
    let effect = &mut clip.effects[index];
    effect.bypass = !effect.bypass;
    Ok(())
}

/// Sets one setting of an effect, brought into its range.
pub(crate) fn set(clip: &mut VideoClip, effect: &str, param: &str, value: Value) -> Result<()> {
    let index = place(clip, effect)?;
    let settings = Map::from_iter([(param.to_owned(), value)]);
    let kind = &mut clip.effects[index].kind;
    *kind = kind.with_settings(&settings)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_ops::ItemOp;
    use crate::model::tests::{video_clip, video_project};
    use crate::session::Session;

    fn edit(session: &mut Session, op: ItemOp) -> Result<(VideoClip, Option<String>)> {
        let mut edited = session.item_edit(op)?;
        Ok((video_clip(&mut edited.state.project).clone(), edited.id))
    }

    fn add(session: &mut Session, effect: &str) -> Result<(VideoClip, Option<String>)> {
        let (id, effect) = ("cv".into(), effect.into());
        edit(session, ItemOp::AddClipEffect { id, effect })
    }

    fn session() -> Session {
        let mut session = Session::default();
        session.update(video_project()).unwrap();
        session
    }

    fn names(clip: &VideoClip) -> Vec<String> {
        clip.effects.iter().map(|e| e.kind.name()).collect()
    }

    #[test]
    fn effects_should_be_added_moved_skipped_set_and_removed() {
        let mut session = session();
        let blur = add(&mut session, "blur").unwrap().1.unwrap();
        add(&mut session, "invert").unwrap();
        let id = || "cv".to_owned();
        let effect = || blur.clone();
        let op = ItemOp::MoveClipEffect {
            id: id(),
            effect: effect(),
            by: 5,
        };
        let (clip, _) = edit(&mut session, op).unwrap();
        assert_eq!(names(&clip), ["invert", "blur"]);
        let op = ItemOp::ToggleClipEffect {
            id: id(),
            effect: effect(),
        };
        assert!(edit(&mut session, op).unwrap().0.effects[1].bypass);
        let op = ItemOp::SetClipEffect {
            id: id(),
            effect: effect(),
            param: "radius".into(),
            value: Value::from(90.0),
        };
        let (clip, _) = edit(&mut session, op).unwrap();
        let top = clip.effects[1].kind.number_range("radius").unwrap().1;
        assert_eq!(
            clip.effects[1].kind.settings()["radius"],
            f64::from(top),
            "kept in its range"
        );
        let op = ItemOp::RemoveClipEffect {
            id: id(),
            effect: effect(),
        };
        assert_eq!(names(&edit(&mut session, op).unwrap().0), ["invert"]);
    }

    #[test]
    fn effects_that_need_more_than_the_clip_should_be_refused() {
        for name in ["lut", "bloom", "feedback", "nope"] {
            assert!(add(&mut session(), name).is_err(), "{name}");
            assert!(clip_effects().all(|spec| spec.name != name), "{name}");
        }
        assert!(clip_effects().any(|spec| spec.name == "chromaKey"));
    }

    #[test]
    fn every_effect_offered_should_be_taken() {
        for spec in clip_effects() {
            assert!(add(&mut session(), spec.name).is_ok(), "{}", spec.name);
        }
    }

    #[test]
    fn a_clip_should_have_a_limit_of_effects() {
        let mut session = session();
        for _ in 0..MAX_EFFECTS {
            add(&mut session, "invert").unwrap();
        }
        assert!(add(&mut session, "invert").is_err());
    }
}
