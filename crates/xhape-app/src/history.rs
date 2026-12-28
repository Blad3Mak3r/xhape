//! The open document and its undo history: the project, where it lives, the stacks of whole
//! projects, the video output's own history and what is unsaved. Port of `src/state/doc.ts` and
//! `outputHistory.ts`, which the React UI keeps using until it is removed; the Slint UI uses this.
//!
//! Not to be confused with `xhape_project::Document`, the snapshot the session keeps for a window
//! that reloads. This one is the editing state and is owned by whoever drives the UI.
//!
//! Values are compared with `PartialEq`, where the React store compared by identity in a few
//! places: a project equal to the saved one is clean, and an equal project is no history step.

use std::collections::BTreeMap;
use std::path::PathBuf;

use xhape_project::graph::Library;
use xhape_project::mapping::{Composition, Fixture, VideoScreen, link_fixtures};
use xhape_project::vj::{self, VjOp};
use xhape_project::{
    AudioAsset, Meta, Project, ProjectMode, ShowOutputs, TimecodeSettings, TrackKind, VideoAsset,
};

/// How many steps each history keeps.
pub const HISTORY_LIMIT: usize = 200;

/// The smallest part of the shared project changed by an Advanced Output command.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputChange {
    Screens {
        before: Vec<VideoScreen>,
        after: Vec<VideoScreen>,
    },
    Composition {
        before: Option<Composition>,
        after: Option<Composition>,
    },
    /// Screens and composition at once, as a preset or a file of slices changes them.
    Mapping { before: Mapping, after: Mapping },
    /// A video or image added to the project's media, at `index` of `Project::videos`.
    Media { asset: VideoAsset, index: usize },
}

/// The mapping of the video output, without the fixtures, which have a history of their own.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    screens: Vec<VideoScreen>,
    composition: Option<Composition>,
}

/// The LED fixtures as a step of their history leaves them, and the slices (by id) that used one the show does not
/// have meanwhile, with its id, to use it again.
#[derive(Debug, Clone, PartialEq)]
struct FixtureStep {
    fixtures: Vec<Fixture>,
    links: Vec<(String, String)>,
}

impl FixtureStep {
    /// The way back to `project` once its fixtures are `next`.
    fn back_from(project: &Project, next: &[Fixture]) -> Self {
        let slices = project.output.screens.iter().flat_map(|s| &s.slices);
        Self {
            fixtures: project.output.fixtures.clone(),
            links: slices
                .filter_map(|slice| {
                    let id = slice.pixels.as_ref()?.fixture.as_ref()?;
                    (!next.iter().any(|f| f.id == *id)).then(|| (slice.id.clone(), id.clone()))
                })
                .collect(),
        }
    }

    /// Puts the fixtures in `project`; the slices follow them, and one given a shape of its own meanwhile stays.
    fn put(&self, project: &mut Project) {
        let output = &mut project.output;
        output.fixtures.clone_from(&self.fixtures);
        for slice in output.screens.iter_mut().flat_map(|s| &mut s.slices) {
            if let Some(map) = &mut slice.pixels
                && map.fixture.is_none()
            {
                let link = self.links.iter().find(|(id, _)| *id == slice.id);
                map.fixture = link.map(|(_, fixture)| fixture.clone());
            }
        }
        link_fixtures(&output.fixtures, &mut output.screens);
    }
}

impl Mapping {
    fn of(output: &ShowOutputs) -> Self {
        Self {
            screens: output.screens.clone(),
            composition: output.composition,
        }
    }
}

/// Mapping and media of a newly created document, independently of either undo history.
#[derive(Debug, Clone, PartialEq)]
struct OutputBaseline {
    mapping: Mapping,
    fixtures: Vec<Fixture>,
    videos: Vec<VideoAsset>,
}

impl OutputBaseline {
    fn of(project: &Project) -> Self {
        Self {
            mapping: Mapping::of(&project.output),
            fixtures: project.output.fixtures.clone(),
            videos: project.videos.clone(),
        }
    }
}

/// What a save wrote, for [`Document::mark_saved`].
#[derive(Debug, Clone, Default)]
pub struct SaveResult {
    /// The metadata the backend wrote with the save.
    pub meta: Option<Meta>,
    /// The media entries as the save wrote them (links), when they changed.
    pub links: Option<SavedLinks>,
    /// The graph library as the save wrote it; `None` keeps the snapshot's.
    pub graphs: Option<Library>,
    /// The project that was saved, when it is not the current one (edits were made during the save).
    pub snapshot: Option<Project>,
}

#[derive(Debug, Clone)]
pub struct SavedLinks {
    pub assets: Vec<AudioAsset>,
    pub videos: Vec<VideoAsset>,
}

#[derive(Debug, Clone)]
pub struct Document {
    project: Project,
    /// Id of the timeline being edited and played. The backend chooses it; this only holds it.
    active: String,
    /// Path of the project file on disk, or `None` for a project that was never saved.
    path: Option<PathBuf>,
    past: Vec<Project>,
    future: Vec<Project>,
    output_past: Vec<OutputChange>,
    output_future: Vec<OutputChange>,
    /// The history of the fixture editor, which is a stage of the Advanced Output but not of its history.
    fixture_past: Vec<FixtureStep>,
    fixture_future: Vec<FixtureStep>,
    /// Advanced Output or the Graph Editor has rewritten the main editor's snapshots.
    rebased: bool,
    initial_output: Option<OutputBaseline>,
    /// The project as last saved or opened; `None` for a new one. Dirty means "differs from this".
    saved: Option<Project>,
    /// Graph library as the new document started, before it has a saved copy.
    initial_graphs: Library,
    /// While a controller moves a value, the project as it was before the first move: the history
    /// takes it when the gesture ends (or when anything else is done), so a sweep is one undo step.
    gesture: Option<Project>,
    /// Live state of a VJ show changed (see [`Document::apply_live`]): a new document is then unsaved,
    /// though it has no history.
    live_changed: bool,
}

fn first_timeline(project: &Project) -> String {
    project
        .timelines
        .first()
        .map(|timeline| timeline.id.clone())
        .unwrap_or_default()
}

fn push_limited<T>(stack: &mut Vec<T>, item: T) {
    stack.push(item);
    if stack.len() > HISTORY_LIMIT {
        stack.drain(..stack.len() - HISTORY_LIMIT);
    }
}

