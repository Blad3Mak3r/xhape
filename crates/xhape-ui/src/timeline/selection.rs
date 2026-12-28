//! What is selected on the timeline, the snapping, and the edits asked of the selection.

use super::*;

impl TimelineView {
    pub(super) fn magnet(&self) -> Magnet {
        Magnet {
            on: self.snap_on,
            sources: self.sources,
            grid: Grid::of(
                self.step,
                self.bars,
                &self.segments,
                self.px,
                self.fps,
                self.lanes.nominal_fps,
            ),
            px: self.px,
        }
    }

    /// The ids selected, the last being the one the panel shows.
    pub fn selection(&self) -> &[String] {
        &self.selected
    }

    pub fn set_selection(&mut self, window: &EditorWindow, ids: Vec<String>) {
        if !ids.is_empty() {
            self.pick_mark(window, None);
            self.pick_track(None);
        }
        if ids == self.selected {
            return;
        }
        self.selected_point = None;
        self.picked = ids.iter().cloned().collect();
        self.selected = ids;
        self.update(window);
    }

    /// The point the keys act on: the one pressed last, while its clip is the only one selected.
    fn point(&self) -> Option<((usize, usize), ClipCurve, usize)> {
        let (id, ..) = self.selected_point.as_ref()?;
        let (of, index) = self.chosen(id)?;
        let &at = self.lanes.index.get(id)?;
        self.point_at(at, of, index).map(|_| (at, of, index))
    }

    /// The points the keys act on, when there are several.
    pub(super) fn several(&self) -> Option<Vec<usize>> {
        let (id, ..) = self.selected_point.as_ref()?;
        let (_, picked) = self.points(id)?;
        (picked.len() > 1).then(|| picked.to_vec())
    }

    /// Lets go of the point that was pressed last. False when there was none.
    pub fn drop_point(&mut self, window: &EditorWindow) -> bool {
        let had = self.selected_point.take().is_some();
        if had {
            self.update(window);
        }
        had
    }

    /// Delete with points chosen: they go, and the clip stays.
    pub fn delete_point_request(&mut self) -> Option<Request> {
        let ((l, i), of, index) = self.point()?;
        let several = self.several();
        self.selected_point = None;
        let id = self.lanes.lanes[l].items[i].id.clone();
        Some(match several {
            Some(indexes) => Request::Item(ItemOp::RemoveCurvePoints { id, of, indexes }),
            None => Request::EnvelopeRemove { id, of, index },
        })
    }

    /// An arrow key with a point chosen: it moves by `frames`, or its value by `steps` of 1 dB, 5 % or 5 degrees. None when no
    /// point is chosen; the request is none when there is no room to go.
    pub fn nudge_point(&self, frames: i64, steps: i64) -> Option<Option<Request>> {
        let ((l, i), of, index) = self.point()?;
        let lane = &self.lanes.lanes[l];
        let item = &lane.items[i];
        let curves = lane.curves(item, self.px);
        let (strip, points) = curves.iter().find(|(strip, _)| strip.of == of)?;
        let was = &points[index];
        let step = match of {
            ClipCurve::Volume => 1.0,
            ClipCurve::Rotation => 5.0,
            _ => 0.05,
        };
        if let Some(indexes) = self.several() {
            let by = frames * ENVELOPE_TICKS_PER_FRAME as i64;
            let value = steps as f32 * step;
            let to = moved_points(points, of, &indexes, by, value).ok()?;
            return Some((to != *points).then(|| {
                Request::Item(ItemOp::MoveCurvePoints {
                    id: item.id.clone(),
                    of,
                    indexes,
                    by,
                    value,
                })
            }));
        }
        let tick = was.at as f64 + frames as f64 * ENVELOPE_TICKS_PER_FRAME as f64;
        let value = was.value + steps as f32 * step;
        let to = &blocks::preview_move(points, index, tick, value, strip)[index];
        Some((to != was).then(|| Request::EnvelopeMove {
            id: item.id.clone(),
            of,
            index,
            at: to.at as i64,
            value: to.value,
        }))
    }

