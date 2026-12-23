//! Layer groups of the VJ grid, as Resolume's: a group holds layers that are next to each other in
//! the drawing order. Its layers are mixed together over a clear picture first, as if they were a
//! composition of their own, and that picture is then mixed with the layers below like a layer's
//! is, by the group's opacity, master and blend, after the group's own effects.
//!
//! A group can be in another ([`Group::parent`]), at most [`MAX_GROUP_DEPTH`] deep, and is mixed there like one of its
//! layers. A group is never without a layer in it or in the groups inside it. A layer names the innermost group it is
//! in ([`Layer::group`]); [`Vj::groups`] lists them bottom first and each before those inside it, which
//! [`Vj::tidy_groups`] keeps true after every edit.
//!
//! Global layers can be in a group like any other: they keep their clips in slots, and a group's
//! column launch leaves them alone as a column's does.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::serde_util::{full, is_false, is_full};
use crate::vj::{Blend, Layer, MAX_LAYERS, Vj, check_name};
use crate::vj_effects::{Effect, validate_stack};
use crate::vj_modulation::Modulation;
use crate::{ProjectError, Result};

/// Most groups a grid has: each holds a layer.
pub const MAX_GROUPS: usize = MAX_LAYERS;

/// Most groups one inside the other, the outermost included.
pub const MAX_GROUP_DEPTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    /// The group this one is in; absent is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Absent is the group's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Scales the picture and the sound of every layer of the group, 0 to 1; absent is 1.
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub master: f32,
    /// How much the group's picture covers the layers below, 0 to 1; absent is 1.
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub opacity: f32,
    /// How the group's picture mixes with the layers below; absent is [`Blend::Alpha`].
    #[serde(default, skip_serializing_if = "Blend::is_alpha")]
    pub blend: Blend,
    /// A mixer graph the group is mixed with in place of [`Self::blend`]; absent is the blend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixer: Option<crate::vj::LayerMixer>,
    /// The group shows and sounds nothing, though its layers keep playing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypass: bool,
    /// Soloed: while any layer or group is, only the soloed ones show; a soloed group shows all
    /// its layers.
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// Folded to its header on the grid.
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    /// Drawn on the picture the group's layers make together, the first applied first. Not the
    /// kinds that only work on the composition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// Blend from the stack input (0) to its processed output (1).
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub effects_wet: f32,
    /// The modulation of the group's master and opacity, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modulation: BTreeMap<String, Modulation>,
}

impl Group {
    pub(crate) fn new(id: String) -> Self {
        Self {
            id,
            parent: None,
            name: None,
            master: 1.0,
            opacity: 1.0,
            blend: Blend::Alpha,
            mixer: None,
            bypass: false,
            solo: false,
            collapsed: false,
            effects: Vec::new(),
            effects_wet: 1.0,
            modulation: BTreeMap::new(),
        }
    }
}

impl Vj {
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub(crate) fn group_mut(&mut self, id: &str) -> Result<&mut Group> {
        self.groups
            .iter_mut()
            .find(|group| group.id == id)
            .ok_or_else(|| ProjectError::Invalid(format!("no group {id}")))
    }

    /// The group `layer` is in, the innermost one.
    pub fn group_of(&self, layer: &Layer) -> Option<&Group> {
        self.group(layer.group.as_deref()?)
    }

