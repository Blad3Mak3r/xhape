//! The Live screen of the cue editor: the models of `ui/live.slint` and what is written into them. What the
//! screen says is `xhape_app::live_view`; this keeps what it last drew and writes only the rows that differ, so
//! a frame of a playing show costs the one or two rows that moved.

use std::rc::Rc;

use slint::{Color, ComponentHandle, Model, ModelRc, VecModel};
use xhape_app::live_view::{
    self, HOLD_MS, Hit, Note, Panels, Playing, Row, Search, SearchKey, Whereabouts,
};
use xhape_app::show_view::{Voices, voice_note};
use xhape_app::timeline_view::lanes::{dim, hex};
use xhape_engine::cues::{Cue, CueKind, CueStatus, LiveMark, LiveState};

use crate::{EditorWindow, LiveData, LiveHit, LiveNote, LiveRow, LiveRun, MapMark};

const PHOSPHOR: Color = Color::from_rgb_u8(0xb4, 0xe9, 0x66);
const PHOSPHOR_DIM: Color = Color::from_rgb_u8(0x6b, 0x8d, 0x38);
const AMBER: Color = Color::from_rgb_u8(0xf9, 0xb7, 0x3f);
const AMBER_DIM: Color = Color::from_rgb_u8(0x9e, 0x71, 0x1e);

pub use xhape_app::show_view::Say;

/// A cue's own colour and its dim, or amber for a note and phosphor for the rest.
fn trace(color: Option<[u8; 3]>, note: bool) -> (Color, Color) {
    match color {
        Some(c) => (
            Color::from_rgb_u8(c[0], c[1], c[2]),
            Color::from_rgb_u8(dim(c)[0], dim(c)[1], dim(c)[2]),
        ),
        None if note => (AMBER, AMBER_DIM),
        None => (PHOSPHOR, PHOSPHOR_DIM),
    }
}

fn status_number(status: CueStatus) -> i32 {
    match status {
        CueStatus::Pending => 0,
        CueStatus::Next => 1,
        CueStatus::Running => 2,
        CueStatus::Done => 3,
        CueStatus::Muted => 4,
    }
}

fn kind_number(kind: CueKind) -> i32 {
    match kind {
        CueKind::Audio => 0,
        CueKind::Note => 1,
        CueKind::Midi => 2,
        CueKind::Osc => 3,
        CueKind::Video => 4,
        _ => 5,
    }
}

fn slint_row(row: &Row) -> LiveRow {
    let (trace, trace_dim) = trace(row.color, row.kind == CueKind::Note);
    LiveRow {
        number: row.number as i32,
        status: status_number(row.status),
        state: row.state.as_str().into(),
        kind: kind_number(row.kind),
        name: row.name.as_str().into(),
        track: row.track.as_str().into(),
        time: row.time.as_str().into(),
        length: row.length.as_str().into(),
        progress: row.progress,
        trace,
        trace_dim,
        voice: row.voice.as_str().into(),
    }
}

/// Writes `new` into `model`, only the rows that differ from `old` when the count is the same. The answer is
/// how many rows were written.
fn sync<T: PartialEq, S: Clone + 'static>(
    model: &VecModel<S>,
    old: &[T],
    new: &[T],
    to: impl Fn(&T) -> S,
) -> usize {
    if old.len() != new.len() || model.row_count() != new.len() {
        model.set_vec(new.iter().map(to).collect::<Vec<_>>());
        return new.len();
    }
    let mut written = 0;
    for (index, (before, now)) in old.iter().zip(new).enumerate() {
        if before != now {
            model.set_row_data(index, to(now));
            written += 1;
        }
    }
    written
}

#[derive(Default)]
pub struct LiveView {
    cues: Vec<Cue>,
    marks: Vec<LiveMark>,
    whereabouts: Whereabouts,
    state: Option<LiveState>,
    ready: bool,
    rows: Vec<Row>,
    playing: Vec<Playing>,
    notes: Vec<Note>,
    hits: Vec<Hit>,
    search: Search,
    follow: Option<usize>,
    rows_model: Rc<VecModel<LiveRow>>,
    runs_model: Rc<VecModel<LiveRun>>,
    notes_model: Rc<VecModel<LiveNote>>,
    hits_model: Rc<VecModel<LiveHit>>,
    panels: Panels,
    /// The state of the voice orders, and whether the output of the operator failed while the show ran.
    voices: Voices,
    route_lost: bool,
    /// A state that came before the cues it is about, for them to take when they arrive.
    held: Option<LiveState>,
}

impl LiveView {
    /// Gives the window the models this view writes into.
    pub fn attach(&self, window: &EditorWindow) {
        let data = window.global::<LiveData>();
        data.set_rows(ModelRc::from(self.rows_model.clone()));
        data.set_runs(ModelRc::from(self.runs_model.clone()));
        data.set_notes(ModelRc::from(self.notes_model.clone()));
        data.set_hits(ModelRc::from(self.hits_model.clone()));
        data.set_hold_ms(HOLD_MS as i32);
    }

