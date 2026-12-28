//! The VJ screen of the Slint app: the models of `ui/vj.slint` and what is written into them. What the screen
//! says is `xhape_app::vj_view`; this keeps what it last drew and writes only what differs, so a frame of a
//! playing show costs the rows that moved and the few values that changed (the beat, the timecode, the faders).

use std::collections::HashMap;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::analysis::{Levels, SourceState};
use xhape_app::timecode_in::InputStatus;
use xhape_app::video::RecordState;
use xhape_app::vj::GridState;
use xhape_app::vj::hardware::VjHardwareStats;
use xhape_app::vj_view::bar::{self, Quantize, Signal, Taps};
use xhape_app::vj_view::cells::{self, Cells, ClipCell, Library, Media, Selection};
use xhape_app::vj_view::grid::{self, BlendRow, GroupRow, LayerRow, Pick, Row};
use xhape_app::vj_view::status;
use xhape_core::FrameRate;
use xhape_project::vj::{ClockSource, Side};
use xhape_project::{Project, VjOp};

use crate::editor::rate_key;
use crate::live::Say;
use crate::{
    AnalysisState, MenuEntry, MenuKind, VjCell, VjColumn, VjData, VjDeck, VjLayer, VjPlay, VjRow,
    VjWindow,
};

/// What the clock and the meter are given on a frame, besides the project and what the grid plays.
#[derive(Default)]
pub struct Inputs<'a> {
    /// The transport's frame and whether it plays.
    pub frame: u64,
    pub playing: bool,
    pub incoming: Option<&'a InputStatus>,
    pub levels: Option<&'a Levels>,
    /// The last sample of the load of the computer, and what the recording is doing.
    pub stats: Option<&'a VjHardwareStats>,
    pub record: Option<&'a RecordState>,
    /// What is known of the videos of the clips, and the cell the keys act on.
    pub library: Option<&'a Library>,
    pub selection: Option<&'a Selection>,
}

/// The cell a click or a drop on the grid names, as the project has it.
#[derive(Debug, Clone)]
pub struct Target {
    pub layer: String,
    pub column: String,
    /// The column after it, which a drop on its right edge goes before.
    pub next: Option<String>,
    pub clip: Option<ClipCell>,
}

/// What a cell shows that the frame changes; only the cells whose look changed are written.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    live: bool,
    wait: Option<cells::Wait>,
    selected: bool,
    left: String,
    progress: f32,
}

impl Look {
    const IDLE: Self = Self {
        live: false,
        wait: None,
        selected: false,
        left: String::new(),
        progress: -1.0,
    };
}

/// A picture of RGBA pixels.
pub(crate) fn picture(width: u32, height: u32, pixels: &[u8]) -> slint::Image {
    slint::Image::from_rgba8(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(pixels, width, height),
    )
}

/// Where in a video the picture of its clip is taken, as a fraction of its length.
pub(crate) const THUMB_AT: f64 = 0.3;

/// The models of a row that a frame writes without drawing the rest of the row again.
#[derive(Default)]
struct RowModels {
    cells: Rc<VecModel<VjCell>>,
    /// One row each.
    layer: Rc<VecModel<VjLayer>>,
    play: Rc<VecModel<VjPlay>>,
    progress: Rc<VecModel<f32>>,
}

/// Writes `values` into `model`: only the rows that differ, or all of them when their number changed.
fn put_all<T: Clone + PartialEq + 'static>(model: &VecModel<T>, values: Vec<T>) {
    if model.row_count() != values.len() {
        model.set_vec(values);
        return;
    }
    for (at, value) in values.into_iter().enumerate() {
        if model.row_data(at).as_ref() != Some(&value) {
            model.set_row_data(at, value);
        }
    }
}

/// Writes the only row of `model`, when it differs.
fn put_only<T: Clone + PartialEq + 'static>(model: &VecModel<T>, value: T) {
    match model.row_data(0) {
        None => model.push(value),
        Some(shown) if shown != value => model.set_row_data(0, value),
        Some(_) => {}
    }
}

