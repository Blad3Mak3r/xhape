//! The clips of the grid (plan item V2): what each cell shows, what is on air or queued, which cell a key acts on,
//! and the edit a drop, a paste or a delete comes to. Nothing here knows Slint.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use xhape_project::VideoAsset;
use xhape_project::vj::{
    Clip, Copied, Direction, DropAt, DropSource, Playback, Tempo, Trigger, Vj, VjOp,
};

use super::grid::{ClipLabel, Row, clip_label};
pub use super::sketch::{Swatch, swatch};
use crate::timeline_view::tiles::Strip;
use crate::vj::GridState;

/// What a cell with a clip shows, which only the project changes.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipCell {
    pub id: String,
    pub label: ClipLabel,
    /// The video it plays, when it is one.
    pub asset: Option<String>,
    /// The place in the video its picture was chosen from (see [`xhape_project::vj::Clip::thumbnail`]).
    pub thumbnail: Option<f32>,
    pub swatch: Option<Swatch>,
    pub trigger: Trigger,
    pub playback: Playback,
    /// `◀`, `❚❚`, `4♩` or `×2`, as the badge of a clip that does not play forwards at its own speed.
    pub motion: String,
    pub effects: usize,
}

impl ClipCell {
    /// The small line under the name: the trigger (`N`, `P` or `T`), what happens at the end, the motion.
    pub fn meta(&self, say: &dyn Fn(&str) -> String) -> String {
        let trigger = match self.trigger {
            Trigger::Normal => "normal",
            Trigger::Piano => "piano",
            Trigger::Toggle => "toggle",
        };
        let mut parts = vec![say(&format!("vj.trigger.short.{trigger}"))];
        match self.playback {
            // A countdown stays at zero unless told otherwise.
            Playback::Loop | Playback::Hold => {}
            Playback::Once => parts.push(say("vj.playback.short.once")),
            Playback::PingPong => parts.push(say("vj.playback.short.pingPong")),
        }
        if !self.motion.is_empty() {
            parts.push(self.motion.clone());
        }
        parts.join(" · ")
    }
}

/// The cells of the shown deck: the column ids, and for each row of the headers (top first) the clip of each
/// column. A group's row has no clips, so its list is empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cells {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<ClipCell>>>,
}

impl Cells {
    pub fn clip(&self, row: usize, column: usize) -> Option<&ClipCell> {
        self.rows.get(row)?.get(column)?.as_ref()
    }

    /// The column after `column`, which a drop on the right edge of `column` goes before.
    pub fn next(&self, column: usize) -> Option<&str> {
        self.columns.get(column + 1).map(String::as_str)
    }

    /// The cell (row, column) the arrows go to from the cell `at` (none yet: the first). The rows of groups have no
    /// cells and are passed over; at an edge it stays.
    pub fn step(
        &self,
        at: Option<(usize, usize)>,
        across: i32,
        down: i32,
    ) -> Option<(usize, usize)> {
        let last = self.columns.len().checked_sub(1)?;
        let cells = |row: &usize| !self.rows[*row].is_empty();
        let Some((row, column)) = at else {
            return Some(((0..self.rows.len()).find(cells)?, 0));
        };
        let next = match down {
            0 => None,
            1.. => (row + 1..self.rows.len()).find(cells),
            _ => (0..row).rev().find(cells),
        };
        let column = column.saturating_add_signed(across as isize).min(last);
        Some((next.unwrap_or(row), column))
    }
}

/// The cells of the deck shown, laid out by the rows the headers have.
pub fn cells(vj: &Vj, videos: &[VideoAsset], rows: &[Row]) -> Cells {
    // A clip that follows a master colour is pictured in the master's colour.
    let resolved = xhape_project::vj::resolved(vj);
    let vj = &*resolved;
    let deck = vj
        .decks
        .iter()
        .find(|deck| deck.id == vj.deck)
        .or(vj.decks.first());
    let columns: Vec<String> = deck
        .map(|deck| deck.columns.iter().map(|c| c.id.clone()).collect())
        .unwrap_or_default();
    let rows = rows
        .iter()
        .map(|row| {
            let Row::Layer(row) = row else {
                return Vec::new();
            };
            let Some(layer) = vj.layers.iter().find(|layer| layer.id == row.id) else {
                return Vec::new();
            };
            columns
                .iter()
                .enumerate()
                .map(|(at, column)| {
                    let clip = layer.clips.iter().find(|clip| {
                        if layer.global {
                            clip.slot == Some(at)
                        } else {
                            clip.column.as_deref() == Some(column.as_str())
                        }
                    })?;
                    Some(cell(vj, videos, clip))
                })
                .collect()
        })
        .collect();
    Cells { columns, rows }
}