    pub fn has_cues(&self) -> bool {
        self.ready
    }

    /// Forgets the state of the show (its output closed) and what was held back for the cues.
    pub fn clear_state(&mut self) {
        self.state = None;
        self.held = None;
    }

    /// The state the screen last took, for the next cue and the counts it must agree with.
    pub fn state(&self) -> Option<&LiveState> {
        self.state.as_ref()
    }

    /// The cues of the show, as the backend derived them from the project.
    pub fn set_cues(&mut self, window: &EditorWindow, cues: Vec<Cue>, say: &Say) {
        self.cues = cues;
        self.ready = true;
        // A state made for another list says nothing about this one.
        if self
            .state
            .as_ref()
            .is_some_and(|state| state.statuses.len() != self.cues.len())
        {
            self.state = None;
        }
        if let Some(held) = self.held.take()
            && held.statuses.len() == self.cues.len()
        {
            self.state = Some(held);
        }
        let query = self.search_query(window);
        self.search.set(&self.cues, &query);
        self.draw(window, say);
    }

    /// The markers and regions of the show, set with its cues.
    pub fn set_marks(&mut self, window: &EditorWindow, marks: Vec<LiveMark>, say: &Say) {
        if self.marks != marks {
            let rows = marks.iter().map(|mark| {
                let color = mark.color.as_deref().and_then(hex);
                MapMark {
                    name: mark.name.as_str().into(),
                    region: mark.end.is_some(),
                    from: mark.from,
                    to: mark.to,
                    inner: mark.inner,
                    trace: trace(color, mark.end.is_none()).0,
                }
            });
            window
                .global::<LiveData>()
                .set_marks(ModelRc::new(VecModel::from_iter(rows)));
            self.marks = marks;
            self.draw(window, say);
        }
    }

    /// Where the mark `index` of the map is.
    pub fn frame_of_mark(&self, index: i32) -> Option<u64> {
        let mark = self.marks.get(usize::try_from(index).ok()?)?;
        Some(mark.frame)
    }

    /// Where the show stands; a state that does not match the cues is the answer to an older list and is dropped.
    /// The answer is whether it was taken.
    pub fn set_state(&mut self, window: &EditorWindow, state: LiveState, say: &Say) -> bool {
        if state.statuses.len() != self.cues.len() {
            self.held = Some(state);
            return false;
        }
        self.state = Some(state);
        self.draw(window, say);
        true
    }

    /// The voices of the orders, which the rows of voice cues tell about.
    pub fn set_voices(&mut self, window: &EditorWindow, voices: Voices, say: &Say) {
        self.voices = voices;
        self.draw(window, say);
    }

    /// Whether the output of the operator failed while the show ran.
    pub fn set_route_lost(&mut self, window: &EditorWindow, lost: bool, say: &Say) {
        if self.route_lost != lost {
            self.route_lost = lost;
            self.draw(window, say);
        }
    }

    /// Tells the screen whether the show plays and is locked.
    pub fn set_flags(
        &self,
        window: &EditorWindow,
        playing: bool,
        locked: bool,
        has_setlists: bool,
        say: &Say,
    ) {
        let data = window.global::<LiveData>();
        data.set_playing(playing);
        data.set_locked(locked);
        data.set_setlist_text(
            (say.plain)(if has_setlists {
                "show.liveHelp"
            } else {
                "show.createInEdit"
            })
            .into(),
        );
    }

    fn search_query(&self, window: &EditorWindow) -> String {
        window.global::<LiveData>().get_query().to_string()
    }