fn entry(kind: MenuKind, label: String) -> MenuEntry {
    MenuEntry {
        kind,
        label: label.into(),
        shortcut: Default::default(),
        checked: false,
        disabled: false,
        flag: Default::default(),
        sub: ModelRc::default(),
    }
}

#[derive(Default)]
pub struct VjView {
    grid_rows: Rc<VecModel<VjRow>>,
    decks: Rc<VecModel<VjDeck>>,
    columns: Rc<VecModel<VjColumn>>,
    /// The models of each row of `grid_rows`.
    models: Vec<RowModels>,
    blends: Rc<VecModel<MenuEntry>>,
    transitions: Rc<VecModel<MenuEntry>>,
    menu: Rc<VecModel<MenuEntry>>,
    /// The rows as the backend gave them, top first, for the ids the callbacks name by position.
    rows: Vec<Row>,
    /// The rows of the blend select and of the transition select, each with what picking it does.
    blend_rows: Vec<BlendRow>,
    transition_rows: Vec<BlendRow>,
    taps: Taps,
    /// The cells as the project made them, and the look of each as it is drawn.
    pub(crate) grid: Cells,
    looks: Vec<Look>,
    /// The pictures of the clips on air whose cells are on another deck, by clip.
    away: HashMap<String, slint::Image>,
    /// The project changed since the decks, columns and blend rows were made.
    dirty: bool,
    /// Only values of the project moved since then.
    moved: bool,
}

impl VjView {
    pub fn attach(&self, window: &VjWindow) {
        let data = window.global::<VjData>();
        data.set_rows(ModelRc::from(self.grid_rows.clone()));
        data.set_decks(ModelRc::from(self.decks.clone()));
        data.set_columns(ModelRc::from(self.columns.clone()));
        data.set_blends(ModelRc::from(self.blends.clone()));
        data.set_transitions(ModelRc::from(self.transitions.clone()));
        data.set_menu(ModelRc::from(self.menu.clone()));
    }

    /// The project changed: the decks, columns and blend rows are made again on the next draw.
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    /// Values of the project moved, as a fader does many times a second: the next draw writes only the cells
    /// that show something else. Drawing every cell again takes longer than the next move to come.
    pub fn moved(&mut self) {
        self.moved = true;
    }

    /// The row `at` of the headers (rows are listed top first): a layer or a group.
    pub fn row(&self, at: i32) -> Option<&Row> {
        self.rows.get(usize::try_from(at).ok()?)
    }

    /// The layer on row `at`, when the row is one.
    pub fn layer(&self, at: i32) -> Option<&LayerRow> {
        self.row(at)?.layer()
    }

    /// The group on row `at`, when the row is one.
    pub fn group(&self, at: i32) -> Option<&GroupRow> {
        self.row(at)?.group()
    }

    /// The cell on row `row` (top first) under column `column`: a layer's, not a group's.
    pub fn target(&self, row: i32, column: i32) -> Option<Target> {
        let layer = self.layer(row)?;
        let at = usize::try_from(column).ok()?;
        Some(Target {
            layer: layer.id.clone(),
            column: self.grid.columns.get(at)?.clone(),
            next: self.grid.next(at).map(str::to_owned),
            clip: self.grid.clip(usize::try_from(row).ok()?, at).cloned(),
        })
    }

    /// Where the layer `layer` has its cell under the column `column`: the row and the column.
    pub fn place(&self, layer: &str, column: &str) -> Option<(usize, usize)> {
        let row = self
            .rows
            .iter()
            .position(|row| row.layer().is_some_and(|row| row.id == layer))?;
        let column = self.grid.columns.iter().position(|id| id == column)?;
        Some((row, column))
    }