/// The cell of `clip`, of `vj` with its master colours resolved.
fn cell(vj: &Vj, videos: &[VideoAsset], clip: &Clip) -> ClipCell {
    ClipCell {
        id: clip.id.clone(),
        label: clip_label(clip, videos, &vj.graphs),
        asset: (!clip.asset.is_empty()).then(|| clip.asset.clone()),
        thumbnail: clip.thumbnail,
        swatch: clip
            .generator
            .as_ref()
            .map(|generator| swatch(generator, &vj.graphs)),
        trigger: clip.trigger,
        playback: clip.playback,
        motion: motion(clip),
        effects: clip.effects.len(),
    }
}

/// The cell of the clip `id`, on whatever deck it is.
pub fn clip_cell(vj: &Vj, videos: &[VideoAsset], id: &str) -> Option<ClipCell> {
    let resolved = xhape_project::vj::resolved(vj);
    let clip = resolved
        .layers
        .iter()
        .flat_map(|layer| &layer.clips)
        .find(|clip| clip.id == id)?;
    Some(cell(&resolved, videos, clip))
}

/// What shows on a cell of a clip that does not play forwards at its own speed.
fn motion(clip: &Clip) -> String {
    let mut parts = Vec::new();
    match clip.direction {
        Direction::Forward => {}
        Direction::Reverse => parts.push("◀".to_owned()),
        Direction::Pause => parts.push("❚❚".to_owned()),
        Direction::Random => parts.push("RND".to_owned()),
    }
    if let Tempo::Beats { beats } = clip.tempo {
        parts.push(format!("{beats}♩"));
    } else if matches!(clip.tempo, Tempo::Sync { .. }) {
        parts.push("♩".to_owned());
    } else if (clip.speed - 1.0).abs() > f32::EPSILON {
        parts.push(format!("×{}", (clip.speed * 100.0).round() / 100.0));
    }
    parts.join(" ")
}

/// How the cell of a clip is on air: playing, queued for its beat, and the time it has left.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Air {
    pub live: bool,
    /// The wait of a queued clip.
    pub wait: Option<Wait>,
    pub left: String,
}

/// How long a queued clip still waits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wait {
    /// The beats left, the one that runs included.
    pub beats: u16,
    /// How much of the launch interval is left, 1 to 0.
    pub fraction: f32,
}

pub fn air(play: &GridState, layer: &str, clip: &str) -> Air {
    let playing = play
        .playing
        .iter()
        .find(|p| p.layer == layer && p.clip == clip);
    Air {
        live: playing.is_some(),
        wait: play
            .pending
            .iter()
            .find(|waiting| waiting.clip == clip)
            .map(|waiting| Wait {
                beats: waiting.left.ceil() as u16,
                fraction: (waiting.left / f64::from(waiting.every)) as f32,
            }),
        left: playing
            .and_then(|p| p.remaining)
            .map(|s| format!("-{}", super::grid::clock(s)))
            .unwrap_or_default(),
    }
}

/// How a video is on its way to the cell, from what the worker that reads it said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Media {
    #[default]
    Ready,
    Processing,
    Failed,
    Offline,
}

/// What the grid knows of the videos: their thumbnails, whether they are read, missing or unreadable, and how far
/// the work on each is. Written as the workers answer.
#[derive(Debug, Default)]
pub struct Library {
    pub strips: HashMap<String, Arc<Strip>>,
    /// The pictures chosen for clips, by asset and the bits of the place in it; none until it is read, or when it
    /// could not be.
    pub posters: HashMap<(String, u32), Option<Arc<Strip>>>,
    /// Probed, thumbnailed and with their sound prepared, or given up on.
    pub ready: HashSet<String>,
    pub failed: HashSet<String>,
    pub offline: HashSet<String>,
    pub progress: Progress,
}

impl Library {
    /// The picture a clip of `asset` shows: the one chosen for it, or the automatic one.
    pub fn picture(&self, asset: &str, thumbnail: Option<f32>) -> Option<&Arc<Strip>> {
        thumbnail
            .and_then(|at| self.posters.get(&(asset.to_owned(), at.to_bits())))
            .and_then(Option::as_ref)
            .or_else(|| self.strips.get(asset))
    }