    /// The group `id` and those it is in, the innermost first.
    pub fn group_chain<'a>(&'a self, id: Option<&str>) -> impl Iterator<Item = &'a Group> {
        // A chain is no longer than the groups there are, which ends one that a bad file closes on itself.
        std::iter::successors(id.and_then(|id| self.group(id)), |group| {
            self.group(group.parent.as_deref()?)
        })
        .take(self.groups.len())
    }

    /// Whether the group `inner` is `outer`, or inside it at any depth.
    pub fn group_within(&self, inner: Option<&str>, outer: &str) -> bool {
        self.group_chain(inner).any(|group| group.id == outer)
    }

    /// The layers of `group` and of the groups inside it, bottom first.
    pub fn group_layers<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a Layer> {
        self.layers
            .iter()
            .filter(move |layer| self.group_within(layer.group.as_deref(), group))
    }

    /// How many groups `group` is in, itself included.
    fn depth(&self, group: Option<&str>) -> usize {
        self.group_chain(group).count()
    }

    /// The groups `layer` is in, the outermost first.
    fn path(&self, layer: &Layer) -> Vec<String> {
        let mut path: Vec<String> = self
            .group_chain(layer.group.as_deref())
            .map(|group| group.id.clone())
            .collect();
        path.reverse();
        path
    }

    /// Whether any layer or group is soloed.
    pub fn any_solo(&self) -> bool {
        self.layers.iter().any(|layer| layer.solo) || self.groups.iter().any(|group| group.solo)
    }

    /// Whether the solos let `layer` show: nothing is soloed, or it is, or a group it is in is.
    pub fn solo_lets(&self, layer: &Layer) -> bool {
        !self.any_solo()
            || layer.solo
            || self
                .group_chain(layer.group.as_deref())
                .any(|group| group.solo)
    }

    /// Brings the groups back to what they must be after an edit: a layer of a group that is gone
    /// is in none and so is a group whose parent is gone, the layers of a group gather where its
    /// lowest one is (in their order), a group without layers goes, and the groups are listed bottom
    /// first, each before those inside it.
    pub(crate) fn tidy_groups(&mut self) {
        if self.groups.is_empty() && self.layers.iter().all(|layer| layer.group.is_none()) {
            return;
        }
        let known: HashSet<String> = self.groups.iter().map(|g| g.id.clone()).collect();
        let gone = |id: &Option<String>| id.as_ref().is_some_and(|id| !known.contains(id));
        for layer in &mut self.layers {
            if gone(&layer.group) {
                layer.group = None;
            }
        }
        for group in &mut self.groups {
            if gone(&group.parent) {
                group.parent = None;
            }
        }
        let paths: Vec<Vec<String>> = self.layers.iter().map(|layer| self.path(layer)).collect();
        let mut order = Vec::with_capacity(paths.len());
        gather(&paths, (0..paths.len()).collect(), 0, &mut order);
        let mut old: Vec<Option<Layer>> = std::mem::take(&mut self.layers)
            .into_iter()
            .map(Some)
            .collect();
        self.layers = order.iter().filter_map(|at| old[*at].take()).collect();
        let place = |group: &Group| {
            order.iter().enumerate().find_map(|(at, layer)| {
                let depth = paths[*layer].iter().position(|id| *id == group.id)?;
                Some((at, depth))
            })
        };
        self.groups.retain(|group| place(group).is_some());
        self.groups.sort_by_key(place);
    }
}

/// Puts `layers` (places in `paths`, the groups each is in from the outermost) into `order`, those of one group of
/// level `depth` together where its first one is, and so inside each group.
fn gather(paths: &[Vec<String>], layers: Vec<usize>, depth: usize, order: &mut Vec<usize>) {
    let mut left = layers;
    while let Some(&first) = left.first() {
        match paths[first].get(depth) {
            None => {
                order.push(first);
                left.remove(0);
            }
            Some(group) => {
                let (inside, rest) = left
                    .into_iter()
                    .partition(|at| paths[*at].get(depth) == Some(group));
                gather(paths, inside, depth + 1, order);
                left = rest;
            }
        }
    }
}

fn no_group(id: &str) -> ProjectError {
    ProjectError::Invalid(format!("no group {id}"))
}

fn too_deep() -> ProjectError {
    ProjectError::Invalid(format!(
        "groups go at most {MAX_GROUP_DEPTH} deep, one inside the other"
    ))
}