/// Puts the live state of `current` into a snapshot of its history: an undo must not change what the ruler counts
/// nor, in the middle of a VJ show, flip a layer on, move the tempo or change the deck.
fn with_live(project: &mut Project, current: &Project) {
    project.ruler_bars = current.ruler_bars;
    if current.mode != ProjectMode::Vj {
        return;
    }
    for layer in &mut project.vj.layers {
        if let Some(now) = current.vj.layers.iter().find(|l| l.id == layer.id) {
            (layer.bypass, layer.solo) = (now.bypass, now.solo);
        }
    }
    for group in &mut project.vj.groups {
        if let Some(now) = current.vj.groups.iter().find(|g| g.id == group.id) {
            (group.bypass, group.solo) = (now.bypass, now.solo);
        }
    }
    project.vj.link = current.vj.link;
    if project.vj.decks.iter().any(|d| d.id == current.vj.deck) {
        project.vj.deck = current.vj.deck.clone();
        // The mappings that follow the deck shown.
        xhape_project::vj_mapping::rebind(&mut project.vj);
    }
    if let (Some(timeline), Some(now)) = (project.timelines.first_mut(), current.timelines.first())
    {
        timeline.tempo.bpm = now.tempo.bpm;
    }
}

fn with_graphs(project: &mut Project, graphs: &Library) {
    if project.vj.graphs != *graphs {
        project.vj.graphs = graphs.clone();
    }
}

/// A control a graph exposes: its patch, node and input.
type SharedKey<'a> = (&'a str, &'a str, &'a str);

/// The values the graphs themselves give the controls they expose. The main window edits those of the
/// composition's mixer, so unlike the rest of the library they belong to the main history.
fn shared_values(graphs: &Library) -> BTreeMap<SharedKey<'_>, f32> {
    let mut out = BTreeMap::new();
    for patch in &graphs.patches {
        for field in &patch.exposed {
            let node = patch.nodes.iter().find(|node| node.id == field.node);
            if let Some(value) = node.and_then(|node| node.values.get(&field.input)) {
                out.insert((&*patch.id, &*field.node, &*field.input), *value);
            }
        }
    }
    out
}

/// The edits that take the shared values of `from` to those of `to`, for the controls both have.
pub fn shared_edits(from: &Library, to: &Library) -> Vec<VjOp> {
    let before = shared_values(from);
    shared_values(to)
        .into_iter()
        .filter(|(key, value)| before.get(key).is_some_and(|old| old != value))
        .map(|((patch, node, input), value)| VjOp::SetGraphParameter {
            patch: patch.into(),
            node: node.into(),
            input: input.into(),
            value,
        })
        .collect()
}