    /// The track whose header was clicked, when no item is selected.
    pub fn selected_track(&self) -> Option<&str> {
        self.selected_track.as_deref()
    }

    /// Marks the header of `id` as the one selected (or none).
    pub(super) fn pick_track(&mut self, id: Option<String>) {
        if self.selected_track == id {
            return;
        }
        self.selected_track = id;
        for (at, lane) in self.lanes.lanes.iter().enumerate() {
            let on = self.selected_track.as_deref() == Some(lane.id.as_str());
            if let Some(mut row) = self.headers.row_data(at)
                && row.selected != on
            {
                row.selected = on;
                self.headers.set_row_data(at, row);
            }
        }
    }

    /// A click on a header selects its track and lets go of the items and marks.
    pub fn select_track(&mut self, window: &EditorWindow, id: Option<&str>) {
        self.pick_mark(window, None);
        self.selected.clear();
        self.picked.clear();
        self.pick_track(id.map(str::to_owned));
        self.update(window);
    }

    /// The lane of the item or of the header that is selected.
    pub fn selected_lane(&self) -> Option<usize> {
        if let Some(id) = self.selected.last() {
            return self.lanes.index.get(id).map(|&(lane, _)| lane);
        }
        let track = self.selected_track.as_deref()?;
        self.lanes.lanes.iter().position(|lane| lane.id == track)
    }

    /// Selects the item before or after the one selected on its track; with none selected, the nearest to the playhead
    /// on the track selected (the first track when none is).
    pub fn step_item(&mut self, window: &EditorWindow, forward: bool) {
        let next = match self.selected.last() {
            Some(id) => self.lanes.beside(id, forward),
            None => {
                let lane = self.selected_lane().unwrap_or(0);
                self.lanes.nearest(lane, self.playhead, forward)
            }
        };
        let Some(id) = next.map(str::to_owned) else {
            return;
        };
        let &(lane, index) = &self.lanes.index[&id];
        self.set_selection(window, vec![id]);
        let (x, w) = self.lanes.extent_px(lane, index, self.px);
        self.reveal(window, lane, Some((x, x + w)));
    }

    /// Selects the track above or under the one selected, or the first.
    pub fn step_track(&mut self, window: &EditorWindow, down: bool) {
        let last = self.lanes.lanes.len().saturating_sub(1);
        let lane = match self.selected_lane() {
            Some(lane) if down => (lane + 1).min(last),
            Some(lane) => lane.saturating_sub(1),
            None => 0,
        };
        if let Some(id) = self.track_at(lane) {
            self.select_track(window, Some(&id));
            self.reveal(window, lane, None);
        }
    }

    /// Scrolls the least that shows the lane and, if it is given, the stretch of it between two pixels.
    pub(super) fn reveal(&mut self, window: &EditorWindow, lane: usize, span: Option<(f64, f64)>) {
        let into = |scroll: f64, view: f64, from: f64, to: f64| scroll.max(to - view).min(from);
        let (y, h) = (self.lanes.lanes[lane].y, self.lanes.lanes[lane].h);
        let top = into(self.scroll_y, self.view_h, y, y + h);
        let left = span.map_or(self.scroll_x, |(from, to)| {
            into(self.scroll_x, self.view_w, from, to)
        });
        if (left, top) != (self.scroll_x, self.scroll_y) {
            self.scrolled_by_hand(window, left, top);
        }
    }

    /// The kind of lane of the one item that is selected.
    pub fn selected_kind(&self) -> Option<Kind> {
        let [id] = &self.selected[..] else {
            return None;
        };
        let &(l, _) = self.lanes.index.get(id)?;
        Some(self.lanes.lanes[l].kind)
    }

    /// The codec of each video of the show, by id.
    pub fn codecs(&self) -> HashMap<String, String> {
        self.media
            .video
            .iter()
            .map(|(id, video)| (id.clone(), video.codec.clone()))
            .collect()
    }