    /// The edit of picking row `at` of the blend select on header row `row`, of a layer or of a group.
    pub fn blend_edit(&self, row: i32, at: i32) -> Option<VjOp> {
        let picked = self.blend_rows.get(usize::try_from(at).ok()?)?;
        match self.row(row)? {
            Row::Layer(layer) => grid::blend_edit(&layer.id, picked),
            Row::Group(group) => grid::group_blend_edit(&group.id, picked),
        }
    }

    /// The row `at` of the transition select, for the edit [`grid::transition_edit`] makes of it.
    pub fn transition_row(&self, at: i32) -> Option<&BlendRow> {
        self.transition_rows.get(usize::try_from(at).ok()?)
    }

    /// A tap of the Tap key now: the edit it asks for once there are two.
    pub fn tap(&mut self) -> Option<VjOp> {
        self.taps.tap(std::time::Instant::now())
    }

    /// Shows the rows of a context menu.
    pub fn set_menu(&self, rows: ModelRc<MenuEntry>) {
        self.menu.set_vec(rows.iter().collect::<Vec<_>>());
    }

    /// Puts the project, what the grid plays and the clock into the window: only what differs is written.
    pub fn draw(
        &mut self,
        window: &VjWindow,
        project: &Project,
        play: &GridState,
        inputs: &Inputs<'_>,
        say: &Say<'_>,
    ) {
        let data = window.global::<VjData>();
        let rows = grid::rows(&project.vj, &project.videos, play);
        let timeline = project.timelines.first();
        let bpm = timeline.map_or(120.0, |t| t.tempo.bpm);
        let rate = timeline.map_or(FrameRate::Fps25, |t| t.timecode.frame_rate);
        let start = timeline.map_or(0, |t| t.timecode.start);
        let bar = bar::bar(&project.vj, bpm, play);

        let rebuilt = std::mem::take(&mut self.dirty);
        let moved = std::mem::take(&mut self.moved);
        let none = Library::default();
        let library = inputs.library.unwrap_or(&none);
        if rebuilt || moved {
            self.rebuild(&data, project, &rows, library, say, rebuilt);
        }
        self.picture_away(project, &rows, library);
        self.draw_layers(&rows, say, rebuilt);
        self.draw_cells(&rows, play, library, inputs.selection);
        self.draw_columns(play);
        self.rows = rows;

        self.write_bar(&data, &bar, play, say);
        let face = bar::face(
            project.vj.clock,
            if inputs.playing || inputs.frame != 0 {
                inputs.frame
            } else {
                start
            },
            rate,
            inputs.incoming,
        );
        let internal = project.vj.clock == ClockSource::Internal;
        put(&data.get_timecode(), &face.text, || {
            data.set_timecode(face.text.as_str().into());
        });
        let rate_text = (say.plain)(rate_key(face.rate));
        put(&data.get_rate(), &rate_text, || {
            data.set_rate(rate_text.as_str().into());
        });
        if data.get_clock_playing() != (internal && inputs.playing) {
            data.set_clock_playing(internal && inputs.playing);
        }
        let signal = if internal {
            0
        } else {
            match Signal::of(inputs.incoming) {
                Signal::Unset => 0,
                Signal::Missing => 1,
                Signal::Error => 2,
                Signal::Waiting => 3,
                Signal::Stopped => 4,
                Signal::Running => 5,
            }
        };
        if data.get_signal() != signal {
            data.set_signal(signal);
        }
        self.write_levels(&data, inputs.levels, say);
        write_status(&data, inputs.stats, inputs.record);
    }