/// Puts the library `graphs` into a snapshot of the history, which keeps its own shared values where `keep` says so.
fn with_graphs_under(
    project: &mut Project,
    graphs: &Library,
    keep: impl Fn(&SharedKey<'_>) -> bool,
) {
    let own = std::mem::replace(&mut project.vj.graphs, graphs.clone());
    let now = shared_values(graphs);
    for (key, value) in shared_values(&own) {
        let changed = now.get(&key).is_some_and(|now| *now != value);
        let (id, node, input) = key;
        if changed
            && keep(&key)
            && let Some(patch) = project.vj.graphs.patches.iter_mut().find(|p| p.id == id)
        {
            // The control is exposed, so only a value no graph can hold is refused: the graph's stays.
            let _ = patch.set_exposed_value(node, input, value);
        }
    }
}

/// Rewrites only the affected scope of a history snapshot; whether it changed.
fn rebase(project: &mut Project, change: &OutputChange, forward: bool) -> bool {
    let changed = match change {
        OutputChange::Media { asset, index } => {
            let exists = project.videos.iter().any(|video| video.id == asset.id);
            if forward == exists {
                return false;
            }
            if forward {
                project
                    .videos
                    .insert((*index).min(project.videos.len()), asset.clone());
            } else {
                project.videos.retain(|video| video.id != asset.id);
            }
            true
        }
        OutputChange::Screens { before, after } => {
            let value = if forward { after } else { before };
            let changed = project.output.screens != *value;
            if changed {
                project.output.screens = value.clone();
            }
            changed
        }
        OutputChange::Composition { before, after } => {
            let value = if forward { after } else { before };
            let changed = project.output.composition != *value;
            if changed {
                project.output.composition = *value;
            }
            changed
        }
        OutputChange::Mapping { before, after } => {
            let value = if forward { after } else { before };
            let changed = Mapping::of(&project.output) != *value;
            if changed {
                project.output.screens = value.screens.clone();
                project.output.composition = value.composition;
            }
            changed
        }
    };
    // The slices of an older step have the fixtures as they were then.
    link_fixtures(&project.output.fixtures, &mut project.output.screens);
    changed
}

/// The Advanced Output step that turns `before` into `after`, or `None` when more than the mapping
/// or one added media entry changed.
fn output_change(before: &Project, after: &Project) -> Option<OutputChange> {
    let (old, new) = (&before.output, &after.output);
    let change = match (
        old.screens != new.screens,
        old.composition != new.composition,
    ) {
        (true, true) => OutputChange::Mapping {
            before: Mapping::of(old),
            after: Mapping::of(new),
        },
        (true, false) => OutputChange::Screens {
            before: old.screens.clone(),
            after: new.screens.clone(),
        },
        (false, true) => OutputChange::Composition {
            before: old.composition,
            after: new.composition,
        },
        (false, false) => OutputChange::Media {
            asset: after.videos.get(before.videos.len())?.clone(),
            index: before.videos.len(),
        },
    };
    let mut rebased = before.clone();
    rebase(&mut rebased, &change, true);
    (rebased == *after).then_some(change)
}

/// A media entry can disappear only when all live and historical project states still work
/// without it.
fn uses_output_media(project: &Project, id: &str) -> bool {
    let graph_uses = |nodes: &[xhape_project::graph::Node]| {
        nodes.iter().any(|node| {
            matches!(&node.media, Some(xhape_project::graph::NodeMedia::Asset { asset }) if asset == id)
        })
    };
    project
        .output
        .screens
        .iter()
        .flat_map(|screen| &screen.slices)
        .any(|slice| slice.test_card.logo == id)
        || project
            .timelines
            .iter()
            .flat_map(|timeline| &timeline.tracks)
            .any(|track| match &track.kind {
                TrackKind::Video { clips } => clips.iter().any(|clip| clip.asset == id),
                _ => false,
            })
        || project
            .vj
            .layers
            .iter()
            .flat_map(|layer| &layer.clips)
            .any(|clip| clip.asset == id || clip.graph_media().any(|asset| asset == id))
        || project
            .vj
            .graphs
            .patches
            .iter()
            .any(|p| graph_uses(&p.nodes))
        || project
            .vj
            .graphs
            .macros
            .iter()
            .any(|m| graph_uses(&m.nodes))
}

fn unchanged_output_media(asset_id: &str, before: &Project, after: &Project) -> bool {
    let find = |project: &Project| project.videos.iter().find(|v| v.id == asset_id).cloned();
    before.videos == after.videos || find(before) == find(after)
}

impl Document {
    /// A new, never saved document.
    pub fn new(project: Project) -> Self {
        Self {
            active: first_timeline(&project),
            initial_graphs: project.vj.graphs.clone(),
            initial_output: Some(OutputBaseline::of(&project)),
            project,
            path: None,
            past: Vec::new(),
            future: Vec::new(),
            output_past: Vec::new(),
            output_future: Vec::new(),
            fixture_past: Vec::new(),
            fixture_future: Vec::new(),
            rebased: false,
            saved: None,
            gesture: None,
            live_changed: false,
        }
    }

    /// A document opened (`path`) or created (`None`) with this project, with no history.
    pub fn load(project: Project, path: Option<PathBuf>, active: String) -> Self {
        let saved = path.is_some().then(|| project.clone());
        Self {
            active,
            path,
            saved,
            ..Self::new(project)
        }
    }

    /// A document the backend kept while the window was reloaded; `saved` is what it is compared to.
    pub fn restore(
        project: Project,
        path: Option<PathBuf>,
        saved: Project,
        active: String,
    ) -> Self {
        Self {
            active,
            path,
            saved: Some(saved),
            initial_output: None,
            initial_graphs: Library::default(),
            ..Self::new(project)
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    /// The id of the active timeline, as the backend named it (it can be one that is gone).
    pub fn active(&self) -> &str {
        &self.active
    }

    /// The active timeline: the first stands in while the backend catches up.
    pub fn active_timeline(&self) -> &xhape_project::Timeline {
        self.project
            .timeline(&self.active)
            .unwrap_or(&self.project.timelines[0])
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn can_output_undo(&self) -> bool {
        !self.output_past.is_empty()
    }

    pub fn can_output_redo(&self) -> bool {
        !self.output_future.is_empty()
    }

    pub fn can_fixture_undo(&self) -> bool {
        !self.fixture_past.is_empty()
    }

    pub fn can_fixture_redo(&self) -> bool {
        !self.fixture_future.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        match &self.saved {
            Some(saved) => self.project != *saved,
            None => {
                !self.past.is_empty()
                    || self.live_changed
                    || self.project.vj.graphs != self.initial_graphs
                    || self.output_differs()
            }
        }
    }

    fn output_differs(&self) -> bool {
        self.initial_output
            .as_ref()
            .is_some_and(|initial| *initial != OutputBaseline::of(&self.project))
    }

    /// Anything done meanwhile (an edit, an undo) is a step after the gesture, which is closed first.
    fn close_gesture(&mut self) {
        if let Some(gesture) = self.gesture.take()
            && gesture != self.project
        {
            push_limited(&mut self.past, gesture);
            self.future.clear();
        }
    }

    fn has_output_steps(&self) -> bool {
        !self.output_past.is_empty() || !self.output_future.is_empty()
    }

    /// If a main-editor edit changed one of the mapping scopes, older snapshots of that scope can
    /// no longer be replayed safely. The other Advanced Output steps still work.
    fn filter_output_steps(&mut self, before: Option<Project>) {
        let Some(before) = before else { return };
        if before == self.project {
            return;
        }
        let (old, new) = (&before.output, &self.project.output);
        let (same_screens, same_composition) = (
            old.screens == new.screens,
            old.composition == new.composition,
        );
        let relevant = |change: &OutputChange| match change {
            OutputChange::Screens { .. } => same_screens,
            OutputChange::Composition { .. } => same_composition,
            OutputChange::Mapping { .. } => same_screens && same_composition,
            OutputChange::Media { asset, .. } => {
                unchanged_output_media(&asset.id, &before, &self.project)
            }
        };
        self.output_past.retain(|change| relevant(change));
        self.output_future.retain(|change| relevant(change));
    }

    /// Runs a project step, then drops the output steps it made unsafe.
    fn project_step(&mut self, step: impl FnOnce(&mut Self)) {
        self.close_gesture();
        let before = self.has_output_steps().then(|| self.project.clone());
        step(self);
        self.filter_output_steps(before);
    }

    /// The backend changed the project (a timeline was added, removed, retimed): it goes in the
    /// undo history.
    pub fn apply(&mut self, project: Project, active: String) {
        self.project_step(|doc| {
            if project == doc.project {
                doc.active = active;
                return;
            }
            let old = std::mem::replace(&mut doc.project, project);
            push_limited(&mut doc.past, old);
            doc.active = active;
            doc.future.clear();
        });
    }

    /// The backend changed the live state of a show (see [`VjOp::is_live`], or its ruler): it is unsaved work
    /// but no step of the history, and undo and redo leave it as it stands.
    pub fn apply_live(&mut self, project: Project, active: String) {
        self.live_changed |= project != self.project;
        self.project = project;
        self.active = active;
    }

    /// A controller moved a value of the VJ grid in the backend: the same op brings the project
    /// here. The moves enter no history until [`Self::rest`]; live state never does.
    pub fn moved(&mut self, op: VjOp) -> xhape_project::Result<()> {
        if op.is_live() {
            self.live_changed = true;
        } else if self.gesture.is_none() {
            self.gesture = Some(self.project.clone());
        }
        vj::apply(&mut self.project, op, String::new)
    }

    /// The controller is still: its sweep becomes one step of the history.
    pub fn rest(&mut self) {
        self.close_gesture();
    }

    /// A MIDI controller or an OSC message changed the project in the backend. Until `commit` the
    /// moves replace the project without a history entry; the one that commits closes the gesture
    /// as a single step. Unlike the other edits it does not close a gesture that is open.
    pub fn controlled(&mut self, project: Project, active: String, commit: bool) {
        let before = self.has_output_steps().then(|| self.project.clone());
        let start = self.gesture.take().unwrap_or_else(|| self.project.clone());
        self.project = project;
        self.active = active;
        if commit {
            push_limited(&mut self.past, start);
            self.future.clear();
        } else {
            self.gesture = Some(start);
        }
        self.filter_output_steps(before);
    }

    /// The backend says which timeline is active, e.g. after an undo took one away.
    pub fn set_active(&mut self, id: String) {
        self.active = id;
    }

    /// A tempo read from the audio of a file opened with none: derived data, so it is no edit (no
    /// history, not unsaved work).
    pub fn derived_bpm(&mut self, id: &str, bpm: f64) {
        let missing = |project: &Project| {
            project
                .assets
                .iter()
                .any(|asset| asset.id == id && asset.bpm.is_none())
        };
        if !missing(&self.project) {
            return;
        }
        let with_bpm = |project: &mut Project| {
            for asset in project.assets.iter_mut().filter(|asset| asset.id == id) {
                asset.bpm = Some(bpm);
            }
        };
        // The saved copy gets it too, so finding it does not make the document look edited.
        let was_clean = self.saved.as_ref() == Some(&self.project);
        with_bpm(&mut self.project);
        if was_clean {
            self.saved = Some(self.project.clone());
        } else if let Some(saved) = &mut self.saved {
            with_bpm(saved);
        }
    }

    /// The graph library changed (the Graph Editor), for the project `project_id`. It is no step of
    /// the main history: undo and redo keep the library as it stands, but for the shared values the
    /// main window changed.
    pub fn set_graphs(&mut self, project_id: &str, graphs: Library) {
        if project_id != self.project.meta.id || graphs == self.project.vj.graphs {
            return;
        }
        let old = std::mem::replace(&mut self.project.vj.graphs, graphs);
        let graphs = &self.project.vj.graphs;
        let (before, after) = (shared_values(&old), shared_values(graphs));
        let snapshots = self.past.iter_mut().chain(&mut self.future);
        for snapshot in snapshots.chain(&mut self.gesture) {
            // A value the Graph Editor changed is its work: the main undo does not take it back.
            with_graphs_under(snapshot, graphs, |key| before.get(key) == after.get(key));
        }
        self.rebased = true;
    }

    /// What the output of the show counts: the active timeline and its timecode.
    pub fn clock(&self) -> (String, TimecodeSettings) {
        let timeline = self.active_timeline();
        (timeline.id.clone(), timeline.timecode.clone())
    }

    /// Undoes or redoes a step. False, with nothing changed, when the show is `playing` and the step would give it
    /// another clock.
    pub fn step_clock(&mut self, undo: bool, playing: bool) -> bool {
        let clock = self.clock();
        self.step_history(undo);
        let fits = !playing || self.clock() == clock;
        if !fits {
            self.step_history(!undo);
        }
        fits
    }

    pub fn undo(&mut self) {
        self.step_history(true);
    }

    pub fn redo(&mut self) {
        self.step_history(false);
    }

    fn step_history(&mut self, undo: bool) {
        self.project_step(|doc| {
            let len = if undo {
                doc.past.len()
            } else {
                doc.future.len()
            };
            for count in 1..=len {
                let index = if undo { len - count } else { count - 1 };
                let mut project = if undo { &doc.past } else { &doc.future }[index].clone();
                with_graphs_under(&mut project, &doc.project.vj.graphs, |_| true);
                with_live(&mut project, &doc.project);
                // Rebasing an overlapping field can leave an older main-editor step with no other changes.
                if doc.rebased && project == doc.project {
                    continue;
                }
                let current = std::mem::replace(&mut doc.project, project);
                if undo {
                    doc.past.truncate(len - count);
                    doc.future.insert(0, current);
                } else {
                    doc.future.drain(..count);
                    doc.past.push(current);
                }
                return;
            }
            // Every step was a no-op after rebasing: they are discarded.
            if undo {
                doc.past.clear();
            } else {
                doc.future.clear();
            }
        });
    }

    /// Records a save: `path` is where the project went and `result` what the backend wrote.
    pub fn mark_saved(&mut self, path: PathBuf, result: SaveResult) {
        self.close_gesture();
        let current_is_snapshot = result.snapshot.as_ref().is_none_or(|s| *s == self.project);
        let mut saved = result.snapshot.unwrap_or_else(|| self.project.clone());
        if let Some(graphs) = &result.graphs {
            with_graphs(&mut saved, graphs);
        }
        if let Some(links) = result.links {
            saved.assets = links.assets;
            saved.videos = links.videos;
        }
        if let Some(meta) = &result.meta {
            saved.meta = meta.clone();
        }
        if current_is_snapshot {
            self.project = saved.clone();
        } else if let Some(meta) = result.meta {
            self.project.meta = meta;
        }
        self.path = Some(path);
        self.saved = Some(saved);
    }

    /// The backend's answer to an Advanced Output command: a step of that window's history when only
    /// the mapping or the media changed, else an ordinary edit. What it does to the fixtures is a step of theirs.
    pub fn output_apply(&mut self, project: Project, active: String) {
        if self.project.output.fixtures != project.output.fixtures {
            let back = FixtureStep::back_from(&self.project, &project.output.fixtures);
            self.put_fixtures(&FixtureStep {
                fixtures: project.output.fixtures.clone(),
                links: Vec::new(),
            });
            push_limited(&mut self.fixture_past, back);
            self.fixture_future.clear();
            if self.project == project {
                self.active = active;
                return;
            }
        }
        match output_change(&self.project, &project) {
            Some(change) => {
                self.active = active;
                self.output_edit(change);
            }
            None => self.apply(project, active),
        }
    }

    /// An Advanced Output edit of the mapping or the media: a history of its own, so the main
    /// editor's undo does not take it back, and the other way round.
    pub fn output_edit(&mut self, change: OutputChange) {
        let noop = match &change {
            OutputChange::Screens { before, after } => before == after,
            OutputChange::Composition { before, after } => before == after,
            OutputChange::Mapping { before, after } => before == after,
            OutputChange::Media { .. } => false,
        };
        if noop || !self.apply_output_step(&change, true) {
            return;
        }
        push_limited(&mut self.output_past, change);
        self.output_future.clear();
    }

    pub fn output_undo(&mut self) {
        let Some(change) = self.output_past.pop() else {
            return;
        };
        let (index, asset) = match &change {
            OutputChange::Media { asset, .. } => {
                let index = self.project.videos.iter().position(|v| v.id == asset.id);
                (index, index.map(|i| self.project.videos[i].clone()))
            }
            _ => (None, None),
        };
        if let Some(asset) = &asset {
            let in_use = [Some(&self.project), self.gesture.as_ref()]
                .into_iter()
                .flatten()
                .chain(&self.past)
                .chain(&self.future)
                .any(|project| uses_output_media(project, &asset.id));
            if in_use {
                return;
            }
        }
        self.apply_output_step(&change, false);
        let redo = match (asset, index) {
            (Some(asset), Some(index)) => OutputChange::Media { asset, index },
            _ => change,
        };
        self.output_future.insert(0, redo);
    }

    pub fn output_redo(&mut self) {
        if self.output_future.is_empty() {
            return;
        }
        let change = self.output_future.remove(0);
        self.apply_output_step(&change, true);
        self.output_past.push(change);
    }

    pub fn fixture_undo(&mut self) {
        if let Some(step) = self.fixture_past.pop() {
            let back = FixtureStep::back_from(&self.project, &step.fixtures);
            self.put_fixtures(&step);
            self.fixture_future.push(back);
        }
    }

    pub fn fixture_redo(&mut self) {
        if let Some(step) = self.fixture_future.pop() {
            let back = FixtureStep::back_from(&self.project, &step.fixtures);
            self.put_fixtures(&step);
            self.fixture_past.push(back);
        }
    }

    /// The other histories keep their steps, with the fixtures as they are now.
    fn put_fixtures(&mut self, step: &FixtureStep) {
        self.rebased = true;
        let snapshots = self.past.iter_mut().chain(&mut self.future);
        for project in snapshots.chain(&mut self.gesture) {
            step.put(project);
        }
        step.put(&mut self.project);
    }

    /// Independent edits must also survive undoing or redoing older main-editor snapshots.
    /// Whether the project changed.
    fn apply_output_step(&mut self, change: &OutputChange, forward: bool) -> bool {
        if !rebase(&mut self.project, change, forward) {
            return false;
        }
        self.rebased = true;
        for project in self.past.iter_mut().chain(&mut self.future) {
            rebase(project, change, forward);
        }
        if let Some(gesture) = &mut self.gesture {
            rebase(gesture, change, forward);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::graph::PatchKind;
    use xhape_project::mapping::{self, FixtureOp, MappingOp, PixelMap, PixelShape};
    use xhape_project::{FrameRate, Track};

    /// The id of the timeline every test project has.
    const TL: &str = "l1";

    #[test]
    fn a_step_that_changes_the_clock_should_wait_until_the_show_stops() {
        let mut doc = Document::load(project(), None, TL.into());
        let mut retimed = project();
        retimed.timelines[0].timecode.start = 90_000;
        doc.apply(retimed.clone(), TL.into());
        assert!(!doc.step_clock(true, true));
        assert_eq!(doc.project(), &retimed);
        assert!(doc.can_undo() && !doc.can_redo());
        assert!(doc.step_clock(true, false));
        assert_eq!(doc.project().timelines[0].timecode.start, 0);
        doc.apply(with_gain(&project(), -6.0), TL.into());
        assert!(doc.step_clock(true, true), "the clock is the same");
    }

    fn project() -> Project {
        let mut project = Project::new("Show", FrameRate::Fps25);
        let track = |id: &str, name: &str, kind| Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: id.into(),
            name: name.into(),
            muted: false,
            gain_db: None,
            color: None,
            kind,
        };
        project.timelines[0].id = TL.into();
        project.timelines[0].tracks = vec![
            track("t1", "Backing", TrackKind::Audio { clips: vec![] }),
            track("t2", "Notes", TrackKind::Notes { notes: vec![] }),
        ];
        project
    }

    /// What the backend answers to a fader change.
    fn with_gain(base: &Project, gain_db: f32) -> Project {
        let mut project = base.clone();
        project.timelines[0].tracks[0].gain_db = Some(gain_db);
        project
    }

    fn gain(doc: &Document) -> Option<f32> {
        doc.project().timelines[0].tracks[0].gain_db
    }

    fn two_timelines() -> Project {
        let mut project = project();
        let mut second = project.timelines[0].clone();
        second.id = "l2".into();
        second.name = "Second".into();
        second.tracks.clear();
        project.timelines.push(second);
        project
    }

    fn screens(name: &str) -> Vec<VideoScreen> {
        let mut screen =
            serde_json::from_value::<VideoScreen>(serde_json::json!({"id": "main", "name": name}))
                .unwrap();
        screen.name = name.into();
        vec![screen]
    }

    fn graphs() -> Library {
        Library {
            active: BTreeMap::from([(PatchKind::Mixer, "mixer".to_string())]),
            ..Default::default()
        }
    }

    fn edit_screens(doc: &mut Document, after: Vec<VideoScreen>) {
        let before = doc.project().output.screens.clone();
        doc.output_edit(OutputChange::Screens { before, after });
    }

    fn edit_composition(doc: &mut Document, after: Option<Composition>) {
        let before = doc.project().output.composition;
        doc.output_edit(OutputChange::Composition { before, after });
    }

    fn logo() -> VideoAsset {
        serde_json::from_value(
            serde_json::json!({"id": "logo", "name": "Logo", "file": "video/logo.png"}),
        )
        .unwrap()
    }

    /// What the backend answers to an edit of the fixtures of `doc`.
    fn fixture_edit(doc: &mut Document, op: FixtureOp) {
        let mut project = doc.project().clone();
        let output = &mut project.output;
        let id = format!("f{}", output.fixtures.len());
        mapping::edit_fixtures(&mut output.fixtures, &mut output.screens, op, || id.clone())
            .unwrap();
        doc.output_apply(project, TL.into());
    }

    /// A document with a slice of LEDs, `s`.
    fn with_leds() -> Document {
        let mut project = project();
        project.output.screens = screens("Wall");
        let slices = &mut project.output.screens[0].slices;
        mapping::apply(slices, MappingOp::Add, || "s".into()).unwrap();
        slices[0].pixels = Some(PixelMap::default());
        Document::new(project)
    }

    fn leds(doc: &Document) -> (Option<&str>, u16) {
        let map = doc.project().output.screens[0].slices[0]
            .pixels
            .as_ref()
            .unwrap();
        (map.fixture.as_deref(), map.shape.columns)
    }

    fn wide(columns: u16) -> FixtureOp {
        FixtureOp::SetShape {
            id: "f0".into(),
            shape: PixelShape {
                columns,
                ..PixelShape::default()
            },
        }
    }

    #[test]
    fn the_fixture_editor_and_the_advanced_output_undo_only_their_own_edits() {
        let mut doc = with_leds();
        fixture_edit(&mut doc, FixtureOp::FromSlice { slice: "s".into() });
        fixture_edit(&mut doc, wide(8));
        let after = screens_named(&doc, "Moved");
        edit_screens(&mut doc, after);
        fixture_edit(&mut doc, wide(4));
        assert!(doc.past.is_empty());

        doc.output_undo();
        assert_eq!(doc.project().output.screens[0].name, "Wall");
        assert_eq!(leds(&doc), (Some("f0"), 4));
        doc.fixture_undo();
        assert_eq!(leds(&doc), (Some("f0"), 8));
        assert_eq!(doc.project().output.screens[0].name, "Wall");
        doc.output_redo();
        assert_eq!(doc.project().output.screens[0].name, "Moved");
        assert_eq!(leds(&doc), (Some("f0"), 8));
        doc.fixture_redo();
        assert_eq!(leds(&doc), (Some("f0"), 4));
        doc.fixture_redo();
        assert_eq!(leds(&doc), (Some("f0"), 4));
    }

    fn screens_named(doc: &Document, name: &str) -> Vec<VideoScreen> {
        let mut screens = doc.project().output.screens.clone();
        screens[0].name = name.into();
        screens
    }

    #[test]
    fn a_slice_uses_its_fixture_again_when_the_fixture_comes_back() {
        let mut doc = with_leds();
        fixture_edit(&mut doc, FixtureOp::FromSlice { slice: "s".into() });
        fixture_edit(&mut doc, FixtureOp::Remove { id: "f0".into() });
        assert_eq!(leds(&doc).0, None);
        doc.fixture_undo();
        assert_eq!(leds(&doc).0, Some("f0"));
        doc.fixture_undo();
        assert_eq!(leds(&doc).0, None);
        assert!(doc.project().output.fixtures.is_empty());
        doc.fixture_redo();
        assert_eq!(leds(&doc).0, Some("f0"));
    }

    #[test]
    fn a_main_undo_leaves_the_fixtures_as_they_are() {
        let mut doc = with_leds();
        let edited = with_gain(doc.project(), -6.0);
        doc.apply(edited, TL.into());
        fixture_edit(&mut doc, FixtureOp::FromSlice { slice: "s".into() });
        fixture_edit(&mut doc, wide(8));
        doc.undo();
        assert_eq!(gain(&doc), None);
        assert_eq!(leds(&doc), (Some("f0"), 8));
        doc.redo();
        assert_eq!((gain(&doc), leds(&doc)), (Some(-6.0), (Some("f0"), 8)));
    }

    #[test]
    fn undo_and_redo_step_a_change_the_backend_answered() {
        let mut doc = Document::new(project());
        let first = doc.project().clone();
        doc.apply(with_gain(&first, -12.0), TL.into());
        assert_eq!(gain(&doc), Some(-12.0));
        doc.undo();
        assert_eq!(*doc.project(), first);
        doc.redo();
        assert_eq!(gain(&doc), Some(-12.0));
    }

    #[test]
    fn graph_changes_keep_the_main_redo_stack_and_are_preserved_through_both_history_directions() {
        let baseline = project();
        let mut doc = Document::new(baseline.clone());
        doc.apply(with_gain(&baseline, -12.0), TL.into());
        doc.undo();
        let steps = doc.future.len();
        doc.set_graphs(&baseline.meta.id, graphs());
        assert_eq!(doc.past.len(), 0);
        assert_eq!(doc.future.len(), steps);
        assert!(doc.is_dirty());
        doc.redo();
        assert_eq!(doc.project().vj.graphs, graphs());
        assert_eq!(gain(&doc), Some(-12.0));
        doc.undo();
        assert_eq!(doc.project().vj.graphs, graphs());
        assert_eq!(gain(&doc), None);
    }

    /// A project whose mixer exposes its two numbers, at these values.
    fn with_shared(base: &Project, first: f32, second: f32) -> Project {
        let mut project = base.clone();
        let mut patch = xhape_project::graph::mixer_presets()[0].clone();
        patch.id = "mix".into();
        for (field, value) in patch.exposed.clone().iter().zip([first, second]) {
            patch
                .set_exposed_value(&field.node, &field.input, value)
                .unwrap();
        }
        project.vj.graphs.patches = vec![patch];
        project
    }

    fn shared(doc: &Document) -> Vec<f32> {
        shared_values(&doc.project().vj.graphs)
            .into_values()
            .collect()
    }

    #[test]
    fn a_shared_value_is_undone_but_not_what_the_graph_editor_did_since() {
        let base = with_shared(&project(), 10.0, 0.1);
        let mut doc = Document::new(base.clone());
        doc.apply(with_shared(&base, 20.0, 0.1), TL.into());
        // The Graph Editor renames the graph and changes the other value.
        let mut edited = with_shared(&base, 20.0, 0.7).vj.graphs;
        edited.patches[0].name = "Mine".into();
        doc.set_graphs(&base.meta.id, edited);
        doc.undo();
        assert_eq!(shared(&doc), [10.0, 0.7]);
        assert_eq!(doc.project().vj.graphs.patches[0].name, "Mine");
        doc.redo();
        assert_eq!(shared(&doc), [20.0, 0.7]);
    }

    #[test]
    fn a_step_the_graph_editor_overwrote_is_skipped() {
        let base = with_shared(&project(), 10.0, 0.1);
        let mut doc = Document::new(with_gain(&base, -6.0));
        doc.apply(base.clone(), TL.into());
        doc.apply(with_shared(&base, 20.0, 0.1), TL.into());
        doc.set_graphs(&base.meta.id, with_shared(&base, 30.0, 0.1).vj.graphs);
        doc.undo();
        assert_eq!(gain(&doc), Some(-6.0));
        assert_eq!(shared(&doc), [30.0, 0.1]);
    }

    #[test]
    fn graphs_of_another_project_are_ignored() {
        let mut doc = Document::new(project());
        doc.set_graphs("other", graphs());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn advanced_output_and_the_main_editor_undo_and_redo_only_their_own_edits() {
        let clean = two_timelines();
        let (first, second) = (screens("Screen 1"), screens("LED wall"));
        let mut doc = Document::new(clean.clone());
        doc.apply(with_gain(&clean, -12.0), TL.into());
        doc.undo();
        edit_screens(&mut doc, first.clone());
        edit_screens(&mut doc, second.clone());
        assert!(doc.is_dirty());

        doc.output_undo();
        assert_eq!(doc.project().output.screens, first);
        assert_eq!(doc.future.len(), 1);
        doc.redo();
        assert_eq!(gain(&doc), Some(-12.0));
        assert_eq!(doc.project().output.screens, first);

        doc.output_redo();
        assert_eq!(doc.project().output.screens, second);
        doc.undo();
        assert_eq!(gain(&doc), None);
        assert_eq!(doc.project().output.screens, second);

        doc.output_undo();
        doc.output_undo();
        assert!(doc.project().output.screens.is_empty());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn an_advanced_output_answer_goes_to_its_own_history() {
        let clean = two_timelines();
        let mut doc = Document::new(clean.clone());
        let mut answer = clean.clone();
        answer.output.screens = screens("Screen 1");
        answer.output.composition = Some(Composition {
            width: 1280,
            height: 720,
        });
        doc.output_apply(answer.clone(), TL.into());
        assert!(doc.can_output_undo() && !doc.can_undo());
        doc.output_undo();
        assert_eq!(doc.project().output, clean.output);

        // More than the mapping changed: an ordinary step.
        doc.output_apply(with_gain(&answer, -3.0), TL.into());
        assert!(doc.can_undo());
    }

    #[test]
    fn an_overlapping_main_editor_edit_invalidates_only_the_affected_advanced_output_scope() {
        let mut doc = Document::new(project());
        edit_composition(
            &mut doc,
            Some(Composition {
                width: 1920,
                height: 1080,
            }),
        );
        edit_screens(&mut doc, screens("Output edit"));
        let mut main_edit = doc.project().clone();
        main_edit.output.screens = screens("Main edit");
        doc.apply(main_edit, TL.into());
        assert_eq!(doc.output_past.len(), 1);
        assert!(matches!(
            doc.output_past[0],
            OutputChange::Composition { .. }
        ));
        doc.output_undo();
        assert_eq!(doc.project().output.composition, None);
        assert_eq!(doc.project().output.screens[0].name, "Main edit");
        doc.undo();
        assert_eq!(doc.project().output.screens[0].name, "Output edit");
        assert_eq!(doc.project().output.composition, None);
    }

    #[test]
    fn undoing_older_main_edits_cannot_take_the_mapping_back_before_an_advanced_output_edit() {
        let mut doc = Document::new(project());
        let base = doc.project().clone();
        doc.apply(with_gain(&base, -6.0), TL.into());
        let mut main_edit = doc.project().clone();
        main_edit.output.screens = screens("Main edit");
        doc.apply(main_edit, TL.into());
        let output = screens("Output edit");
        edit_screens(&mut doc, output.clone());
        doc.undo();
        assert_eq!(gain(&doc), None);
        assert_eq!(doc.project().output.screens, output);
        doc.redo();
        assert_eq!(gain(&doc), Some(-6.0));
        assert_eq!(doc.project().output.screens, output);
    }

    #[test]
    fn an_imported_output_logo_survives_undo_as_long_as_a_main_redo_could_use_it() {
        let mut doc = Document::new(project());
        doc.output_edit(OutputChange::Media {
            asset: logo(),
            index: 0,
        });
        let mut with_clip = doc.project().clone();
        with_clip.timelines[0].tracks.push(Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: "v".into(),
            name: "Video".into(),
            muted: false,
            gain_db: None,
            color: None,
            kind: TrackKind::Video {
                clips: vec![
                    serde_json::from_value(
                        serde_json::json!({"id": "clip", "asset": "logo", "start": 0}),
                    )
                    .unwrap(),
                ],
            },
        });
        doc.apply(with_clip, TL.into());
        doc.undo();
        doc.output_undo();
        assert_eq!(doc.project().videos[0], logo());
        assert!(doc.output_future.is_empty());
        doc.redo();
        assert_eq!(doc.project().videos[0].id, "logo");
    }

    #[test]
    fn a_standalone_output_media_edit_undoes_and_redoes() {
        let mut doc = Document::new(project());
        doc.output_edit(OutputChange::Media {
            asset: logo(),
            index: 0,
        });
        assert_eq!(doc.project().videos, vec![logo()]);
        doc.output_undo();
        assert!(doc.project().videos.is_empty());
        assert!(!doc.is_dirty());
        doc.output_redo();
        assert_eq!(doc.project().videos, vec![logo()]);
        assert!(doc.is_dirty());
    }

    #[test]
    fn a_standalone_edit_is_clean_after_undo_to_a_saved_project_and_a_new_edit_clears_only_its_redo()
     {
        let baseline = project();
        let mut doc = Document::load(baseline, Some("/show.xhape".into()), TL.into());
        edit_screens(&mut doc, screens("Edited"));
        assert!(doc.is_dirty());
        doc.output_undo();
        assert!(!doc.is_dirty());
        let current = doc.project().clone();
        doc.apply(with_gain(&current, -12.0), TL.into());
        doc.undo();
        assert_eq!(doc.output_future.len(), 1);
        edit_screens(&mut doc, screens("New branch"));
        assert_eq!(doc.output_future.len(), 0);
        assert_eq!(doc.future.len(), 1);
    }

    #[test]
    fn the_saved_baseline_uses_the_graph_library_written_by_the_backend() {
        let snapshot = project();
        let mut doc = Document::new(snapshot.clone());
        doc.mark_saved(
            "/show.xhape".into(),
            SaveResult {
                meta: Some(snapshot.meta.clone()),
                graphs: Some(graphs()),
                snapshot: Some(snapshot.clone()),
                ..Default::default()
            },
        );
        assert_eq!(doc.saved.as_ref().unwrap().vj.graphs, graphs());
        doc.set_graphs(&snapshot.meta.id, graphs());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn saving_keeps_the_project_and_takes_the_metadata_the_backend_wrote() {
        let base = project();
        let mut meta = base.meta.clone();
        meta.modified_at = "2030-01-01T00:00:00Z".into();
        meta.saved_with = "9.9.9".into();
        let mut doc = Document::new(base.clone());
        doc.apply(with_gain(&base, -6.0), TL.into());
        assert!(doc.is_dirty());
        doc.mark_saved(
            "/show.xhape".into(),
            SaveResult {
                meta: Some(meta.clone()),
                ..Default::default()
            },
        );
        assert_eq!(gain(&doc), Some(-6.0));
        assert_eq!(doc.project().meta, meta);
        assert_eq!(doc.path().unwrap().to_str(), Some("/show.xhape"));
        assert!(!doc.is_dirty());
    }

    #[test]
    fn restore_picks_a_document_up_with_no_history_and_unsaved_work_is_told_from_what_it_is_compared_to()
     {
        let saved = project();
        let edited = with_gain(&saved, -6.0);
        let doc = Document::restore(
            edited.clone(),
            Some("/show.xhape".into()),
            saved.clone(),
            TL.into(),
        );
        assert_eq!(*doc.project(), edited);
        assert_eq!(doc.path().unwrap().to_str(), Some("/show.xhape"));
        assert!(doc.past.is_empty() && doc.future.is_empty());
        assert!(doc.is_dirty());

        let doc = Document::restore(saved.clone(), None, saved, TL.into());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn saving_a_snapshot_keeps_edits_made_during_the_save_dirty() {
        let snapshot = project();
        let mut edited = snapshot.clone();
        edited.name = "During save".into();
        let mut doc = Document::new(snapshot.clone());
        doc.apply(edited, TL.into());
        doc.mark_saved(
            "/show.xhape".into(),
            SaveResult {
                meta: Some(snapshot.meta.clone()),
                snapshot: Some(snapshot.clone()),
                ..Default::default()
            },
        );
        assert_eq!(doc.project().name, "During save");
        assert_eq!(doc.saved.as_ref().unwrap().name, snapshot.name);
        assert!(doc.is_dirty());
    }

    #[test]
    fn a_recovered_project_keeps_its_options_and_unsaved_baseline_through_undo_and_redo() {
        let baseline = project();
        let mut recovered = baseline.clone();
        recovered.autosave.enabled = false;
        recovered.autosave.interval_seconds = 60;
        let mut doc = Document::restore(recovered.clone(), None, baseline.clone(), TL.into());
        assert!(doc.is_dirty());
        let mut applied = recovered.clone();
        applied.autosave = baseline.autosave;
        doc.apply(applied, TL.into());
        doc.undo();
        assert_eq!(doc.project().autosave, recovered.autosave);
        doc.redo();
        assert_eq!(doc.project().autosave, baseline.autosave);
    }

    #[test]
    fn apply_puts_what_the_backend_answered_in_the_history_with_its_active_timeline() {
        let first = two_timelines();
        let mut answered = first.clone();
        let mut third = answered.timelines[0].clone();
        third.id = "l3".into();
        third.name = "Third".into();
        answered.timelines.push(third);
        let mut doc = Document::new(first.clone());
        doc.apply(answered, "l3".into());
        assert_eq!(doc.active_timeline().name, "Third");
        assert_eq!(doc.past.len(), 1);

        doc.undo();
        assert_eq!(*doc.project(), first);
        assert_eq!(doc.active(), "l3");
    }

    #[test]
    fn applying_the_same_project_adds_no_step_and_only_moves_the_active_timeline() {
        let first = two_timelines();
        let mut doc = Document::new(first.clone());
        doc.apply(first, "l2".into());
        assert!(doc.past.is_empty());
        assert_eq!(doc.active(), "l2");
    }

    #[test]
    fn history_keeps_the_last_two_hundred_steps() {
        let base = project();
        let mut doc = Document::new(base.clone());
        for step in 0..(HISTORY_LIMIT + 5) {
            doc.apply(with_gain(&base, step as f32), TL.into());
        }
        assert_eq!(doc.past.len(), HISTORY_LIMIT);
    }

    #[test]
    fn a_controller_sweep_is_one_undo_step_closed_by_its_commit_or_by_anything_done_meanwhile() {
        let first = two_timelines();
        let at = |value: u32| Project {
            name: format!("moved {value}"),
            ..first.clone()
        };
        let mut doc = Document::new(first.clone());
        doc.controlled(at(1), "l1".into(), false);
        doc.controlled(at(2), "l1".into(), false);
        assert_eq!(doc.project().name, "moved 2");
        assert_eq!(doc.past.len(), 0, "moves enter no history");
        doc.controlled(at(3), "l1".into(), true);
        assert_eq!(doc.past.len(), 1);
        assert!(doc.gesture.is_none());
        doc.undo();
        assert_eq!(*doc.project(), first, "one undo takes the whole sweep back");

        let mut open = Document::new(first.clone());
        open.controlled(at(1), "l1".into(), false);
        open.apply(at(9), "l1".into());
        assert_eq!(
            open.past.len(),
            2,
            "an edit made during the gesture closes it first"
        );
        assert_eq!(open.past[0], first);
    }

    #[test]
    fn live_state_is_unsaved_work_that_undo_leaves_alone() {
        let mut show = Project::new("Show", FrameRate::Fps25);
        show.mode = ProjectMode::Vj;
        let mut id = 0;
        show.vj = vj::Vj::starting(|| {
            id += 1;
            format!("g{id}")
        });
        let layer = show.vj.layers[0].id.clone();
        let mut doc = Document::new(show);
        let level = |value| VjOp::LayerMaster {
            layer: layer.clone(),
            value,
        };
        doc.moved(VjOp::SetBpm { bpm: 90.0 }).unwrap();
        doc.rest();
        assert!(doc.is_dirty());
        assert!(!doc.can_undo(), "a tempo sweep is no step");

        doc.moved(level(0.2)).unwrap();
        doc.moved(level(0.4)).unwrap();
        doc.moved(VjOp::LayerBypass {
            layer: layer.clone(),
            on: true,
        })
        .unwrap();
        doc.rest();
        doc.rest();
        assert_eq!(doc.past.len(), 1, "a sweep is one step");
        doc.undo();
        let after = doc.project();
        assert_eq!(after.vj.layers[0].master, 1.0);
        assert!(after.vj.layers[0].bypass);
        assert_eq!(after.timelines[0].tempo.bpm, 90.0);
        assert!(doc.can_redo());
    }

    #[test]
    fn the_ruler_is_unsaved_work_that_undo_leaves_alone() {
        let show = Project::new("Show", FrameRate::Fps25);
        let active = show.timelines[0].id.clone();
        let mut doc = Document::new(show);
        let with = |doc: &Document, edit: fn(&mut Project)| {
            let mut project = doc.project().clone();
            edit(&mut project);
            project
        };
        let renamed = with(&doc, |p| p.name = "Other".into());
        doc.apply(renamed, active.clone());
        let in_bars = with(&doc, |p| p.ruler_bars = true);
        doc.apply_live(in_bars, active);
        assert!(doc.is_dirty());
        doc.undo();
        assert_eq!(doc.project().name, "Show");
        assert!(doc.project().ruler_bars);
        assert!(!doc.can_undo(), "the ruler was no step");
    }

    #[test]
    fn a_discrete_controller_edit_is_one_step_of_its_own() {
        let first = two_timelines();
        let mut doc = Document::new(first.clone());
        doc.controlled(
            Project {
                name: "x".into(),
                ..first.clone()
            },
            "l1".into(),
            true,
        );
        assert_eq!(doc.past.len(), 1);
        assert_eq!(doc.past[0], first);
    }

    #[test]
    fn a_gesture_survives_an_active_timeline_change_and_an_output_edit() {
        let first = two_timelines();
        let mut doc = Document::new(first.clone());
        doc.controlled(
            Project {
                name: "x".into(),
                ..first.clone()
            },
            "l1".into(),
            false,
        );
        doc.set_active("l2".into());
        edit_composition(
            &mut doc,
            Some(Composition {
                width: 640,
                height: 360,
            }),
        );
        assert!(doc.gesture.is_some());
        assert!(doc.past.is_empty());
    }

    #[test]
    fn the_active_timeline_falls_back_to_the_first_while_the_backend_names_one_that_is_gone() {
        let mut doc = Document::new(two_timelines());
        doc.set_active("l2".into());
        assert_eq!(doc.active_timeline().id, "l2");
        doc.set_active("gone".into());
        assert_eq!(doc.active_timeline().id, "l1");
    }

    #[test]
    fn a_tempo_found_for_an_opened_file_is_no_edit() {
        let mut opened = project();
        opened.assets = vec![
            serde_json::from_value(
                serde_json::json!({"id": "a1", "name": "Song", "file": "audio/song.wav"}),
            )
            .unwrap(),
        ];
        let mut doc = Document::load(opened, Some("/shows/a.xhape".into()), TL.into());
        doc.derived_bpm("a1", 126.5);
        assert_eq!(doc.project().assets[0].bpm, Some(126.5));
        assert!(doc.past.is_empty());
        assert!(!doc.is_dirty());
        // A tempo the file already has is not replaced, and an unknown asset changes nothing.
        let after = doc.clone();
        doc.derived_bpm("a1", 90.0);
        doc.derived_bpm("zzz", 90.0);
        assert_eq!(doc.project(), after.project());
    }

    #[test]
    fn a_new_document_is_unsaved_once_it_has_history_a_graph_or_a_mapping() {
        let mut doc = Document::new(project());
        assert!(!doc.is_dirty());
        edit_composition(
            &mut doc,
            Some(Composition {
                width: 640,
                height: 360,
            }),
        );
        assert!(doc.is_dirty());
        doc.output_undo();
        assert!(!doc.is_dirty());
        let base = doc.project().clone();
        doc.apply(with_gain(&base, -3.0), TL.into());
        assert!(doc.is_dirty());
    }
}
