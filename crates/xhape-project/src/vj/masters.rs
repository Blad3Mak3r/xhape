//! Master colours: named colours of the show that any colour field can follow. A field follows one by holding
//! `@master:<id>` where it would hold `#rrggbb`; changing the master changes every field that follows it. The
//! stored grid keeps the references; what the output draws is [`resolved`], with each one replaced by its colour.

use std::borrow::Cow;

use super::*;
use crate::generator::rgb;

/// Most master colours a grid has.
pub const MAX_MASTERS: usize = 16;

/// What a colour field holds, in place of `#rrggbb`, to follow the master `id`.
const PREFIX: &str = "@master:";

/// A named colour that fields follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterColour {
    pub id: String,
    /// 1 to [`MAX_CLIP_NAME`] characters.
    pub name: String,
    /// `#rrggbb`.
    pub colour: String,
}

/// What a field holds to follow the master `id`.
pub fn reference(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// The id of the master a field's text follows, or none when it is a plain colour.
pub fn followed(text: &str) -> Option<&str> {
    text.strip_prefix(PREFIX).filter(|id| !id.is_empty())
}

/// Whether `text` is a colour a field can hold: `#rrggbb`, or the reference to a master.
pub fn is_colour(text: &str) -> bool {
    rgb(text).is_some() || followed(text).is_some()
}

impl Vj {
    /// The master colour `id`.
    pub fn master(&self, id: &str) -> Option<&MasterColour> {
        self.master_colours.iter().find(|master| master.id == id)
    }

    /// The colour a field's text stands for: itself, or the colour of the master it follows (white when that
    /// master is gone).
    pub fn colour_of<'a>(&'a self, text: &'a str) -> &'a str {
        match followed(text) {
            Some(id) => self.master(id).map_or("#ffffff", |m| m.colour.as_str()),
            None => text,
        }
    }
}

/// Replaces each text that follows a master by `swap(id)`, anywhere in the grid.
fn replace(value: &mut serde_json::Value, swap: &dyn Fn(&str) -> Option<String>) {
    match value {
        serde_json::Value::String(text) => {
            if let Some(next) = followed(text).and_then(swap) {
                *text = next;
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|item| replace(item, swap)),
        serde_json::Value::Object(map) => map.values_mut().for_each(|item| replace(item, swap)),
        _ => {}
    }
}

fn rewritten(vj: &Vj, swap: &dyn Fn(&str) -> Option<String>) -> Option<Vj> {
    let mut value = serde_json::to_value(vj).ok()?;
    replace(&mut value, swap);
    serde_json::from_value(value).ok()
}

/// `vj` with every field that follows a master holding its colour; `vj` itself, borrowed, when it has none.
pub fn resolved(vj: &Vj) -> Cow<'_, Vj> {
    if vj.master_colours.is_empty() {
        return Cow::Borrowed(vj);
    }
    let swap = |id: &str| Some(vj.colour_of(&reference(id)).to_owned());
    // The masters stay, so the copy still lists them.
    rewritten(vj, &swap).map_or(Cow::Borrowed(vj), Cow::Owned)
}

fn master_mut<'a>(vj: &'a mut Vj, id: &str) -> Result<&'a mut MasterColour> {
    vj.master_colours
        .iter_mut()
        .find(|master| master.id == id)
        .ok_or_else(|| ProjectError::Invalid(format!("no master colour {id}")))
}

fn checked(name: &str, colour: &str) -> Result<()> {
    check_name(Some(name))?;
    if rgb(colour).is_none() {
        return Err(ProjectError::Invalid(
            "a master colour must look like #rrggbb".into(),
        ));
    }
    Ok(())
}

pub(super) fn add(vj: &mut Vj, id: String, name: String, colour: String) -> Result<()> {
    checked(&name, &colour)?;
    if vj.master_colours.len() >= MAX_MASTERS {
        return Err(ProjectError::Invalid(format!(
            "a grid has at most {MAX_MASTERS} master colours"
        )));
    }
    vj.master_colours.push(MasterColour { id, name, colour });
    Ok(())
}

pub(super) fn set(vj: &mut Vj, id: &str, colour: String) -> Result<()> {
    let master = master_mut(vj, id)?;
    checked(&master.name, &colour)?;
    master.colour = colour;
    Ok(())
}

pub(super) fn rename(vj: &mut Vj, id: &str, name: String) -> Result<()> {
    let master = master_mut(vj, id)?;
    checked(&name, &master.colour)?;
    master.name = name;
    Ok(())
}

/// Removes a master; each field that followed it keeps the colour it had.
pub(super) fn remove(vj: &mut Vj, id: &str) -> Result<()> {
    let colour = master_mut(vj, id)?.colour.clone();
    vj.master_colours.retain(|master| master.id != id);
    let gone = id.to_owned();
    let swap = move |at: &str| (at == gone).then(|| colour.clone());
    *vj = rewritten(vj, &swap)
        .ok_or_else(|| ProjectError::Invalid("the grid could not be rewritten".into()))?;
    Ok(())
}

/// Checks that every field that follows a master follows one that exists.
pub(super) fn validate(vj: &Vj) -> Result<()> {
    let mut seen = HashSet::new();
    for master in &vj.master_colours {
        checked(&master.name, &master.colour)?;
        if !seen.insert(master.id.as_str()) {
            return Err(ProjectError::Invalid(format!(
                "master colour id {} is used twice",
                master.id
            )));
        }
    }
    Ok(())
}