    /// The decks, the columns, the cells and the blend rows, which only the project changes. `whole` writes every
    /// cell, for a change that is not of the project (the picture of a video was read).
    fn rebuild(
        &mut self,
        data: &VjData<'_>,
        project: &Project,
        rows: &[Row],
        library: &Library,
        say: &Say<'_>,
        whole: bool,
    ) {
        let decks = grid::decks(&project.vj);
        put_all(
            &self.decks,
            decks
                .iter()
                .map(|deck| VjDeck {
                    id: deck.id.as_str().into(),
                    name: deck
                        .name
                        .text(|n| (say.with)("vj.deck.default", &n.to_string()))
                        .into(),
                    columns: deck.columns as i32,
                    on: deck.on,
                })
                .collect::<Vec<_>>(),
        );
        let shown = project
            .vj
            .decks
            .iter()
            .find(|deck| deck.id == project.vj.deck)
            .or(project.vj.decks.first());
        let lit = |at| self.columns.row_data(at).is_some_and(|column| column.live);
        put_all(
            &self.columns,
            shown
                .map(|deck| {
                    deck.columns
                        .iter()
                        .enumerate()
                        .map(|(at, column)| VjColumn {
                            id: column.id.as_str().into(),
                            number: at as i32 + 1,
                            name: column.name.clone().unwrap_or_default().into(),
                            // `draw_columns` says which it is.
                            live: lit(at),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        );
        let grid = cells::cells(&project.vj, &project.videos, rows);
        let old = std::mem::replace(&mut self.grid, grid);
        self.away.clear();
        let columns = self.grid.columns.len();
        self.models.resize_with(rows.len(), RowModels::default);
        let make = |clip: Option<&ClipCell>| match clip {
            Some(clip) => slint_cell(clip, library, say),
            None => VjCell {
                progress: -1.0,
                ..VjCell::default()
            },
        };
        if !whole && old.columns == self.grid.columns && old.rows.len() == self.grid.rows.len() {
            for (r, models) in self.models.iter().enumerate() {
                for c in 0..columns {
                    let clip = self.grid.clip(r, c);
                    if clip != old.clip(r, c) {
                        models.cells.set_row_data(c, make(clip));
                        self.looks[r * columns + c] = Look::IDLE;
                    }
                }
            }
        } else {
            for (r, models) in self.models.iter().enumerate() {
                let cells: Vec<_> = (0..columns).map(|c| make(self.grid.clip(r, c))).collect();
                models.cells.set_vec(cells);
            }
            self.looks = vec![Look::IDLE; rows.len() * columns];
        }
        let blend_mixers = picked_mixers(rows, false);
        let blend_mixers: Vec<&str> = blend_mixers.iter().map(String::as_str).collect();
        let listed = grid::blend_rows(&project.vj.graphs, &blend_mixers);
        put_all(&self.blends, menu_entries(&listed, say));
        self.blend_rows = listed.into_iter().map(|(row, _)| row).collect();
        let transition_mixers = picked_mixers(rows, true);
        let transition_mixers: Vec<&str> = transition_mixers.iter().map(String::as_str).collect();
        let listed = grid::transition_rows(&project.vj.graphs, &transition_mixers);
        put_all(&self.transitions, menu_entries(&listed, say));
        self.transition_rows = listed.into_iter().map(|(row, _)| row).collect();
        let sides = |side| {
            let names = grid::side_names(&project.vj, side, &|n, name| {
                name.cloned()
                    .unwrap_or_else(|| (say.with)("vj.layer.default", &n.to_string()))
            });
            if names.is_empty() {
                "—".to_owned()
            } else {
                names
            }
        };
        data.set_side_a(sides(Side::A).into());
        data.set_side_b(sides(Side::B).into());
    }

    /// Makes the pictures of the clips on air that the deck shown has no cell for, once each: the
    /// headers are compared on every frame.
    fn picture_away(&mut self, project: &Project, rows: &[Row], library: &Library) {
        for (row, cells) in rows.iter().zip(&self.grid.rows) {
            let Some(id) = row.layer().and_then(|layer| layer.clip_id.as_deref()) else {
                continue;
            };
            if self.away.contains_key(id) || cells.iter().flatten().any(|cell| cell.id == id) {
                continue;
            }
            let image = cells::clip_cell(&project.vj, &project.videos, id)
                .map(|cell| clip_image(&cell, library))
                .unwrap_or_default();
            self.away.insert(id.to_owned(), image);
        }
    }

    /// The rows of the layer headers, each written only when it differs from what is drawn.
    fn draw_layers(&mut self, rows: &[Row], say: &Say<'_>, force: bool) {
        self.models.resize_with(rows.len(), RowModels::default);
        for (at, (row, models)) in rows.iter().zip(&self.models).enumerate() {
            let (layer, split) = match row {
                Row::Layer(layer) => (self.slint_layer(layer, models, say), layer.split),
                Row::Group(group) => (self.slint_group(group, models, say), false),
            };
            let drawn = VjRow {
                split,
                group_row: layer.group_row,
                collapsed: layer.collapsed,
                layer: ModelRc::from(models.layer.clone()),
                cells: ModelRc::from(models.cells.clone()),
            };
            put_only(&models.layer, layer);
            if at >= self.grid_rows.row_count() {
                self.grid_rows.push(drawn);
            } else if force || self.grid_rows.row_data(at).as_ref() != Some(&drawn) {
                self.grid_rows.set_row_data(at, drawn);
            }
        }
        while self.grid_rows.row_count() > rows.len() {
            self.grid_rows.remove(self.grid_rows.row_count() - 1);
        }
    }

    /// What each cell shows of what plays, what is selected and how far its file is: only the cells that differ from
    /// what is drawn are written.
    fn draw_cells(
        &mut self,
        rows: &[Row],
        play: &GridState,
        library: &Library,
        selection: Option<&Selection>,
    ) {
        let columns = self.grid.columns.len();
        let mut at = 0;
        for (r, row) in rows.iter().enumerate() {
            for c in 0..columns {
                let look = match (row, self.grid.clip(r, c)) {
                    (Row::Layer(layer), Some(clip)) => {
                        let air = cells::air(play, &layer.id, &clip.id);
                        Look {
                            live: air.live,
                            wait: air.wait,
                            selected: selection.is_some_and(|s| s.contains(&clip.id)),
                            left: air.left,
                            progress: clip
                                .asset
                                .as_deref()
                                .and_then(|asset| library.progress.shown(asset))
                                .map_or(-1.0, |shown| shown.unwrap_or(2.0)),
                        }
                    }
                    (Row::Layer(layer), None) => Look {
                        selected: selection.is_some_and(|s| {
                            s.slot.as_ref().is_some_and(|(l, col)| {
                                *l == layer.id && *col == self.grid.columns[c]
                            })
                        }),
                        ..Look::IDLE
                    },
                    _ => Look::IDLE,
                };
                if self.looks.get(at) != Some(&look)
                    && let Some(mut cell) = self.models[r].cells.row_data(c)
                {
                    cell.live = look.live;
                    cell.pending = look.wait.is_some();
                    cell.wait_beats = look.wait.map_or(0, |wait| i32::from(wait.beats));
                    cell.wait = look.wait.map_or(0.0, |wait| wait.fraction);
                    cell.selected = look.selected;
                    cell.left = look.left.as_str().into();
                    cell.progress = look.progress;
                    self.models[r].cells.set_row_data(c, cell);
                    self.looks[at] = look;
                }
                at += 1;
            }
        }
    }

    /// The column launched last is lit.
    fn draw_columns(&self, play: &GridState) {
        for (at, id) in self.grid.columns.iter().enumerate() {
            let live = play.column.as_deref() == Some(id.as_str());
            if let Some(mut column) = self.columns.row_data(at)
                && column.live != live
            {
                column.live = live;
                self.columns.set_row_data(at, column);
            }
        }
    }

    fn slint_layer(&self, row: &LayerRow, models: &RowModels, say: &Say<'_>) -> VjLayer {
        put_only(&models.progress, row.progress.unwrap_or(-1.0));
        put_only(
            &models.play,
            VjPlay {
                bar: row.bar.unwrap_or(-1.0),
                left: row.left.clone().unwrap_or_default().into(),
            },
        );
        VjLayer {
            id: row.id.as_str().into(),
            number: row.number as i32,
            name: row
                .name
                .text(|n| (say.with)("vj.layer.default", &n.to_string()))
                .into(),
            clip: row
                .clip
                .as_ref()
                .map(|clip| clip.text(say.plain))
                .unwrap_or_default()
                .into(),
            has_clip: row.clip.is_some(),
            global: row.global,
            collapsed: row.collapsed,
            bypass: row.bypass,
            solo: row.solo,
            side: match row.side {
                None => 0,
                Some(Side::A) => 1,
                Some(Side::B) => 2,
            },
            fx: row.effects as i32,
            autopilot: grid::autopilot_key(row.autopilot)
                .map(|key| (say.plain)(&format!("vj.autopilot.short.{key}")))
                .unwrap_or_default()
                .into(),
            master: row.master,
            audio: row.audio,
            video: row.video,
            transition: row.transition,
            progress: ModelRc::from(models.progress.clone()),
            play: ModelRc::from(models.play.clone()),
            blend: row_of(&self.blend_rows, &row.pick),
            playing: row.playing,
            stopping: row.stopping,
            group_row: false,
            count: Default::default(),
            depth: row.depth as i32,
            tint: row
                .color
                .map(|[r, g, b]| slint::Color::from_rgb_u8(r, g, b))
                .unwrap_or_default(),
            has_tint: row.color.is_some(),
            transition_mode: row_of(&self.transition_rows, &row.transition_pick),
            image: row
                .clip_id
                .as_deref()
                .and_then(|id| {
                    let cell = models.cells.iter().find(|cell| cell.clip == id);
                    cell.map(|cell| cell.image)
                        .or_else(|| self.away.get(id).cloned())
                })
                .unwrap_or_default(),
        }
    }

    /// A group's header row: the fields it shares with a layer's, and the count of its layers.
    fn slint_group(&self, row: &GroupRow, models: &RowModels, say: &Say<'_>) -> VjLayer {
        VjLayer {
            id: row.id.as_str().into(),
            number: row.number as i32,
            name: row
                .name
                .text(|n| (say.with)("vj.group.default", &n.to_string()))
                .into(),
            clip: Default::default(),
            has_clip: row.playing,
            global: false,
            collapsed: row.collapsed,
            bypass: row.bypass,
            solo: row.solo,
            side: 0,
            fx: row.effects as i32,
            autopilot: Default::default(),
            master: row.master,
            audio: 1.0,
            video: row.video,
            transition: 0.0,
            progress: ModelRc::from(models.progress.clone()),
            play: ModelRc::from(models.play.clone()),
            blend: row_of(&self.blend_rows, &row.pick),
            playing: row.playing,
            stopping: row.playing && !row.can_stop,
            group_row: true,
            count: if row.layers == 1 {
                (say.plain)(grid::group_layers_key(1))
            } else {
                (say.with)(grid::group_layers_key(row.layers), &row.layers.to_string())
            }
            .into(),
            depth: row.depth as i32,
            tint: Default::default(),
            has_tint: false,
            transition_mode: -1,
            image: Default::default(),
        }
    }

    /// What the bar and the strip show of the show and of what plays.
    fn write_bar(&self, data: &VjData<'_>, bar: &bar::Bar, play: &GridState, say: &Say<'_>) {
        put(&data.get_bpm(), &bar.bpm, || {
            data.set_bpm(bar.bpm.as_str().into())
        });
        if data.get_beat() != i32::from(bar.beat) {
            data.set_beat(i32::from(bar.beat));
        }
        if data.get_held() != bar.held {
            data.set_held(bar.held);
        }
        let quantum = bar.quantize.index();
        if data.get_quantum() != quantum {
            data.set_quantum(quantum);
        }
        let bars = match bar.quantize {
            Quantize::Bars(n) => n.to_string(),
            _ => "1".to_owned(),
        };
        put(&data.get_bars(), &bars, || {
            data.set_bars(bars.as_str().into())
        });
        if data.get_link() != bar.link {
            data.set_link(bar.link);
        }
        let peers = i32::try_from(bar.link_peers).unwrap_or(i32::MAX);
        if data.get_peers() != peers {
            data.set_peers(peers);
        }
        let source = bar::source_index(bar.source);
        if data.get_source() != source {
            data.set_source(source);
        }
        let effects = bar.composition_effects as i32;
        if data.get_fx() != effects {
            data.set_fx(effects);
        }
        if data.get_fx_bypass() != bar.composition_bypass {
            data.set_fx_bypass(bar.composition_bypass);
        }
        if data.get_crossfader() != play.crossfader {
            data.set_crossfader(play.crossfader);
        }
        if data.get_master() != play.master {
            data.set_master(play.master);
        }
        if data.get_blackout() != play.blackout {
            data.set_blackout(play.blackout);
        }
        let can_stop = play.has_pending || play.playing.iter().any(|clip| !clip.stopping);
        if data.get_can_stop() != can_stop {
            data.set_can_stop(can_stop);
        }
        let _ = say;
    }

    fn write_levels(&self, data: &VjData<'_>, levels: Option<&Levels>, say: &Say<'_>) {
        let bands = bar::meter(levels);
        let shown: Vec<f32> = data.get_meter().iter().collect();
        if shown != bands {
            data.set_meter(ModelRc::new(VecModel::from(bands.to_vec())));
        }
        let state = levels.map_or(SourceState::Off, |l| l.state);
        let (shown, key) = match state {
            SourceState::Off => (AnalysisState::Off, "off"),
            SourceState::Listening => (AnalysisState::Listening, "listening"),
            SourceState::Missing => (AnalysisState::Missing, "missing"),
            SourceState::Error => (AnalysisState::Error, "error"),
        };
        if data.get_analysis() != shown {
            data.set_analysis(shown);
        }
        let word = (say.plain)(&format!("setup.analysis.state.{key}"));
        put(&data.get_analysis_word(), &word, || {
            data.set_analysis_word(word.as_str().into());
        });
    }
}

/// The picture of a clip: what its generator draws, or a frame of its video.
fn clip_image(clip: &ClipCell, library: &Library) -> slint::Image {
    let strip = clip
        .asset
        .as_deref()
        .and_then(|asset| library.picture(asset, clip.thumbnail));
    match (&clip.swatch, strip) {
        (Some(swatch), _) => picture(swatch.width, swatch.height, &swatch.rgba),
        (None, Some(strip)) => cells::frame(strip, THUMB_AT)
            .map(|(w, h, pixels)| picture(w, h, &pixels))
            .unwrap_or_default(),
        (None, None) => slint::Image::default(),
    }
}

/// A cell of a clip, as the project makes it: the picture, the words, and how its video is.
fn slint_cell(clip: &ClipCell, library: &Library, say: &Say<'_>) -> VjCell {
    let media = clip
        .asset
        .as_deref()
        .map_or(Media::Ready, |asset| library.media(asset));
    VjCell {
        clip: clip.id.as_str().into(),
        name: clip.label.text(say.plain).into(),
        meta: clip.meta(say.plain).into(),
        image: clip_image(clip, library),
        state: match media {
            Media::Ready => 0,
            Media::Processing => 1,
            Media::Failed => 2,
            Media::Offline => 3,
        },
        live: false,
        pending: false,
        wait_beats: 0,
        wait: 0.0,
        selected: false,
        left: Default::default(),
        fx: clip.effects as i32,
        progress: -1.0,
    }
}

/// The mixer graphs the headers pick for their blend, or for their transition, by id.
fn picked_mixers(rows: &[Row], transitions: bool) -> Vec<String> {
    let mut found = Vec::new();
    for row in rows {
        let pick = match (row, transitions) {
            (Row::Layer(layer), false) => &layer.pick,
            (Row::Layer(layer), true) => &layer.transition_pick,
            (Row::Group(group), false) => &group.pick,
            (Row::Group(_), true) => continue,
        };
        if let Pick::Mixer(id) = pick {
            found.push(id.clone());
        }
    }
    found
}

/// The rows of a select as the menu panel draws them.
fn menu_entries(listed: &[(BlendRow, Option<String>)], say: &Say<'_>) -> Vec<MenuEntry> {
    listed
        .iter()
        .map(|(row, word)| match row {
            BlendRow::Heading(group) => {
                entry(MenuKind::Heading, (say.plain)(&grid::group_key(group)))
            }
            BlendRow::Random => entry(MenuKind::Item, (say.plain)("vj.blend.random")),
            BlendRow::Blend(blend) => entry(
                MenuKind::Item,
                (say.plain)(&format!("vj.blend.{}", Pick::key(*blend))),
            ),
            BlendRow::Mixer { name, .. } => entry(
                MenuKind::Item,
                word.as_deref()
                    .map_or_else(|| name.clone(), |key| (say.plain)(key)),
            ),
        })
        .collect()
}

/// The row of a select that is on `pick`, or -1.
fn row_of(rows: &[BlendRow], pick: &Pick) -> i32 {
    rows.iter()
        .position(|listed| match (pick, listed) {
            (Pick::Blend(a), BlendRow::Blend(b)) => a == b,
            (Pick::Mixer(a), BlendRow::Mixer { id, .. }) => a == id,
            (Pick::Random, BlendRow::Random) => true,
            _ => false,
        })
        .map_or(-1, |at| at as i32)
}

/// Writes the load readout and the recording indicator, each only when it differs from what is drawn.
fn write_status(data: &VjData<'_>, stats: Option<&VjHardwareStats>, record: Option<&RecordState>) {
    let read = status::readout(stats);
    let (used, total) = read.ram_gib.clone().unwrap_or_default();
    put_text(&data.get_fps(), &read.fps, |v| data.set_fps(v));
    put_text(&data.get_gpu(), &read.gpu, |v| data.set_gpu(v));
    put_text(&data.get_cpu(), &read.cpu, |v| data.set_cpu(v));
    put_text(&data.get_ram(), &read.ram, |v| data.set_ram(v));
    put_text(&data.get_gpu_names(), &read.gpu_names, |v| {
        data.set_gpu_names(v);
    });
    put_text(&data.get_ram_used(), &used, |v| data.set_ram_used(v));
    put_text(&data.get_ram_total(), &total, |v| data.set_ram_total(v));

    let rec = record.and_then(status::recording);
    let on = rec.is_some();
    if data.get_recording() != on {
        data.set_recording(on);
    }
    let rec = rec.unwrap_or(status::Recording {
        elapsed: String::new(),
        dropped: 0,
        path: String::new(),
    });
    put_text(&data.get_rec_time(), &rec.elapsed, |v| data.set_rec_time(v));
    put_text(&data.get_rec_path(), &rec.path, |v| data.set_rec_path(v));
    let dropped = i32::try_from(rec.dropped).unwrap_or(i32::MAX);
    if data.get_rec_dropped() != dropped {
        data.set_rec_dropped(dropped);
    }
}

/// Hands `new` to `write` when it is not what `shown` already is.
fn put_text(shown: &slint::SharedString, new: &str, write: impl FnOnce(slint::SharedString)) {
    if shown.as_str() != new {
        write(new.into());
    }
}

/// Writes `new` with `write` when it is not what `shown` already is.
fn put(shown: &slint::SharedString, new: &str, write: impl FnOnce()) {
    if shown.as_str() != new {
        write();
    }
}