    /// The id of the track of the header `index`.
    pub fn track_at(&self, index: usize) -> Option<String> {
        self.lanes.lanes.get(index).map(|lane| lane.id.clone())
    }

    /// The track that is selected when it holds notes, which is where a new note goes.
    pub fn selected_notes(&self) -> Option<String> {
        let lane = &self.lanes.lanes[self.selected_lane()?];
        (lane.kind == Kind::Notes).then(|| lane.id.clone())
    }

    /// The region that covers the items selected, `None` when they cover nothing.
    pub fn region_request(&self, label: &str) -> Option<Request> {
        let spans = self.selected.iter().filter_map(|id| self.describe(id));
        let (start, end) = spans.fold((f64::INFINITY, 0.0_f64), |(a, b), (_, start, end)| {
            (a.min(start), b.max(end))
        });
        (end > start).then(|| {
            Request::Marks(xhape_project::MarksOp::AddRegion {
                start: start.round() as u64,
                end: end.round() as u64,
                label: label.to_owned(),
            })
        })
    }

    /// The id of the track whose header is at `y` pixels from the top of the rows.
    pub fn header_at(&self, y: f64) -> Option<String> {
        let lane = &self.lanes.lanes[self.lanes.lane_at(y)?];
        Some(lane.id.clone())
    }

    /// Writes the rows of the SELECTION panel: of the item or track selected, if it has any. `kept` changes only the
    /// ones that say something else, so the slider or the palette in use stays under the pointer.
    pub fn show_inspector(
        &mut self,
        window: &EditorWindow,
        project: &Project,
        active: &str,
        mut live: Live,
        say: Say,
        kept: bool,
    ) {
        live.point = self.selected.first().and_then(|id| self.chosen(id));
        live.picture = self.picture;
        let ids = if self.selected.is_empty() {
            &[][..]
        } else {
            &self.selected[..]
        };
        let before = self.panel.take();
        self.panel = project.timeline(active).and_then(|timeline| {
            Panel::of(
                project,
                timeline,
                ids,
                self.selected_track.as_deref(),
                &live,
                say,
            )
        });
        if let (true, Some(before), Some(panel)) = (kept, &before, &self.panel)
            && before.rows.len() == panel.rows.len()
            && std::iter::zip(&before.rows, &panel.rows).all(|(a, b)| a.key == b.key)
        {
            for (at, (old, new)) in std::iter::zip(&before.rows, &panel.rows).enumerate() {
                if old != new {
                    self.inspector.set_row_data(at, inspector_row(new));
                }
            }
            return;
        }
        let rows: Vec<InspectorRow> = self
            .panel
            .iter()
            .flat_map(|panel| &panel.rows)
            .map(inspector_row)
            .collect();
        self.inspector.set_vec(rows);
        let _ = window;
    }

    /// Draws the curve `of`, called `name`, over the pictures of the video clips.
    pub fn show_curve(&mut self, window: &EditorWindow, of: ClipCurve, name: &str) {
        self.picture = of;
        self.selected_point = None;
        self.lanes.show(of, name);
        self.update(window);
    }

    /// What a field of the panel asked for.
    pub fn inspect(&self, key: &str, what: Used<'_>, say: Say) -> Outcome {
        match (&self.panel, what) {
            (Some(panel), Used::Text(text)) => panel.commit(key, text, say),
            (Some(panel), Used::Pick(index)) => panel.pick(key, index, say),
            (Some(panel), Used::Press(on)) => panel.press(key, on),
            (Some(panel), Used::Slide(slide)) => panel.slide(key, slide),
            (None, _) => Outcome::Nothing,
        }
    }

    /// Update the meter without rebuilding the project or disturbing the stop button.
    pub fn recording_level(&self, rows: [inspector::Row; 2]) {
        if let Some(panel) = &self.panel {
            for row in rows {
                if let Some(index) = panel.rows.iter().position(|r| r.key == row.key) {
                    self.inspector.set_row_data(index, inspector_row(&row));
                }
            }
        }
    }