    /// The state of `asset`: its file missing first, then a failure, then whether it was read yet.
    pub fn media(&self, asset: &str) -> Media {
        if self.offline.contains(asset) {
            Media::Offline
        } else if self.failed.contains(asset) {
            Media::Failed
        } else if self.ready.contains(asset) {
            Media::Ready
        } else {
            Media::Processing
        }
    }
}

/// The steps the backend runs on each imported file (probing, thumbnails, decoding), as the loading bar of its clips.
#[derive(Debug, Default)]
pub struct Progress {
    steps: HashMap<String, HashMap<String, Option<f32>>>,
}

impl Progress {
    /// A step of `asset` started, moved or ended (`done`).
    pub fn update(&mut self, asset: &str, stage: &str, fraction: Option<f32>, done: bool) {
        let steps = self.steps.entry(asset.to_owned()).or_default();
        if done {
            steps.remove(stage);
        } else {
            steps.insert(stage.to_owned(), fraction);
        }
        if steps.is_empty() {
            self.steps.remove(asset);
        }
    }

    /// How far the work on `asset` is: `None` when there is none, `Some(None)` while no step can tell, else the
    /// mean of the steps that can.
    pub fn shown(&self, asset: &str) -> Option<Option<f32>> {
        let steps = self.steps.get(asset)?;
        let known: Vec<f32> = steps.values().flatten().copied().collect();
        Some((!known.is_empty()).then(|| known.iter().sum::<f32>() / known.len() as f32))
    }
}

/// What pressing the picture of a cell does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Launch(String),
    /// An empty cell stops the layer.
    Stop,
    /// A clip of a file that is gone has nothing to play: it is only selected.
    Select(String),
}

pub fn press(clip: Option<&ClipCell>, media: Media) -> Press {
    match clip {
        None => Press::Stop,
        Some(clip) if media == Media::Offline => Press::Select(clip.id.clone()),
        Some(clip) => Press::Launch(clip.id.clone()),
    }
}

// ---- Pictures ----

/// The colour of `#rgb` or `#rrggbb`; white when it is not one.
pub fn hex(text: &str) -> [u8; 3] {
    let digits = text.trim().trim_start_matches('#');
    let value = |s: &str| u8::from_str_radix(s, 16).ok();
    match digits.len() {
        3 => {
            let at = |i: usize| value(&digits[i..=i]).map(|d| d * 17);
            (|| Some([at(0)?, at(1)?, at(2)?]))()
        }
        6 => (|| {
            Some([
                value(&digits[0..2])?,
                value(&digits[2..4])?,
                value(&digits[4..6])?,
            ])
        })(),
        _ => None,
    }
    .unwrap_or([255; 3])
}

/// The picture of a strip at `position` (0 to 1) of the video: its size and RGBA pixels.
pub fn frame(strip: &Strip, position: f64) -> Option<(u32, u32, Vec<u8>)> {
    if strip.count == 0 || strip.tile_w == 0 || strip.tile_h == 0 {
        return None;
    }
    let at = ((position.clamp(0.0, 1.0) * f64::from(strip.count)) as u32).min(strip.count - 1);
    let row = (strip.tile_w * strip.count) as usize * 4;
    let (x, w) = ((at * strip.tile_w) as usize * 4, strip.tile_w as usize * 4);
    let mut pixels = Vec::with_capacity(w * strip.tile_h as usize);
    for y in 0..strip.tile_h as usize {
        pixels.extend_from_slice(strip.rgba.get(y * row + x..y * row + x + w)?);
    }
    Some((strip.tile_w, strip.tile_h, pixels))
}

// ---- Selection and clipboard ----

/// The cell the keys act on: a clip, or an empty slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub clip: Option<String>,
    // The inspector and clipboard still follow the primary clip.
    additional: Vec<String>,
    /// An empty slot, by layer and column.
    pub slot: Option<(String, String)>,
}

impl Selection {
    pub fn clip(clip: &str) -> Self {
        Self {
            clip: Some(clip.to_owned()),
            ..Self::default()
        }
    }