/// A new group of `layers`, which leave the groups they were in. It is made in the innermost group they all share.
pub(crate) fn group_layers(vj: &mut Vj, layers: &[String], id: String) -> Result<()> {
    let wanted: HashSet<&str> = layers.iter().map(String::as_str).collect();
    if wanted.is_empty() {
        return Err(ProjectError::Invalid("a group needs a layer".into()));
    }
    if let Some(missing) = wanted
        .iter()
        .find(|id| !vj.layers.iter().any(|layer| layer.id == **id))
    {
        return Err(ProjectError::Invalid(format!("no layer {missing}")));
    }
    if vj.groups.len() >= MAX_GROUPS {
        return Err(ProjectError::Invalid(format!(
            "a grid has at most {MAX_GROUPS} groups"
        )));
    }
    let mut paths = vj
        .layers
        .iter()
        .filter(|layer| wanted.contains(layer.id.as_str()))
        .map(|layer| vj.path(layer));
    let mut shared = paths.next().unwrap_or_default();
    for path in paths {
        let same = shared.iter().zip(&path).take_while(|(a, b)| a == b).count();
        shared.truncate(same);
    }
    if shared.len() >= MAX_GROUP_DEPTH {
        return Err(too_deep());
    }
    for layer in &mut vj.layers {
        if wanted.contains(layer.id.as_str()) {
            layer.group = Some(id.clone());
        }
    }
    vj.groups.push(Group {
        parent: shared.pop(),
        ..Group::new(id)
    });
    Ok(())
}

/// A new group with only `group` in it, in the place it had.
pub(crate) fn wrap_group(vj: &mut Vj, group: &str, id: String) -> Result<()> {
    let parent = vj
        .group(group)
        .ok_or_else(|| no_group(group))?
        .parent
        .clone();
    if vj.groups.len() >= MAX_GROUPS {
        return Err(ProjectError::Invalid(format!(
            "a grid has at most {MAX_GROUPS} groups"
        )));
    }
    if !group_wraps(vj, group) {
        return Err(too_deep());
    }
    vj.group_mut(group)?.parent = Some(id.clone());
    vj.groups.push(Group {
        parent,
        ..Group::new(id)
    });
    Ok(())
}

/// How many groups deep `group` goes, itself included.
fn height(vj: &Vj, group: &str) -> usize {
    let own = vj.depth(Some(group));
    vj.groups
        .iter()
        .filter(|inner| vj.group_within(Some(&inner.id), group))
        .map(|inner| vj.depth(Some(&inner.id)) + 1 - own)
        .max()
        .unwrap_or(1)
}

/// Whether `group` can go in `parent`: not in itself or in one inside it, and not too deep.
pub fn group_fits(vj: &Vj, group: &str, parent: &str) -> bool {
    !vj.group_within(Some(parent), group)
        && vj.depth(Some(parent)) + height(vj, group) <= MAX_GROUP_DEPTH
}

/// Whether a group can be made around `group` without going too deep.
pub fn group_wraps(vj: &Vj, group: &str) -> bool {
    vj.depth(Some(group)) + height(vj, group) <= MAX_GROUP_DEPTH
}

/// Puts `group`, with all it holds, on top of what is in `parent`, or in none: just over the group it leaves. A group
/// it leaves without a layer goes.
pub(crate) fn group_into(vj: &mut Vj, group: &str, parent: Option<String>) -> Result<()> {
    let old = vj
        .group(group)
        .ok_or_else(|| no_group(group))?
        .parent
        .clone();
    if old == parent {
        return Ok(());
    }
    if let Some(parent) = &parent {
        vj.group(parent).ok_or_else(|| no_group(parent))?;
        if vj.group_within(Some(parent), group) {
            return Err(ProjectError::Invalid(
                "a group cannot go inside itself".into(),
            ));
        }
        if !group_fits(vj, group, parent) {
            return Err(too_deep());
        }
    }
    let own: HashSet<String> = vj.group_layers(group).map(|l| l.id.clone()).collect();
    // Over which layers it goes: those of the group it joins, or of the outermost one it leaves.
    let beside = match (&parent, &old) {
        (Some(parent), _) => Some(parent.clone()),
        (None, Some(old)) => vj.group_chain(Some(old)).last().map(|g| g.id.clone()),
        (None, None) => None,
    };
    let beside: HashSet<String> = beside
        .iter()
        .flat_map(|id| vj.group_layers(id))
        .map(|l| l.id.clone())
        .collect();
    let (moved, mut rest): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut vj.layers)
        .into_iter()
        .partition(|l| own.contains(&l.id));
    let to = rest
        .iter()
        .rposition(|l| beside.contains(&l.id))
        .map_or(rest.len(), |top| top + 1);
    rest.splice(to..to, moved);
    vj.layers = rest;
    vj.group_mut(group)?.parent = parent;
    Ok(())
}

