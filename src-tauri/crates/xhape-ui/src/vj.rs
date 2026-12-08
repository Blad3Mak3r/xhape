//! The VJ screen of the Slint app: the models of `ui/vj.slint` and what is written into them. What the screen
//! says is `xhape_app::vj_view`; this keeps what it last drew and writes only what differs, so a frame of a
//! playing show costs the rows that moved and the few values that changed (the beat, the timecode, the faders).

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::analysis::Levels;
use xhape_app::timecode_in::InputStatus;
use xhape_app::vj::GridState;
use xhape_app::vj_view::bar::{self, Quantize, Signal, Taps};
use xhape_app::vj_view::grid::{self, BlendRow, LayerRow, Pick};
use xhape_core::FrameRate;
use xhape_project::vj::{ClockSource, Side};
use xhape_project::{Project, VjOp};

use crate::editor::rate_key;
use crate::live::Say;
use crate::{MenuEntry, MenuKind, VjColumn, VjData, VjDeck, VjLayer, VjWindow};

/// What the clock and the meter are given on a frame, besides the project and what the grid plays.
#[derive(Default)]
pub struct Inputs<'a> {
    /// The transport's frame and whether it plays.
    pub frame: u64,
    pub playing: bool,
    pub incoming: Option<&'a InputStatus>,
    pub levels: Option<&'a Levels>,
}

fn entry(kind: MenuKind, label: String) -> MenuEntry {
    MenuEntry {
        kind,
        label: label.into(),
        shortcut: Default::default(),
        checked: false,
        disabled: false,
        sub: ModelRc::default(),
    }
}

#[derive(Default)]
pub struct VjView {
    layers: Rc<VecModel<VjLayer>>,
    decks: Rc<VecModel<VjDeck>>,
    columns: Rc<VecModel<VjColumn>>,
    blends: Rc<VecModel<MenuEntry>>,
    menu: Rc<VecModel<MenuEntry>>,
    /// The rows as the backend gave them, top first, for the ids the callbacks name by position.
    rows: Vec<LayerRow>,
    /// The rows of the blend select, each with what picking it does.
    blend_rows: Vec<BlendRow>,
    taps: Taps,
    /// The project changed since the decks, columns and blend rows were made.
    dirty: bool,
}

impl VjView {
    pub fn attach(&self, window: &VjWindow) {
        let data = window.global::<VjData>();
        data.set_layers(ModelRc::from(self.layers.clone()));
        data.set_decks(ModelRc::from(self.decks.clone()));
        data.set_columns(ModelRc::from(self.columns.clone()));
        data.set_blends(ModelRc::from(self.blends.clone()));
        data.set_menu(ModelRc::from(self.menu.clone()));
    }

    /// The project changed: the decks, columns and blend rows are made again on the next draw.
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    /// The id of the layer on row `at` (rows are listed top first).
    pub fn layer(&self, at: i32) -> Option<&LayerRow> {
        self.rows.get(usize::try_from(at).ok()?)
    }

    /// The edit of picking row `at` of the blend select for layer row `layer`.
    pub fn blend_edit(&self, layer: i32, at: i32) -> Option<VjOp> {
        let row = self.layer(layer)?;
        grid::blend_edit(&row.id, self.blend_rows.get(usize::try_from(at).ok()?)?)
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
        let rows = grid::layers(&project.vj, &project.videos, play);
        let timeline = project.timelines.first();
        let bpm = timeline.map_or(120.0, |t| t.tempo.bpm);
        let rate = timeline.map_or(FrameRate::Fps25, |t| t.timecode.frame_rate);
        let start = timeline.map_or(0, |t| t.timecode.start);
        let bar = bar::bar(&project.vj, bpm, play);

        let rebuilt = std::mem::take(&mut self.dirty);
        if rebuilt {
            self.rebuild(&data, project, &rows, say);
        }
        self.draw_layers(&rows, say, rebuilt);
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
    }

    /// The decks, the columns and the blend rows, which only the project changes.
    fn rebuild(&mut self, data: &VjData<'_>, project: &Project, rows: &[LayerRow], say: &Say<'_>) {
        let decks = grid::decks(&project.vj);
        self.decks.set_vec(
            decks
                .iter()
                .map(|deck| VjDeck {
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
        self.columns.set_vec(
            shown
                .map(|deck| {
                    deck.columns
                        .iter()
                        .enumerate()
                        .map(|(at, column)| VjColumn {
                            number: at as i32 + 1,
                            name: column.name.clone().unwrap_or_default().into(),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        );
        let gone: Vec<&str> = rows
            .iter()
            .filter_map(|row| match &row.pick {
                Pick::Mixer(id) => Some(id.as_str()),
                Pick::Blend(_) => None,
            })
            .collect();
        let listed = grid::blend_rows(&project.vj.graphs, &gone);
        self.blends.set_vec(
            listed
                .iter()
                .map(|(row, word)| match row {
                    BlendRow::Heading(group) => {
                        entry(MenuKind::Heading, (say.plain)(&grid::group_key(group)))
                    }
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
                .collect::<Vec<_>>(),
        );
        // The group heading of the mixers is the one row the blends do not name.
        if let Some(at) = listed
            .iter()
            .position(|(row, _)| matches!(row, BlendRow::Heading("mixers")))
        {
            self.blends.set_row_data(
                at,
                entry(MenuKind::Heading, (say.plain)(&grid::group_key("mixers"))),
            );
        }
        self.blend_rows = listed.into_iter().map(|(row, _)| row).collect();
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

    /// The rows of the layer headers, each written only when it differs from what is drawn.
    fn draw_layers(&mut self, rows: &[LayerRow], say: &Say<'_>, force: bool) {
        let drawn: Vec<VjLayer> = rows.iter().map(|row| self.slint_layer(row, say)).collect();
        for (at, layer) in drawn.iter().enumerate() {
            if at >= self.layers.row_count() {
                self.layers.push(layer.clone());
            } else if force || self.layers.row_data(at).as_ref() != Some(layer) {
                self.layers.set_row_data(at, layer.clone());
            }
        }
        while self.layers.row_count() > drawn.len() {
            self.layers.remove(self.layers.row_count() - 1);
        }
    }

    fn slint_layer(&self, row: &LayerRow, say: &Say<'_>) -> VjLayer {
        let blend = self
            .blend_rows
            .iter()
            .position(|listed| match (&row.pick, listed) {
                (Pick::Blend(a), BlendRow::Blend(b)) => a == b,
                (Pick::Mixer(a), BlendRow::Mixer { id, .. }) => a == id,
                _ => false,
            })
            .map_or(-1, |at| at as i32);
        VjLayer {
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
            progress: row.progress.unwrap_or(-1.0),
            bar: row.bar.unwrap_or(-1.0),
            left: row.left.clone().unwrap_or_default().into(),
            blend,
            playing: row.playing,
            stopping: row.stopping,
            split: row.split,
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
        let state = levels.map_or("off", |l| match l.state {
            xhape_app::analysis::SourceState::Off => "off",
            xhape_app::analysis::SourceState::Listening => "listening",
            xhape_app::analysis::SourceState::Missing => "missing",
            xhape_app::analysis::SourceState::Error => "error",
        });
        let word = (say.plain)(&format!("setup.analysis.state.{state}"));
        put(&data.get_analysis_state(), &word, || {
            data.set_analysis_state(word.as_str().into());
        });
    }
}

/// Writes `new` with `write` when it is not what `shown` already is.
fn put(shown: &slint::SharedString, new: &str, write: impl FnOnce()) {
    if shown.as_str() != new {
        write();
    }
}