    pub fn slot(layer: &str, column: &str) -> Self {
        Self {
            slot: Some((layer.to_owned(), column.to_owned())),
            ..Self::default()
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.clip.as_deref() == Some(id) || self.additional.iter().any(|clip| clip == id)
    }

    pub fn toggle(&mut self, id: &str) {
        self.slot = None;
        if self.clip.as_deref() == Some(id) {
            self.clip = self.additional.pop();
        } else if let Some(at) = self.additional.iter().position(|clip| clip == id) {
            self.additional.remove(at);
        } else if let Some(previous) = self.clip.replace(id.to_owned()) {
            self.additional.push(previous);
        }
    }

    /// Makes `id` the clip the inspector shows; the others of its selection stay selected with it. A clip outside the
    /// selection is selected alone.
    pub fn focus(&mut self, id: &str) {
        if !self.contains(id) {
            *self = Self::clip(id);
        } else if let Some(at) = self.additional.iter().position(|clip| clip == id)
            && let Some(before) = self.clip.replace(id.to_owned())
        {
            self.additional[at] = before;
        }
    }

    /// Selects the clips of the rectangle from the cell `from` to the cell `to` (row, column). The clip at `from` goes
    /// on being the one the inspector shows, so the next range starts there too.
    pub fn range(grid: &Cells, from: (usize, usize), to: (usize, usize)) -> Self {
        let span = |a: usize, b: usize| a.min(b)..=a.max(b);
        let mut ids: Vec<String> = span(from.0, to.0)
            .flat_map(|row| span(from.1, to.1).map(move |column| (row, column)))
            .filter_map(|(row, column)| Some(grid.clip(row, column)?.id.clone()))
            .collect();
        let first = [from, to]
            .into_iter()
            .find_map(|(row, column)| grid.clip(row, column))
            .and_then(|clip| ids.iter().position(|id| *id == clip.id))
            .unwrap_or(0);
        Self {
            clip: (!ids.is_empty()).then(|| ids.remove(first)),
            additional: ids,
            slot: None,
        }
    }

    /// The clips the edits act on, in grid order: those of the selection that the grid shows, or the only one.
    pub fn clips(&self, grid: &Cells) -> Vec<String> {
        if self.additional.is_empty() {
            return self.clip.iter().cloned().collect();
        }
        grid.rows
            .iter()
            .flatten()
            .flatten()
            .filter(|cell| self.contains(&cell.id))
            .map(|cell| cell.id.clone())
            .collect()
    }

    /// `op` for each clip of the selection, when it is a choice they can share and is made on one of them.
    pub fn spread(&self, grid: &Cells, mut op: VjOp) -> Vec<VjOp> {
        match op.shared_clip() {
            Some(clip) if self.contains(clip) => self
                .clips(grid)
                .into_iter()
                .map(|id| {
                    let mut op = op.clone();
                    if let Some(clip) = op.shared_clip() {
                        *clip = id;
                    }
                    op
                })
                .collect(),
            _ => vec![op],
        }
    }

    /// Move only visible clips, in grid order, as one undoable edit.
    pub fn drop_clips(
        &self,
        grid: &Cells,
        clip: &str,
        layer: &str,
        at: DropAt,
        over: Option<&str>,
    ) -> Option<VjOp> {
        let mut op = drop_op(clip, layer, at, over)?;
        if !self.additional.is_empty()
            && self.contains(clip)
            && let VjOp::DropClips { sources, .. } = &mut op
        {
            *sources = self
                .clips(grid)
                .into_iter()
                .map(|clip| DropSource::Clip { clip })
                .collect();
            if !sources
                .iter()
                .any(|source| matches!(source, DropSource::Clip { clip: id } if id == clip))
            {
                return None;
            }
        }
        Some(op)
    }

    /// The layer and the column a paste goes to: the selected clip's cell, or the selected slot.
    pub fn target(&self, vj: &Vj) -> Option<(String, String)> {
        if let Some(clip) = &self.clip {
            let (layer, found) = vj.find_clip(clip)?;
            let column = if layer.global {
                vj.decks
                    .iter()
                    .find(|deck| deck.id == vj.deck)?
                    .columns
                    .get(found.slot?)?
                    .id
                    .clone()
            } else {
                found.column.clone()?
            };
            return Some((layer.id.clone(), column));
        }
        self.slot.clone()
    }

    /// Whether what it names is still on the grid.
    pub fn is_live(&self, vj: &Vj) -> bool {
        self.clip
            .as_ref()
            .is_none_or(|clip| vj.find_clip(clip).is_some())
    }
}

/// What the clipboard holds of the clips `ids` of the deck shown: each with its place among them.
pub fn copy(vj: &Vj, ids: &[String]) -> Vec<Copied> {
    let Some(deck) = vj.shown_deck() else {
        return Vec::new();
    };
    // The layers are listed bottom first.
    let found: Vec<(usize, usize, &Clip)> = vj
        .layers
        .iter()
        .rev()
        .enumerate()
        .flat_map(|(row, layer)| layer.clips.iter().map(move |clip| (row, clip)))
        .filter(|(_, clip)| ids.contains(&clip.id))
        .filter_map(|(row, clip)| {
            let column = match &clip.column {
                Some(id) => deck.columns.iter().position(|column| column.id == *id),
                None => clip.slot,
            };
            Some((row, column?, clip))
        })
        .collect();
    let top = found.iter().map(|(row, ..)| *row).min().unwrap_or(0);
    let left = found
        .iter()
        .map(|(_, column, _)| *column)
        .min()
        .unwrap_or(0);
    found
        .into_iter()
        .map(|(row, column, clip)| Copied {
            clip: clip.clone(),
            down: row - top,
            across: column - left,
        })
        .collect()
}

/// Puts copies of what the clipboard holds on the grid from the cell of `layer` under `column`, in place of what is there.
pub fn paste(clips: &[Copied], layer: &str, column: &str) -> VjOp {
    VjOp::PasteClips {
        clips: clips.to_vec(),
        layer: layer.to_owned(),
        column: column.to_owned(),
    }
}

pub fn remove(clip: &str) -> VjOp {
    VjOp::RemoveClip {
        clip: clip.to_owned(),
    }
}

// ---- Drag and drop ----

const DRAG: &str = "clip:";

/// What a drag from a cell carries as plain text.
pub fn payload(clip: &str) -> String {
    format!("{DRAG}{clip}")
}

/// The clip a payload names.
pub fn dragged(text: &str) -> Option<&str> {
    text.strip_prefix(DRAG).filter(|id| !id.is_empty())
}

/// Where on a cell the pointer is: its left edge or right edge mean the gap between two clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Middle,
    Right,
}