    /// The text of the field `key` was refused: it shows `message` under it.
    pub fn refuse(&self, key: &str, message: &str) {
        if let Some(at) = self
            .panel
            .as_ref()
            .and_then(|p| p.rows.iter().position(|r| r.key == key))
            && let Some(mut row) = self.inspector.row_data(at)
        {
            row.invalid = true;
            row.note = message.into();
            self.inspector.set_row_data(at, row);
        }
    }

    /// Every item, or every point of the curve that has one chosen.
    pub fn select_all(&mut self, window: &EditorWindow) {
        if let Some(((l, i), of, index)) = self.point() {
            let item = &self.lanes.lanes[l].items[i];
            let others = (0..item.points(of).len()).filter(|at| *at != index);
            let picked = others.chain([index]).collect();
            self.selected_point = Some((item.id.clone(), of, picked));
            self.update(window);
            return;
        }
        let all = self.lanes.all_ids();
        self.set_selection(window, all);
    }

    pub fn all_ids(&self) -> Vec<String> {
        self.lanes.all_ids()
    }

    /// Selects the items that were not among `before`.
    pub fn select_new(&mut self, window: &EditorWindow, before: &[String]) {
        let before: HashSet<&String> = before.iter().collect();
        let mut new = self.lanes.all_ids();
        new.retain(|id| !before.contains(id));
        self.set_selection(window, new);
    }

    pub fn deselect(&mut self, window: &EditorWindow) {
        self.set_selection(window, Vec::new());
    }

    /// The label and the start and end (as frames from the origin) of the item `id`, for the panel.
    pub fn describe(&self, id: &str) -> Option<(String, f64, f64)> {
        let &(l, i) = self.lanes.index.get(id)?;
        let item = &self.lanes.lanes[l].items[i];
        Some((item.label.clone(), item.start, item.start + item.len))
    }

    /// Writes what the SELECTION panel says: the item selected with where it lies, or how many are.
    pub fn show_selection(
        &self,
        window: &EditorWindow,
        rate: xhape_core::FrameRate,
        start: u64,
        many: &dyn Fn(usize) -> String,
        hint: &str,
    ) {
        let span = |label: String, a: f64, b: f64| {
            let at = |frame: f64| editor::readout(start + frame as u64, rate);
            let detail = if b > a {
                format!("{} - {}", at(a), at(b))
            } else {
                at(a)
            };
            (label, detail)
        };
        let (title, detail) = match self.selected.as_slice() {
            // A mark of a rail that is picked stands in for the items, which it let go of.
            [] => self
                .picked_mark
                .as_deref()
                .and_then(|id| self.marks.iter().chain(&self.controls).find(|m| m.id == id))
                .map_or_else(Default::default, |m| span(m.name.clone(), m.start, m.end)),
            [id] => self
                .describe(id)
                .map_or_else(Default::default, |(label, a, b)| span(label, a, b)),
            more => (many(more.len()), hint.to_owned()),
        };
        let data = window.global::<TimelineData>();
        data.set_selection_title(title.into());
        data.set_selection_detail(detail.into());
    }

    pub fn snap_on(&self) -> bool {
        self.snap_on
    }

    pub fn toggle_snap(&mut self, window: &EditorWindow) {
        self.snap_on = !self.snap_on;
        window.global::<TimelineData>().set_snap_on(self.snap_on);
    }

    pub fn sources(&self) -> Sources {
        self.sources
    }

    /// Turns a source of the magnet on or off: 0 grid, 1 items, 2 playhead, 3 markers.
    pub fn toggle_source(&mut self, which: u8) {
        let s = &mut self.sources;
        match which {
            0 => s.grid = !s.grid,
            1 => s.items = !s.items,
            2 => s.playhead = !s.playhead,
            _ => s.markers = !s.markers,
        }
    }

    /// The step of the snap grid, as its index in `GridStep::ALL`.
    pub fn grid_step(&self) -> u8 {
        GridStep::ALL
            .iter()
            .position(|s| *s == self.step)
            .map_or(0, |i| i as u8)
    }

