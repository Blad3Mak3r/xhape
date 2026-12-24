//! The context menus of the timeline, and renaming tracks, clips and tabs.

use super::*;

impl TimelineView {
    /// What a right click landed on, in the clip area (`area` 2, at `x`, `y` of it) or in the headers (3, `y` counted
    /// from the top of the rows). A click on an item that is not selected selects it, as a click would.
    pub fn context_spot(
        &mut self,
        window: &EditorWindow,
        area: i32,
        (x, y): (f64, f64),
        playhead: u64,
    ) -> Where {
        let snap = self.snap_on;
        if area == 3 {
            return match self.lanes.lane_at(y) {
                Some(l) => {
                    let lane = &self.lanes.lanes[l];
                    Where::Header {
                        kind: lane.kind,
                        track: lane.id.clone(),
                        switches: lane.into(),
                        collapsed: lane.collapsed,
                        unity: lane.gain_db == 0.0,
                        playhead,
                        snap,
                    }
                }
                None => Where::Tracks { playhead },
            };
        }
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        if let Some((l, i, Handle::Point(of, index), _)) = self.grip_at(cx, cy) {
            let item = &self.lanes.lanes[l].items[i];
            let among = self.points(&item.id).is_some_and(|(curve, picked)| {
                curve == of && picked.len() > 1 && picked.contains(&index)
            });
            if among {
                return Where::Points;
            }
            let spot = context::point_spot(item, of, index, playhead);
            if let Some(spot) = spot {
                // Its handles show, as after a click on it.
                self.selected_point = Some((item.id.clone(), of, vec![index]));
                self.update(window);
                return spot;
            }
        }
        self.drop_point(window);
        let Some(hit) = self.lanes.hit(self.px, cx, cy) else {
            return Where::Empty { playhead, snap };
        };
        let lane = &self.lanes.lanes[hit.lane];
        let (kind, track) = (lane.kind, lane.id.clone());
        if let Some((id, _)) = hit.item {
            let (l, i) = self.lanes.index[&id];
            let item = &self.lanes.lanes[l].items[i];
            let (at, unity) = (item.start as u64, lane.gain_db == 0.0);
            let switches = lane.into();
            let clip = kind.is_clip().then(|| {
                let add = self.new_point((l, i), (cx, cy));
                context::clip_spot(item, kind, self.snapped(&id, cx), add, self.picture)
            });
            if !self.picked.contains(&id) {
                self.picked_mark = None;
                self.set_selection(window, vec![id.clone()]);
            }
            return Where::Item {
                kind,
                track,
                id,
                at,
                switches,
                unity,
                snap,
                clip: clip.flatten(),
            };
        }
        Where::Lane {
            kind,
            track,
            switches: lane.into(),
            at: (cx / self.px).round().max(0.0) as u64,
            playhead,
            snap,
        }
    }