    /// Writes what the cues and the state say; only what changed since the last time.
    pub fn draw(&mut self, window: &EditorWindow, say: &Say) {
        let data = window.global::<LiveData>();
        let mut rows = live_view::rows(&self.cues, self.state.as_ref(), say.plain);
        for (row, cue) in rows.iter_mut().zip(&self.cues) {
            if cue.kind == CueKind::Operator {
                row.voice = voice_note(&self.voices, &cue.id, self.route_lost, say.plain);
            }
        }
        sync(&self.rows_model, &self.rows, &rows, slint_row);
        self.rows = rows;
        data.set_ready(self.ready);
        data.set_has_notes(self.cues.iter().any(|cue| cue.kind == CueKind::Note));
        let follow = live_view::follow(self.state.as_ref());
        if follow != self.follow {
            self.follow = follow;
            data.set_follow(follow.map_or(-1, |index| index as i32));
        }

        let place = live_view::whereabouts(&self.marks, self.state.as_ref());
        if place != self.whereabouts {
            data.set_map_now(place.now.as_str().into());
            data.set_map_left(if place.left.is_empty() {
                Default::default()
            } else {
                (say.with)("live.notes.left", &place.left).into()
            });
            data.set_map_next(place.next.as_str().into());
            data.set_map_countdown(place.countdown.as_str().into());
            data.set_map_at(place.at);
            data.set_map_current(place.current.map_or(-1, |index| index as i32));
            self.whereabouts = place;
        }

        let panels = live_view::panels(&self.cues, self.state.as_ref(), say.plain);
        sync(&self.runs_model, &self.playing, &panels.playing, |run| {
            let (trace, trace_dim) = trace(run.color, false);
            LiveRun {
                number: run.number as i32,
                name: run.name.as_str().into(),
                left: run.remaining.as_str().into(),
                progress: run.progress,
                trace,
                trace_dim,
            }
        });
        sync(&self.notes_model, &self.notes, &panels.notes, |note| {
            let (trace, trace_dim) = trace(note.color, true);
            LiveNote {
                number: note.number as i32,
                text: note.text.as_str().into(),
                left: note
                    .remaining
                    .as_deref()
                    .map_or_else(Default::default, |time| {
                        (say.with)("live.notes.left", time).into()
                    }),
                trace,
                trace_dim,
            }
        });
        if panels != self.panels {
            match &panels.standby {
                Some(standby) => {
                    data.set_standby_number(standby.number as i32);
                    data.set_standby_name(standby.name.as_str().into());
                    data.set_standby_sub(
                        format!(
                            "{} · {}",
                            standby.track,
                            (say.with)("live.at", &standby.time)
                        )
                        .into(),
                    );
                    data.set_standby_countdown(standby.countdown.as_str().into());
                    data.set_standby_trace(trace(standby.color, false).0);
                }
                None => data.set_standby_quiet(
                    if panels.ended {
                        (say.plain)("live.end")
                    } else {
                        "—".into()
                    }
                    .into(),
                ),
            }
            data.set_has_standby(panels.standby.is_some());
            data.set_last_text(
                panels
                    .last
                    .as_ref()
                    .map_or_else(Default::default, |(number, name)| {
                        format!("{} · {number} {name}", (say.plain)("live.last")).into()
                    }),
            );
        }
        self.playing = panels.playing.clone();
        self.notes = panels.notes.clone();
        self.panels = panels;
        self.draw_search(window, say);
    }

    fn draw_search(&mut self, window: &EditorWindow, say: &Say) {
        let data = window.global::<LiveData>();
        let hits = self.search.hits(&self.cues, say.plain);
        sync(&self.hits_model, &self.hits, &hits, |hit| LiveHit {
            number: hit.number as i32,
            name: hit.name.as_str().into(),
            time: hit.time.as_str().into(),
        });
        self.hits = hits;
        data.set_typed(self.search.typed());
        data.set_active_hit(self.search.active() as i32);
    }

    /// Something was typed in the search box.
    pub fn typed(&mut self, window: &EditorWindow, query: &str, say: &Say) {
        self.search.set(&self.cues, query);
        self.draw_search(window, say);
    }

    /// A key of the search box: whether it was taken and the frame to go to, when Enter chose a cue.
    pub fn search_key(
        &mut self,
        window: &EditorWindow,
        key: i32,
        say: &Say,
    ) -> (bool, Option<u64>) {
        let key = match key {
            0 => SearchKey::Up,
            1 => SearchKey::Down,
            2 => SearchKey::Enter,
            _ => SearchKey::Escape,
        };
        let answer = self.search.key(&self.cues, key);
        self.finish_search(window, say);
        answer
    }

    pub fn point_hit(&mut self, window: &EditorWindow, index: i32, say: &Say) {
        if let Ok(index) = usize::try_from(index) {
            self.search.point(index);
            self.draw_search(window, say);
        }
    }

    /// A hit was chosen: the frame to go to.
    pub fn go_hit(&mut self, window: &EditorWindow, index: i32, say: &Say) -> Option<u64> {
        let frame = self.search.go(&self.cues, usize::try_from(index).ok()?);
        self.finish_search(window, say);
        frame
    }

    /// The frame of the row `index` of the list.
    pub fn frame_of(&self, index: i32) -> Option<u64> {
        self.cues
            .get(usize::try_from(index).ok()?)
            .map(|cue| cue.frame)
    }

    /// Writes the query the search holds back into the box (it empties after a go or an Escape).
    fn finish_search(&mut self, window: &EditorWindow, say: &Say) {
        if !self.search.typed() {
            window.global::<LiveData>().set_query("".into());
        }
        self.draw_search(window, say);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_should_be_written_only_where_the_rows_changed() {
        let model = VecModel::from(vec![1, 2, 3]);
        assert_eq!(sync(&model, &[1, 2, 3], &[1, 2, 3], |n| *n), 0);
        assert_eq!(sync(&model, &[1, 2, 3], &[1, 9, 3], |n| *n), 1);
        assert_eq!(model.row_data(1), Some(9));
        // A list of another length is written whole.
        assert_eq!(sync(&model, &[1, 9, 3], &[1, 9], |n| *n), 2);
        assert_eq!(model.row_count(), 2);
    }

    #[test]
    fn a_cue_should_wear_its_colour_or_the_one_of_its_kind() {
        assert_eq!(trace(None, true).0, AMBER);
        assert_eq!(trace(None, false).0, PHOSPHOR);
        assert_eq!(trace(Some([1, 2, 3]), false).0, Color::from_rgb_u8(1, 2, 3));
    }
}