/// Puts `layer` in `group` (or none): on top of the group's layers unless `to` is given. `empty`
/// is the id of the layer that takes the place of the last one of the group it leaves.
pub(crate) fn layer_group(
    vj: &mut Vj,
    layer: &str,
    group: Option<String>,
    to: Option<usize>,
    empty: String,
) -> Result<()> {
    let at = vj
        .layers
        .iter()
        .position(|l| l.id == layer)
        .ok_or_else(|| ProjectError::Invalid(format!("no layer {layer}")))?;
    if let Some(group) = &group
        && vj.group(group).is_none()
    {
        return Err(ProjectError::Invalid(format!("no group {group}")));
    }
    let old = vj.layers[at].group.clone();
    if old == group && to.is_none() {
        return Ok(());
    }
    let mut moved = vj.layers.remove(at);
    moved.group.clone_from(&group);
    let top_of = |vj: &Vj, group: &str| {
        vj.layers
            .iter()
            .rposition(|l| vj.group_within(l.group.as_deref(), group))
            .map(|top| top + 1)
    };
    // Out of every group is over the outermost one it was in.
    let outermost = vj.group_chain(old.as_deref()).last().map(|g| g.id.clone());
    let place = match (to, &group) {
        (Some(to), _) => Some(to.min(vj.layers.len())),
        (None, Some(group)) => top_of(vj, group),
        (None, None) => outermost.and_then(|id| top_of(vj, &id)),
    };
    let place = place.unwrap_or_else(|| at.min(vj.layers.len()));
    vj.layers.insert(place, moved);
    // As in Resolume, a group is never empty: its last layer leaves an empty one in its place.
    if let Some(old) = old
        && vj.group_layers(&old).next().is_none()
        && vj.layers.len() < MAX_LAYERS
    {
        let mut fresh = Layer::new(empty, false);
        fresh.group = Some(old);
        vj.layers.insert(at.min(vj.layers.len()), fresh);
    }
    Ok(())
}

/// Moves `group` past the layer or the whole group next to it, up the grid or down; at the end of the grid, or of the
/// group it is in, it stays.
pub(crate) fn move_group(vj: &mut Vj, group: &str, up: bool) -> Result<()> {
    let parent = vj
        .group(group)
        .ok_or_else(|| no_group(group))?
        .parent
        .clone();
    let level = vj.depth(parent.as_deref());
    // What stands at a place beside the group: a group of the same parent, or a layer of it.
    let blocks: Vec<Vec<String>> = vj.layers.iter().map(|layer| vj.path(layer)).collect();
    let inside = |at: usize| match &parent {
        Some(parent) => blocks[at].contains(parent),
        None => true,
    };
    let own = |at: &usize| blocks[*at].get(level).is_some_and(|id| id == group);
    let places = 0..vj.layers.len();
    let (Some(first), Some(last)) = (places.clone().find(own), places.rev().find(own)) else {
        return Ok(());
    };
    let size = last - first + 1;
    let same = |at: usize, with: usize| {
        inside(at)
            && blocks[at].get(level).is_some()
            && blocks[at].get(level) == blocks[with].get(level)
    };
    if up {
        let Some(next) = (last + 1 < blocks.len() && inside(last + 1)).then_some(last + 1) else {
            return Ok(());
        };
        let mut end = next;
        while end + 1 < blocks.len() && same(end + 1, next) {
            end += 1;
        }
        vj.layers[first..=end].rotate_left(size);
    } else {
        let Some(previous) = first.checked_sub(1).filter(|at| inside(*at)) else {
            return Ok(());
        };
        let mut start = previous;
        while start > 0 && same(start - 1, previous) {
            start -= 1;
        }
        vj.layers[start..=last].rotate_left(first - start);
    }
    Ok(())
}