    /// A double click in the clip area on the empty part of a lane that holds notes, events or orders: what adding
    /// one there does, at the frame the magnet picks.
    pub fn add_spot(&self, x: f64, y: f64) -> Option<(Kind, String, u64)> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let lane = &self.lanes.lanes[hit.lane];
        if hit.item.is_some() || lane.kind.is_clip() {
            return None;
        }
        let frame = self
            .magnet()
            .point((cx / self.px).round().max(0.0), &[], false)
            .0;
        Some((lane.kind, lane.id.clone(), frame as u64))
    }

    /// A double click in the clip area on the label of an audio clip: its name is typed over.
    pub fn clip_label_at(&self, x: f64, y: f64) -> Option<String> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let (id, _) = hit.item?;
        let lane = &self.lanes.lanes[hit.lane];
        (lane.kind == Kind::Audio && cy - lane.y < 24.0).then_some(id)
    }

    /// A double click in the headers, at `y` from the top of the rows: the track whose name it landed on.
    pub fn header_name_at(&self, x: f64, y: f64) -> Option<String> {
        let lane = &self.lanes.lanes[self.lanes.lane_at(y)?];
        let top = Self::name_top(lane);
        let to = if lane.locked {
            NAME_TO + SWITCH_W
        } else {
            NAME_TO
        };
        let inside = y - lane.y >= top && y - lane.y < top + 28.0;
        (inside && (NAME_FROM..=HEADER_W - to).contains(&x)).then(|| lane.id.clone())
    }

    /// Where the name row of a header begins.
    pub(super) fn name_top(lane: &xhape_app::timeline_view::lanes::Lane) -> f64 {
        if lane.kind.is_audio() && !lane.collapsed {
            8.0
        } else {
            4.0
        }
    }

    pub(super) fn start_naming(
        &mut self,
        window: &EditorWindow,
        naming: Naming,
        rename_in: i32,
        text: &str,
    ) {
        self.stop_rename(window);
        self.naming = Some(naming);
        let data = window.global::<TimelineData>();
        data.set_rename_in(rename_in);
        data.set_rename_text(text.into());
        data.set_rename_on(true);
    }

    /// Shows the field that types over the name of the track `id`.
    pub fn rename_track(&mut self, window: &EditorWindow, id: &str) {
        let Some(lane) = self.lanes.lanes.iter().find(|l| l.id == id) else {
            return;
        };
        let (y, name) = (lane.y + Self::name_top(lane), lane.name.clone());
        self.start_naming(window, Naming::Track(id.to_owned()), 1, &name);
        window.global::<TimelineData>().set_rename_y(len(y));
    }

    /// Shows the field that types over the name of the clip `id`.
    pub fn rename_clip(&mut self, window: &EditorWindow, id: &str) {
        let Some(&(l, i)) = self.lanes.index.get(id) else {
            return;
        };
        let (x, w) = self.lanes.extent_px(l, i, self.px);
        let lane = &self.lanes.lanes[l];
        let (y, name) = (lane.y + 4.0, lane.items[i].label.clone());
        self.start_naming(window, Naming::Clip(id.to_owned()), 2, &name);
        let data = window.global::<TimelineData>();
        data.set_rename_x(len(x));
        data.set_rename_y(len(y));
        data.set_rename_w(len(w));
    }

    /// Shows the field that types the value of a point of the clip `id`, over the point.
    pub fn type_point(&mut self, window: &EditorWindow, id: &str, of: ClipCurve, index: usize) {
        let Some(&at) = self.lanes.index.get(id) else {
            return;
        };
        let Some((value, (x, y))) = self.point_at(at, of, index) else {
            return;
        };
        let naming = Naming::Point(id.to_owned(), of, index);
        self.start_naming(window, naming, 2, &blocks::value_text(of, value));
        let data = window.global::<TimelineData>();
        data.set_rename_x(len(x + 10.0));
        // Over the point, or under it at the top of the view.
        let above = y - 34.0;
        data.set_rename_y(len(if above < self.scroll_y {
            y + 10.0
        } else {
            above
        }));
        data.set_rename_w(len(0.0));
    }

    /// Shows the field that types over the name of the tab `index`, which is `id` and is called `name`.
    pub fn rename_tab(&mut self, window: &EditorWindow, index: usize, id: &str, name: &str) {
        self.start_naming(window, Naming::Timeline(id.to_owned()), 3, name);
        window
            .global::<TimelineData>()
            .set_rename_x(len(index as f64 * TAB_W));
    }

    /// The tab `from` was dragged `dx` pixels, among `count`: the line where it would land, and the index it takes.
    pub fn drag_tab(&self, window: &EditorWindow, from: usize, dx: f64, count: usize) -> usize {
        let to = context::drop_index(&vec![TAB_W; count], from, dx);
        let above = if to <= from { to } else { to + 1 };
        window.global::<TimelineData>().set_tab_line(if to == from {
            len(-1.0)
        } else {
            len(above as f64 * TAB_W)
        });
        to
    }

    pub fn drop_tab(&self, window: &EditorWindow) {
        window.global::<TimelineData>().set_tab_line(len(-1.0));
    }
}