    pub fn set_grid_step(&mut self, index: u8) {
        if let Some(&step) = GridStep::ALL.get(usize::from(index)) {
            self.step = step;
        }
    }

    pub fn ripple(&self) -> Ripple {
        self.ripple
    }

    pub fn set_ripple(&mut self, window: &EditorWindow, ripple: Ripple) {
        self.ripple = ripple;
        window
            .global::<TimelineData>()
            .set_ripple_mode(match ripple {
                Ripple::Off => 0,
                Ripple::Track => 1,
                Ripple::All => 2,
            });
    }

    pub fn cycle_ripple(&mut self, window: &EditorWindow) {
        let next = match self.ripple {
            Ripple::Off => Ripple::Track,
            Ripple::Track => Ripple::All,
            Ripple::All => Ripple::Off,
        };
        self.set_ripple(window, next);
    }

    /// The track at `index` of the lanes.
    pub fn track_id(&self, index: usize) -> Option<&str> {
        self.lanes.lanes.get(index).map(|lane| lane.id.as_str())
    }

    /// Moves the fader of a header while it is dragged, before the edit is made.
    pub fn preview_gain(&self, index: usize, position: f32, db: f32) {
        if let Some(mut row) = self.headers.row_data(index) {
            row.fader = position;
            row.gain = meter::format_db(db).into();
            self.headers.set_row_data(index, row);
        }
    }

    /// Whether the item `id` is on a locked track.
    pub(super) fn locked(&self, id: &str) -> bool {
        self.lanes
            .index
            .get(id)
            .is_some_and(|&(l, _)| self.lanes.lanes[l].locked)
    }

    pub fn track_muted(&self, index: usize) -> bool {
        self.lanes.lanes.get(index).is_some_and(|lane| lane.muted)
    }

    /// Delete: the selected items go, with ripple if it is on.
    pub fn delete_request(&self) -> Option<Request> {
        let ids: Vec<String> = self
            .selected
            .iter()
            .filter(|id| {
                self.lanes
                    .index
                    .get(*id)
                    .is_some_and(|&(l, _)| self.lanes.lanes[l].kind != Kind::Voice)
            })
            .cloned()
            .collect();
        (!ids.is_empty()).then_some(Request::Remove {
            ids,
            ripple: self.ripple,
        })
    }

    /// An arrow key with items selected: they move by `by` frames, but not before the start of the timeline.
    /// `None` when nothing is selected or there is no room to go.
    pub fn nudge_request(&self, by: i64) -> Option<Request> {
        let ids: Vec<String> = self
            .selected
            .iter()
            .filter(|id| {
                self.lanes
                    .index
                    .get(*id)
                    .is_some_and(|&(l, _)| self.lanes.lanes[l].kind != Kind::Voice)
            })
            .cloned()
            .collect();
        if ids.is_empty() {
            return None;
        }
        let delta = by.max(-(self.lanes.group_start(&ids) as i64));
        (delta != 0).then_some(Request::Move {
            ids,
            delta,
            ripple: self.ripple,
            onto: None,
        })
    }

    /// Whether an arrow key has items to move.
    pub fn can_nudge(&self) -> bool {
        self.selected.iter().any(|id| {
            self.lanes
                .index
                .get(id)
                .is_some_and(|&(l, _)| self.lanes.lanes[l].kind != Kind::Voice)
        })
    }

    /// Split: the selected clip is cut at the playhead. `Err` is the key of what to tell the user.
    pub fn split_request(&self) -> Result<Request, &'static str> {
        let Some(&(l, i)) = self.selected.last().and_then(|id| self.lanes.index.get(id)) else {
            return Err("status.splitNeedsClip");
        };
        let lane = &self.lanes.lanes[l];
        if !lane.kind.is_clip() {
            return Err("status.splitNeedsClip");
        }
        Ok(Request::Split {
            id: lane.items[i].id.clone(),
            video: lane.kind == Kind::Video,
            frame: self.playhead.max(0.0) as u64,
        })
    }
}