/// Takes the group away; what it holds stays in the group it was in, or in none.
pub(crate) fn ungroup(vj: &mut Vj, group: &str) -> Result<()> {
    let parent = vj
        .group(group)
        .ok_or_else(|| no_group(group))?
        .parent
        .clone();
    let layers = vj.layers.iter_mut().map(|layer| &mut layer.group);
    let groups = vj.groups.iter_mut().map(|group| &mut group.parent);
    for at in layers.chain(groups) {
        if at.as_deref() == Some(group) {
            at.clone_from(&parent);
        }
    }
    vj.groups.retain(|g| g.id != group);
    Ok(())
}

/// After `layer` was moved: it joins the group it was dropped inside of, and leaves its own when
/// dropped beside none of its layers.
pub(crate) fn settle_moved(vj: &mut Vj, layer: &str) {
    let Some(at) = vj.layers.iter().position(|l| l.id == layer) else {
        return;
    };
    let side = |at: Option<usize>| {
        at.and_then(|at| vj.layers.get(at))
            .map(|layer| vj.path(layer))
            .unwrap_or_default()
    };
    let below = side(at.checked_sub(1));
    let above = side(Some(at + 1));
    // The innermost group it is in the middle of.
    let around = below.iter().zip(&above).take_while(|(a, b)| a == b).count();
    let own = vj.layers[at].group.clone();
    let kept = own.as_ref().and_then(|own| {
        let depth = [&below, &above]
            .into_iter()
            .find_map(|path| path.iter().position(|id| id == own))?;
        (depth + 1 >= around).then(|| own.clone())
    });
    vj.layers[at].group = kept.or_else(|| below.get(around.checked_sub(1)?).cloned());
}

/// The groups are valid: unique ids and names, levels in range, effects, every layer's group known,
/// the layers of a group next to each other, and no group without a layer.
pub(crate) fn validate<'a>(
    vj: &'a Vj,
    ids: &mut HashSet<&'a str>,
    effects: &mut HashSet<&'a str>,
) -> Result<()> {
    if vj.groups.len() > MAX_GROUPS {
        return Err(ProjectError::Invalid(format!(
            "a grid has at most {MAX_GROUPS} groups"
        )));
    }
    for group in &vj.groups {
        if !ids.insert(&group.id) {
            return Err(ProjectError::Invalid(format!(
                "duplicate grid id: {}",
                group.id
            )));
        }
        check_name(group.name.as_deref())?;
        if ![group.master, group.opacity, group.effects_wet]
            .iter()
            .all(|v| (0.0..=1.0).contains(v))
        {
            return Err(ProjectError::Invalid(format!(
                "group {} needs levels of 0 to 1",
                group.id
            )));
        }
        validate_stack(&group.effects, false, effects)?;
        crate::vj_modulation::validate_map(&group.modulation, crate::vj_modulation::group_range)?;
        if group.parent.is_some() {
            // Its chain reaches a group that is in none, through groups there are.
            let top = vj.group_chain(Some(&group.id)).last();
            if top.is_none_or(|top| top.parent.is_some()) {
                return Err(ProjectError::Invalid(format!(
                    "group {} is in one that is unknown, or inside itself",
                    group.id
                )));
            }
            if vj.depth(Some(&group.id)) > MAX_GROUP_DEPTH {
                return Err(too_deep());
            }
        }
        if vj.group_layers(&group.id).next().is_none() {
            return Err(ProjectError::Invalid(format!(
                "group {} has no layer",
                group.id
            )));
        }
    }
    let mut closed: HashSet<String> = HashSet::new();
    let mut open: Vec<String> = Vec::new();
    for layer in &vj.layers {
        let path = vj.path(layer);
        let same = open.iter().zip(&path).take_while(|(a, b)| a == b).count();
        closed.extend(open.drain(same..));
        if layer.group.is_some() != !path.is_empty() || path.iter().any(|id| closed.contains(id)) {
            return Err(ProjectError::Invalid(format!(
                "layer {} is in group {}, which is unknown or not next to its other layers",
                layer.id,
                layer.group.as_deref().unwrap_or_default()
            )));
        }
        open = path;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