impl Edge {
    pub fn of(index: i32) -> Self {
        match index {
            i32::MIN..=-1 => Self::Left,
            0 => Self::Middle,
            _ => Self::Right,
        }
    }
}

/// Where a drop on the cell of `column` lands: on it, or in a new column before it or before the next one.
pub fn drop_at(edge: Edge, column: &str, next: Option<&str>) -> DropAt {
    let before = |column: &str| DropAt::Before {
        column: column.to_owned(),
    };
    match edge {
        Edge::Middle => DropAt::Cell {
            column: column.to_owned(),
        },
        Edge::Left => before(column),
        Edge::Right => next.map_or(DropAt::End, before),
    }
}

/// The edit of dropping the clip `clip` on `layer` at `at`. A clip dropped on its own cell changes nothing.
pub fn drop_op(clip: &str, layer: &str, at: DropAt, over: Option<&str>) -> Option<VjOp> {
    if clip.is_empty() {
        return None;
    }
    if matches!(at, DropAt::Cell { .. }) && over == Some(clip) {
        return None;
    }
    Some(VjOp::DropClips {
        sources: vec![DropSource::Clip {
            clip: clip.to_owned(),
        }],
        layer: layer.to_owned(),
        at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::ProjectMode;
    use xhape_project::vj::Generator;

    fn show() -> xhape_project::Project {
        let mut project = xhape_project::Project::new("Show", xhape_core::FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut n = 0;
        project.vj = Vj::starting(&mut || {
            n += 1;
            format!("g{n}")
        });
        project
    }

    /// Applies `op` with ids `n1`, `n2`, ...
    fn put(project: &mut xhape_project::Project, op: VjOp) {
        // Past the ids of the ops before.
        let clips = project.vj.layers.iter().map(|layer| layer.clips.len());
        let mut n = 10 * clips.sum::<usize>();
        xhape_project::vj::apply(project, op, || {
            n += 1;
            format!("n{n}")
        })
        .unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn the_arrows_should_pass_over_groups_and_stay_at_the_edges() {
        let grid = Cells {
            columns: vec!["a".into(), "b".into()],
            rows: vec![Vec::new(), vec![None, None], Vec::new(), vec![None, None]],
        };
        assert_eq!(grid.step(None, 1, 0), Some((1, 0)));
        assert_eq!(grid.step(Some((1, 1)), 1, 0), Some((1, 1)));
        assert_eq!(grid.step(Some((1, 1)), 0, 1), Some((3, 1)));
        assert_eq!(grid.step(Some((1, 1)), 0, -1), Some((1, 1)));
        assert_eq!(Cells::default().step(None, 0, 1), None);
    }

    #[test]
    fn a_new_show_should_have_a_row_of_empty_cells_for_each_layer() {
        let project = show();
        let rows = super::super::grid::rows(&project.vj, &project.videos, &GridState::default());
        let grid = cells(&project.vj, &project.videos, &rows);
        assert_eq!(grid.rows.len(), rows.len());
        assert!(!grid.columns.is_empty());
        assert!(grid.rows.iter().all(|row| row.len() == grid.columns.len()));
        assert!(grid.rows.iter().flatten().all(Option::is_none));
    }

    #[test]
    fn a_dropped_generator_should_show_in_its_cell() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[1].id.clone();
        let op = VjOp::DropClips {
            sources: vec![DropSource::Generator {
                generator: Generator::Solid {
                    colour: "#ff0000".into(),
                },
            }],
            layer: layer.clone(),
            at: DropAt::Cell { column },
        };
        put(&mut project, op);
        let rows = super::super::grid::rows(&project.vj, &project.videos, &GridState::default());
        let grid = cells(&project.vj, &project.videos, &rows);
        // The first layer is the bottom one: the last row.
        let clip = grid.rows.last().unwrap()[1].as_ref().expect("a clip");
        assert_eq!(
            &clip.swatch.as_ref().unwrap().rgba[..3],
            &[255, 0, 0],
            "the colour of the generator"
        );
        assert!(clip.asset.is_none());
        assert_eq!(
            clip.meta(&|key| key.rsplit('.').next().unwrap().to_owned()),
            "normal"
        );
    }

    #[test]
    fn dragging_a_selection_moves_visible_clips_in_grid_order() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[0].id.clone();
        put(
            &mut project,
            VjOp::DropClips {
                sources: vec![
                    DropSource::Generator {
                        generator: Generator::Solid {
                            colour: "#ff0000".into()
                        }
                    };
                    2
                ],
                layer: layer.clone(),
                at: DropAt::Cell { column },
            },
        );
        let rows = super::super::grid::rows(&project.vj, &project.videos, &GridState::default());
        let grid = cells(&project.vj, &project.videos, &rows);
        let row = grid.rows.last().unwrap();
        let first = &row[0].as_ref().unwrap().id;
        let second = &row[1].as_ref().unwrap().id;
        let mut selection = Selection::clip(second);
        selection.toggle("hidden");
        selection.toggle(first);
        let target = project.vj.layers[1].id.clone();
        let op = selection
            .drop_clips(
                &grid,
                second,
                &target,
                DropAt::Cell {
                    column: grid.columns[0].clone(),
                },
                None,
            )
            .unwrap();
        put(&mut project, op);
        let moved = cells(&project.vj, &project.videos, &rows);
        let moved = &moved.rows[moved.rows.len() - 2];
        assert_eq!(&moved[0].as_ref().unwrap().id, first);
        assert_eq!(&moved[1].as_ref().unwrap().id, second);
        selection.toggle(first);
        selection.toggle("hidden");
        assert_eq!(selection, Selection::clip(second));
    }

    /// A show with a clip on the two first columns of its two first layers, and the cells of it.
    fn block() -> (xhape_project::Project, Cells) {
        let mut project = show();
        let column = project.vj.decks[0].columns[0].id.clone();
        for at in 0..2 {
            let op = VjOp::DropClips {
                sources: vec![
                    DropSource::Generator {
                        generator: Generator::Bars
                    };
                    2
                ],
                layer: project.vj.layers[at].id.clone(),
                at: DropAt::Cell {
                    column: column.clone(),
                },
            };
            put(&mut project, op);
        }
        let grid = seen(&project);
        (project, grid)
    }

    fn seen(project: &xhape_project::Project) -> Cells {
        let rows = super::super::grid::rows(&project.vj, &project.videos, &GridState::default());
        cells(&project.vj, &project.videos, &rows)
    }

    #[test]
    fn a_range_should_take_the_clips_of_the_rectangle_and_keep_where_it_began() {
        let (_, grid) = block();
        let last = grid.rows.len() - 1;
        let range = Selection::range(&grid, (last, 1), (last - 1, 0));
        assert_eq!(range.clips(&grid).len(), 4);
        assert_eq!(range.clip, grid.clip(last, 1).map(|clip| clip.id.clone()));
        let row = Selection::range(&grid, (last, 0), (last, 5));
        assert_eq!(row.clips(&grid).len(), 2);
        assert_eq!(
            Selection::range(&grid, (last, 4), (last, 5)),
            Selection::default()
        );
    }

    #[test]
    fn a_right_click_should_keep_the_selection_it_falls_on() {
        let mut selection = Selection::clip("a");
        selection.toggle("b");
        selection.focus("a");
        assert_eq!(selection.clip.as_deref(), Some("a"));
        assert!(selection.contains("b"));
        selection.focus("c");
        assert_eq!(selection, Selection::clip("c"));
    }

    #[test]
    fn a_choice_should_go_to_every_clip_selected_and_a_number_to_its_own() {
        let (_, grid) = block();
        let last = grid.rows.len() - 1;
        let all = Selection::range(&grid, (last, 0), (last - 1, 1));
        let clip = all.clip.clone().unwrap();
        let trigger = |clip: &str| VjOp::ClipTrigger {
            clip: clip.to_owned(),
            trigger: Trigger::Piano,
        };
        assert_eq!(all.spread(&grid, trigger(&clip)).len(), 4);
        assert_eq!(all.spread(&grid, trigger("other")), [trigger("other")]);
        let speed = VjOp::ClipSpeed { clip, value: 2.0 };
        assert_eq!(all.spread(&grid, speed.clone()), [speed]);
    }

    #[test]
    fn several_clips_should_be_pasted_as_they_were_placed() {
        let (mut project, grid) = block();
        let last = grid.rows.len() - 1;
        // The two of a diagonal: the bottom left and the top right.
        let mut diagonal = Selection::clip(&grid.clip(last, 0).unwrap().id);
        diagonal.toggle(&grid.clip(last - 1, 1).unwrap().id);
        let copied = copy(&project.vj, &diagonal.clips(&grid));
        // From the last column of the bottom layer: a column is added, and the block goes up to fit.
        let bottom = project.vj.layers[0].id.clone();
        let columns = grid.columns.len();
        let op = paste(&copied, &bottom, grid.columns.last().unwrap());
        put(&mut project, op);
        let after = seen(&project);
        assert_eq!(after.columns.len(), columns + 1);
        assert!(after.clip(last, columns - 1).is_some());
        assert!(after.clip(last - 1, columns).is_some());
        assert!(after.clip(last, columns).is_none());
        assert!(after.clip(last - 1, columns - 1).is_none());
    }

    #[test]
    fn the_air_should_name_what_plays_and_what_waits() {
        let mut play = GridState::default();
        play.pending.push(xhape_video::PendingClip {
            clip: "c2".into(),
            left: 2.5,
            every: 4,
        });
        let idle = air(&play, "l", "c1");
        assert_eq!(idle, Air::default());
        let wait = Wait {
            beats: 3,
            fraction: 0.625,
        };
        assert_eq!(air(&play, "l", "c2").wait, Some(wait));
    }

    #[test]
    fn a_payload_should_name_the_clip_and_nothing_else() {
        assert_eq!(dragged(&payload("c7")), Some("c7"));
        assert_eq!(dragged("clip:"), None);
        assert_eq!(dragged("c7"), None);
    }

    #[test]
    fn the_edges_of_a_cell_should_open_a_column_and_the_last_one_ends_the_deck() {
        assert_eq!(
            drop_at(Edge::Middle, "a", Some("b")),
            DropAt::Cell { column: "a".into() }
        );
        assert_eq!(
            drop_at(Edge::Left, "a", Some("b")),
            DropAt::Before { column: "a".into() }
        );
        assert_eq!(
            drop_at(Edge::Right, "a", Some("b")),
            DropAt::Before { column: "b".into() }
        );
        assert_eq!(drop_at(Edge::Right, "z", None), DropAt::End);
        assert_eq!(Edge::of(-1), Edge::Left);
        assert_eq!(Edge::of(1), Edge::Right);
    }

    #[test]
    fn a_clip_dropped_on_its_own_cell_should_change_nothing() {
        let here = DropAt::Cell { column: "a".into() };
        assert_eq!(drop_op("c1", "l", here.clone(), Some("c1")), None);
        assert!(drop_op("c1", "l", here.clone(), Some("c2")).is_some());
        // The gap before its own cell is still a move.
        let gap = DropAt::Before { column: "a".into() };
        assert!(drop_op("c1", "l", gap, Some("c1")).is_some());
        assert_eq!(drop_op("", "l", here, None), None);
    }

    #[test]
    fn a_paste_should_go_to_the_cell_of_the_selected_clip_or_slot() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[0].id.clone();
        assert_eq!(
            Selection::slot(&layer, &column).target(&project.vj),
            Some((layer.clone(), column.clone()))
        );
        put(
            &mut project,
            VjOp::DropClips {
                sources: vec![DropSource::Generator {
                    generator: Generator::Bars,
                }],
                layer: layer.clone(),
                at: DropAt::Cell {
                    column: column.clone(),
                },
            },
        );
        let clip = project.vj.layers[0].clips[0].id.clone();
        let selection = Selection::clip(&clip);
        assert_eq!(selection.target(&project.vj), Some((layer, column)));
        assert!(selection.is_live(&project.vj));
        assert!(!Selection::clip("gone").is_live(&project.vj));
        assert_eq!(Selection::default().target(&project.vj), None);
    }

    #[test]
    fn a_colour_should_read_in_three_or_six_digits() {
        assert_eq!(hex("#ff8000"), [255, 128, 0]);
        assert_eq!(hex("#f80"), [255, 136, 0]);
        assert_eq!(hex("nope"), [255; 3]);
    }

    #[test]
    fn a_frame_should_be_cut_out_of_the_strip() {
        // Two tiles of 2x1: the first red, the second blue.
        let strip = Strip {
            tile_w: 2,
            tile_h: 1,
            count: 2,
            seconds: 1.0,
            rgba: vec![
                255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
            ],
        };
        assert_eq!(frame(&strip, 0.0).unwrap().2[0], 255);
        let (w, h, last) = frame(&strip, 1.0).unwrap();
        assert_eq!((w, h, last[2]), (2, 1, 255));
    }

    #[test]
    fn a_clip_that_does_not_play_plainly_should_say_so() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[0].id.clone();
        put(
            &mut project,
            VjOp::DropClips {
                sources: vec![DropSource::Generator {
                    generator: Generator::Bars,
                }],
                layer,
                at: DropAt::Cell { column },
            },
        );
        let mut clip = project.vj.layers[0].clips[0].clone();
        assert_eq!(motion(&clip), "");
        clip.direction = Direction::Reverse;
        clip.speed = 2.0;
        assert_eq!(motion(&clip), "◀ ×2");
    }

    #[test]
    fn a_video_should_be_offline_then_failed_then_processing_until_it_is_read() {
        let mut library = Library::default();
        assert_eq!(library.media("v"), Media::Processing);
        library.ready.insert("v".into());
        assert_eq!(library.media("v"), Media::Ready);
        library.failed.insert("v".into());
        assert_eq!(library.media("v"), Media::Failed);
        library.offline.insert("v".into());
        assert_eq!(library.media("v"), Media::Offline);
    }

    #[test]
    fn the_progress_of_a_file_should_average_its_steps_and_end_with_the_last_one() {
        let mut progress = Progress::default();
        assert_eq!(progress.shown("a"), None);
        progress.update("a", "probe", None, false);
        assert_eq!(progress.shown("a"), Some(None));
        progress.update("a", "thumbs", Some(0.5), false);
        progress.update("a", "sound", Some(1.0), false);
        assert_eq!(progress.shown("a"), Some(Some(0.75)));
        progress.update("a", "probe", None, true);
        progress.update("a", "thumbs", None, true);
        progress.update("a", "sound", None, true);
        assert_eq!(progress.shown("a"), None);
    }

    #[test]
    fn a_press_should_launch_a_clip_stop_on_an_empty_cell_and_only_select_an_offline_one() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.decks[0].columns[0].id.clone();
        put(
            &mut project,
            VjOp::DropClips {
                sources: vec![DropSource::Generator {
                    generator: Generator::Bars,
                }],
                layer,
                at: DropAt::Cell { column },
            },
        );
        let rows = super::super::grid::rows(&project.vj, &project.videos, &GridState::default());
        let grid = cells(&project.vj, &project.videos, &rows);
        let clip = grid.rows.last().unwrap()[0].clone();
        let id = clip.as_ref().unwrap().id.clone();
        assert_eq!(
            press(clip.as_ref(), Media::Ready),
            Press::Launch(id.clone())
        );
        assert_eq!(press(clip.as_ref(), Media::Offline), Press::Select(id));
        assert_eq!(press(None, Media::Ready), Press::Stop);
    }
}
