//! The pointer on the lanes: picking, moving, trimming, fades and envelopes.

use super::*;

impl TimelineView {
    /// The press of the primary button in the clip area at (`x`, `y`) of it.
    pub fn press(&mut self, window: &EditorWindow, x: f64, y: f64, mods: Mods) {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        self.gesture = Gesture::None;
        if let Some((l, i, handle, _)) = self.grip_at(cx, cy) {
            self.press_grip(window, (l, i), handle, (cx, cy), mods);
            return;
        }
        // The keys go back to the clip.
        self.drop_point(window);
        let hit = self.lanes.hit(self.px, cx, cy).and_then(|hit| hit.item);
        let Some((id, part)) = hit else {
            let base = if (mods.shift || mods.ctrl) && self.selected_kind() != Some(Kind::Voice) {
                self.selected.clone()
            } else {
                self.set_selection(window, Vec::new());
                Vec::new()
            };
            self.gesture = Gesture::Box {
                x0: cx,
                y0: cy,
                base,
            };
            return;
        };
        let Some(&(l, i)) = self.lanes.index.get(&id) else {
            return;
        };
        let lane = &self.lanes.lanes[l];
        let (kind, item) = (lane.kind, &lane.items[i]);
        let (start, len) = (item.start, item.len);
        if lane.locked {
            self.set_selection(window, vec![id]);
            return;
        }
        let pick = lane.movable();
        if part != Part::Body {
            self.set_selection(window, vec![id.clone()]);
            let exclude: HashSet<&str> = [id.as_str()].into();
            let targets = edit::targets(
                &self.lanes,
                &exclude,
                Some(self.playhead),
                &self.mark_frames,
                self.sources,
            );
            let end = part == Part::End;
            let edge = if end { start + len } else { start };
            self.gesture = Gesture::Trim {
                id,
                video: kind == Kind::Video,
                end,
                stretch: mods.ctrl,
                edge,
                to: edge,
                other: if end { start } else { start + len },
                targets,
            };
            return;
        }
        if pick && mods.shift {
            let range = self
                .selected
                .last()
                .and_then(|anchor| self.lanes.range(anchor, &id));
            self.set_selection(window, range.unwrap_or_else(|| vec![id]));
            return;
        }
        let mut click = Click::None;
        if pick && mods.ctrl && self.selected_kind() != Some(Kind::Voice) {
            if self.picked.contains(&id) {
                click = Click::Toggle;
            } else {
                let more = edit::toggled(&self.selected, &id);
                self.set_selection(window, more);
            }
        } else if pick && self.selected.len() >= 2 && self.picked.contains(&id) {
            click = Click::Collapse;
        } else {
            self.set_selection(window, vec![id.clone()]);
        }
        let group = self.selected.len() >= 2 && self.picked.contains(&id);
        let ids = if group {
            self.selected.clone()
        } else {
            vec![id.clone()]
        };
        let exclude: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let targets = edit::targets(
            &self.lanes,
            &exclude,
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        let floor = if group {
            self.lanes.group_start(&ids)
        } else {
            start
        };
        self.gesture = Gesture::Drag {
            press_x: cx,
            id,
            drag: Drag {
                ids,
                start,
                len,
                floor,
                targets,
            },
            click,
            by: 0,
            onto: None,
        };
    }

    /// The pointer moved over the clip area, with a gesture or without.
    pub fn pointer(&mut self, window: &EditorWindow, x: f64, y: f64, alt: bool) {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let data = window.global::<TimelineData>();
        let magnet = self.magnet();
        let mut gesture = std::mem::take(&mut self.gesture);
        match &mut gesture {
            Gesture::None => {
                let over = self.lanes.hit(self.px, cx, cy).and_then(|h| h.item);
                let hot = over.as_ref().map(|(id, _)| id.clone());
                if hot != self.hot {
                    self.hot = hot;
                    self.update(window);
                }
                let cursor = match (self.grip_at(cx, cy), over) {
                    (Some((.., Handle::Fade { .. }, _)), _) => 2,
                    (Some((.., Handle::Point(..) | Handle::Bend { .. }, _)), _) => 3,
                    (None, Some((id, _))) if self.locked(&id) => 0,
                    (None, Some((_, Part::Body))) => 1,
                    (None, Some(_)) => 2,
                    (None, None) => 0,
                };
                data.set_lane_cursor(cursor);
            }
            Gesture::Fade {
                of,
                out,
                to,
                targets,
                was,
                ..
            } => {
                let raw = (cx / self.px).round().max(0.0);
                let (snapped, guide) = magnet.point(raw, targets, alt);
                *to = Some(snapped.max(0.0));
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
                if let Some(&(l, i)) = self.lanes.index.get(&was.id) {
                    let item = blocks::with_fade(was, *of, *out, snapped);
                    // Its handles show from the start.
                    self.selected_point = blocks::fade_of(&item, *of, *out)
                        .map(|whole| (item.id.clone(), *of, vec![whole]));
                    self.lanes.lanes[l].items[i] = item;
                    self.update(window);
                    let edge = if *out { was.start + was.len } else { was.start };
                    let seconds = (snapped - edge).abs().min(was.len) / self.lanes.fps;
                    self.show_value(window, (l, i), Some(format!("{seconds:.2} s")));
                }
            }
            Gesture::Point {
                id,
                of,
                index,
                press,
                moved,
                targets,
                was,
            } => {
                let picked = self
                    .points(id)
                    .map_or(&[][..], |(_, picked)| picked)
                    .to_vec();
                if let Some(&(l, i)) = self.lanes.index.get(id.as_str()) {
                    let lane = &self.lanes.lanes[l];
                    let item = &lane.items[i];
                    let strip = lane
                        .curves(item, self.px)
                        .into_iter()
                        .find_map(|(strip, _)| (strip.of == *of).then_some(strip));
                    if let (Some(strip), Some(point)) = (strip, was.get(*index)) {
                        let (mut tick, value) = blocks::dragged(
                            point.at,
                            point.value,
                            cx - press.0,
                            cy - press.1,
                            &strip,
                        );
                        let origin = item.start - strip.g.offset;
                        let whole = (origin + tick / 1000.0).round();
                        let (snapped, guide) = magnet.point(whole, targets, alt);
                        if snapped != whole {
                            tick = (snapped - origin) * 1000.0;
                        }
                        data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
                        let by = tick.round() as i64 - point.at as i64;
                        let preview = match picked.len() {
                            2.. => moved_points(was, *of, &picked, by, value - point.value)
                                .unwrap_or_else(|_| was.clone()),
                            _ => blocks::preview_move(was, *index, tick.max(0.0), value, &strip),
                        };
                        *moved = Some((preview[*index].at as i64, preview[*index].value));
                        *self.lanes.lanes[l].items[i].points_mut(*of) = preview;
                        self.update(window);
                        self.show_value(window, (l, i), None);
                    }
                }
            }
            Gesture::Bend {
                of,
                from,
                second,
                stretch,
                grab,
                was,
                bezier,
                moved,
            } => {
                if let Some(&(l, i)) = self.lanes.index.get(&was.id) {
                    *bezier = stretch.pulled(*bezier, *second, (cx - grab.0, cy - grab.1));
                    *moved = true;
                    self.lanes.lanes[l].items[i].bend(*of, *from, *bezier);
                    self.update(window);
                }
            }
            Gesture::Drag {
                press_x,
                id,
                drag,
                by,
                onto,
                ..
            } => {
                let (delta, guide) = drag.delta(cx - *press_x, &magnet, alt);
                *by = delta;
                // Only what is in view is a place to drop on.
                let found = (0.0..=self.view_h)
                    .contains(&y)
                    .then(|| self.lanes.onto(&drag.ids, id, cy))
                    .flatten();
                let landing = found.as_ref().map_or(&[][..], |(_, landing)| landing);
                let ghosts = if delta == 0 && landing.is_empty() {
                    Vec::new()
                } else {
                    self.ghosts(&drag.ids, delta, landing)
                };
                *onto = found.map(|(onto, _)| onto);
                data.set_ghosts(ModelRc::new(VecModel::from(ghosts)));
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
            }
            Gesture::Trim {
                other,
                to,
                targets,
                id,
                ..
            } => {
                let raw = (cx / self.px).round().max(0.0);
                let (snapped, guide) = magnet.point(raw, targets, alt);
                *to = snapped.max(0.0);
                let lane = self.lanes.index.get(id).map(|&(l, _)| &self.lanes.lanes[l]);
                let ghost = Ghost {
                    x: len(frame_x(to.min(*other), self.px)),
                    y: lane.map_or(0.0, |lane| len(lane.y + 6.0)),
                    w: len((*to - *other).abs() * self.px),
                    h: lane.map_or(0.0, |lane| len(lane.h - 12.0)),
                };
                data.set_ghosts(ModelRc::new(VecModel::from(vec![ghost])));
                data.set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
            }
            Gesture::Box { x0, y0, base } => {
                let (left, right) = (x0.min(cx), x0.max(cx));
                let (top, bottom) = (y0.min(cy), y0.max(cy));
                data.set_box_x(len(left - self.scroll_x));
                data.set_box_y(len(top - self.scroll_y));
                data.set_box_w(len(right - left));
                data.set_box_h(len(bottom - top));
                data.set_box_on(true);
                let hit = self.lanes.in_box(
                    (left / self.px).floor(),
                    (right / self.px).ceil(),
                    top,
                    bottom,
                );
                let all = edit::with_box(base, hit);
                if all != self.selected {
                    self.picked = all.iter().cloned().collect();
                    self.selected = all;
                    self.update(window);
                }
            }
        }
        self.gesture = gesture;
    }

    /// The value of a point of a curve of the clip `i` of the lane `l`, and where it is in content pixels.
    pub(super) fn point_at(
        &self,
        (l, i): (usize, usize),
        of: ClipCurve,
        index: usize,
    ) -> Option<(f32, (f64, f64))> {
        let lane = &self.lanes.lanes[l];
        let item = &lane.items[i];
        let (strip, _) = lane
            .curves(item, self.px)
            .into_iter()
            .find(|(strip, _)| strip.of == of)?;
        let point = item.points(of).get(index)?;
        let frame = item.start - strip.g.offset + point.at as f64 / 1000.0;
        let y = lane.y + CLIP_INSET / 2.0 + strip.y(point.value);
        Some((point.value, (frame_x(frame, self.px), y)))
    }

    /// Beside the point that is dragged, what it says: its value, or `text`.
    fn show_value(&self, window: &EditorWindow, at: (usize, usize), text: Option<String>) {
        let data = window.global::<TimelineData>();
        data.set_value_text("".into());
        let chosen = self.chosen(&self.lanes.lanes[at.0].items[at.1].id);
        let found = chosen.and_then(|(of, index)| Some((of, self.point_at(at, of, index)?)));
        if let Some((of, (value, (x, y)))) = found {
            data.set_value_x(len(x));
            data.set_value_y(len(y));
            data.set_value_text(text.unwrap_or_else(|| blocks::value_text(of, value)).into());
        }
    }

    /// The boxes the items `ids` would fill moved by `delta` frames, and to other lanes as `landing` says.
    pub(super) fn ghosts(
        &self,
        ids: &[String],
        delta: i64,
        landing: &[(usize, usize)],
    ) -> Vec<Ghost> {
        ids.iter()
            .filter_map(|id| self.lanes.index.get(id))
            .map(|&(l, i)| {
                let (x, w) = self.lanes.extent_px(l, i, self.px);
                let to = landing.iter().find(|(from, _)| *from == l);
                let Some(lane) = self.lanes.lanes.get(to.map_or(l, |(_, to)| *to)) else {
                    // A new track, under the others.
                    return Ghost {
                        x: len(x + delta as f64 * self.px),
                        y: len(self.lanes.rows_h + 6.0),
                        w: len(w),
                        h: len(FILLER_H - 12.0),
                    };
                };
                // The box the item fills in its lane: a clip nearly all of it, a tag its strip.
                let (top, h) = if lane.kind.is_clip() {
                    (6.0, lane.h - 12.0)
                } else if lane.kind == Kind::Voice {
                    let top = if lane.collapsed { 6.0 } else { 10.0 };
                    (top, lane.h - 2.0 * top)
                } else {
                    (8.0, 20.0)
                };
                Ghost {
                    x: len(x + delta as f64 * self.px),
                    y: len(lane.y + top),
                    w: len(w),
                    h: len(h),
                }
            })
            .collect()
    }

    /// The button went up: what the gesture asks of the project, if anything.
    pub fn release(&mut self, window: &EditorWindow) -> Option<Request> {
        let data = window.global::<TimelineData>();
        data.set_ghosts(ModelRc::new(VecModel::<Ghost>::default()));
        data.set_guide_x(-1.0);
        data.set_box_on(false);
        data.set_value_text("".into());
        match std::mem::take(&mut self.gesture) {
            Gesture::Drag {
                id,
                drag,
                click,
                by,
                onto,
                ..
            } => {
                if by != 0 || onto.is_some() {
                    return Some(self.lanes.move_request(drag.ids, by, self.ripple, onto));
                }
                match click {
                    Click::Collapse => self.set_selection(window, vec![id]),
                    Click::Toggle => {
                        let rest = edit::toggled(&self.selected, &id);
                        self.set_selection(window, rest);
                    }
                    Click::None => {}
                }
                None
            }
            Gesture::Trim {
                id,
                video,
                end,
                stretch,
                edge,
                to,
                ..
            } => (to != edge).then(|| {
                let frame = to.max(0.0) as u64;
                if stretch {
                    Request::Stretch {
                        id,
                        video,
                        end,
                        frame,
                    }
                } else {
                    Request::Trim {
                        id,
                        video,
                        end,
                        frame,
                    }
                }
            }),
            Gesture::Fade {
                video,
                of,
                out,
                to,
                was,
                ..
            } => {
                let start = was.start;
                let end = start + was.len;
                to.filter(|to| if out { *to < end } else { *to > start })
                    .map(|to| Request::Fade {
                        id: was.id,
                        video,
                        of,
                        out,
                        frame: to as u64,
                    })
            }
            Gesture::Point {
                id,
                of,
                index,
                moved,
                was,
                ..
            } => {
                let point = was.get(index)?;
                let picked = self.points(&id).map_or(&[][..], |(_, picked)| picked);
                let gone =
                    moved.filter(|&(at, value)| (at, value) != (point.at as i64, point.value));
                let Some((at, value)) = gone else {
                    // A click on one of several leaves that one alone.
                    if picked.len() > 1 {
                        self.selected_point = Some((id, of, vec![index]));
                        self.update(window);
                    }
                    return None;
                };
                Some(if picked.len() > 1 {
                    Request::Item(ItemOp::MoveCurvePoints {
                        id,
                        of,
                        indexes: picked.to_vec(),
                        by: at - point.at as i64,
                        value: value - point.value,
                    })
                } else {
                    Request::EnvelopeMove {
                        id,
                        of,
                        index,
                        at,
                        value,
                    }
                })
            }
            Gesture::Bend {
                of,
                from,
                was,
                bezier,
                moved,
                ..
            } => moved.then_some(Request::EnvelopeCurve {
                id: was.id,
                of,
                index: from,
                curve: EnvCurve::Bezier(bezier),
            }),
            Gesture::Box { .. } | Gesture::None => None,
        }
    }

    /// Escape during a fade or a point drag: the clip is as it was. False when there was no such drag.
    pub fn lane_cancel(&mut self, window: &EditorWindow) -> bool {
        let restored = match std::mem::take(&mut self.gesture) {
            Gesture::Point { id, of, was, .. } => {
                if let Some(&(l, i)) = self.lanes.index.get(&id) {
                    *self.lanes.lanes[l].items[i].points_mut(of) = was;
                }
                true
            }
            Gesture::Fade { was, .. } | Gesture::Bend { was, .. } => {
                if let Some(&(l, i)) = self.lanes.index.get(&was.id) {
                    self.lanes.lanes[l].items[i] = *was;
                }
                true
            }
            other => {
                self.gesture = other;
                false
            }
        };
        if restored {
            let data = window.global::<TimelineData>();
            data.set_guide_x(-1.0);
            data.set_value_text("".into());
            self.update(window);
        }
        restored
    }

    pub fn dragging(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }

    /// Resolve a file drop relative to the scrolled lane viewport.
    pub fn drop_spot(&self, x: f64, y: f64) -> (Option<String>, u64) {
        let cx = x + self.scroll_x;
        let track = self
            .lanes
            .hit(self.px, cx, y + self.scroll_y)
            .map(|hit| self.lanes.lanes[hit.lane].id.clone());
        (track, self.frame_at(cx))
    }

    /// A double click at (`x`, `y`) of the clip area on the empty part of a notes lane: the track and the frame.
    pub fn note_spot(&self, x: f64, y: f64) -> Option<(String, u64)> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        let hit = self.lanes.hit(self.px, cx, cy)?;
        let lane = &self.lanes.lanes[hit.lane];
        if hit.item.is_some() || lane.kind != Kind::Notes {
            return None;
        }
        let frame = self
            .magnet()
            .point((cx / self.px).round().max(0.0), &[], false)
            .0;
        Some((lane.id.clone(), frame as u64))
    }

    /// The grip under the content point (`cx`, `cy`) of a clip that is selected: its lane and item, the grip, and
    /// where the clip's box starts.
    pub(super) fn grip_at(&self, cx: f64, cy: f64) -> Option<(usize, usize, Handle, (f64, f64))> {
        let l = self.lanes.lane_at(cy)?;
        let lane = &self.lanes.lanes[l];
        if !lane.kind.is_clip() {
            return None;
        }
        let frame = cx / self.px;
        let reach = 30.0 / self.px;
        for i in lane.span(frame - reach, frame + reach).rev() {
            let item = &lane.items[i];
            if !self.picked.contains(&item.id) {
                continue;
            }
            let origin = (frame_x(item.start, self.px), lane.y + CLIP_INSET / 2.0);
            let at = (cx - origin.0, cy - origin.1);
            if let Some(handle) = lane.grip(item, self.px, at, self.chosen(&item.id)) {
                return Some((l, i, handle, origin));
            }
        }
        None
    }

    /// A press on a grip starts its drag.
    pub(super) fn press_grip(
        &mut self,
        window: &EditorWindow,
        (l, i): (usize, usize),
        handle: Handle,
        press: (f64, f64),
        mods: Mods,
    ) {
        if let Handle::Point(of, index) = handle
            && (mods.ctrl || mods.shift)
        {
            let id = self.lanes.lanes[l].items[i].id.clone();
            self.pick_point(window, id, of, index, mods.shift);
            return;
        }
        let lane = &self.lanes.lanes[l];
        let (video, item) = (lane.kind == Kind::Video, lane.items[i].clone());
        let exclude: HashSet<&str> = [item.id.as_str()].into();
        let targets = edit::targets(
            &self.lanes,
            &exclude,
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        self.gesture = match handle {
            Handle::Fade { of, out } => Gesture::Fade {
                video,
                of,
                out,
                to: None,
                targets,
                was: Box::new(item.clone()),
            },
            Handle::Point(of, index) => Gesture::Point {
                id: item.id.clone(),
                of,
                index,
                press,
                moved: None,
                targets,
                was: item.points(of).to_vec(),
            },
            Handle::Bend { of, from, second } => {
                let bends = lane.bends(&item, self.px, self.chosen(&item.id));
                let bend = bends
                    .into_iter()
                    .find(|bend| (bend.0, bend.1) == (of, from));
                let Some((_, _, stretch, bezier)) = bend else {
                    return;
                };
                let (hx, hy) = stretch.handles(&bezier)[usize::from(second)];
                self.gesture = Gesture::Bend {
                    of,
                    from,
                    second,
                    stretch,
                    grab: (press.0 - hx, press.1 - hy),
                    was: Box::new(item),
                    bezier,
                    moved: false,
                };
                return;
            }
        };
        // The handles are those of the only clip selected.
        if self.selected.len() > 1 {
            self.set_selection(window, vec![item.id.clone()]);
        }
        // The panel offers the curve of the point that was pressed.
        self.selected_point = match handle {
            // One of several that are selected takes the others with it.
            Handle::Point(of, index) => {
                let mut picked = match self.points(&item.id) {
                    Some((curve, picked)) if curve == of && picked.contains(&index) => {
                        picked.to_vec()
                    }
                    _ => Vec::new(),
                };
                picked.retain(|other| *other != index);
                picked.push(index);
                Some((item.id, of, picked))
            }
            Handle::Fade { .. } | Handle::Bend { .. } => None,
        };
        self.update(window);
    }

    /// The points selected of a curve of the clip `id`, the one pressed last at the end, while it is the only clip selected.
    pub(super) fn points(&self, id: &str) -> Option<(ClipCurve, &[usize])> {
        self.selected_point
            .as_ref()
            .filter(|(of, ..)| self.selected.len() == 1 && of == id)
            .map(|(_, of, picked)| (*of, &picked[..]))
    }

    /// The one of those that was pressed last.
    pub(super) fn chosen(&self, id: &str) -> Option<(ClipCurve, usize)> {
        let (of, picked) = self.points(id)?;
        picked.last().map(|&index| (of, index))
    }

    /// Ctrl adds the point to the ones selected of its curve, or takes it away; Shift (`range`) selects all from the one
    /// pressed last to it.
    fn pick_point(
        &mut self,
        window: &EditorWindow,
        id: String,
        of: ClipCurve,
        index: usize,
        range: bool,
    ) {
        if self.selected.len() > 1 {
            self.set_selection(window, vec![id.clone()]);
        }
        let mut picked = match self.points(&id) {
            Some((curve, picked)) if curve == of => picked.to_vec(),
            _ => Vec::new(),
        };
        match picked.last() {
            Some(&from) if range => {
                picked = (from.min(index)..=from.max(index))
                    .filter(|at| *at != from)
                    .collect();
                picked.push(from);
            }
            _ if picked.contains(&index) => picked.retain(|other| *other != index),
            _ => picked.push(index),
        }
        self.selected_point = (!picked.is_empty()).then_some((id, of, picked));
        self.update(window);
    }

    /// A double click at (`x`, `y`) of the clip area on the selected clip: on a point of a curve it removes it, elsewhere
    /// it adds one there to the curve of that part of the clip (at the frame the magnet picks), which is then the one
    /// chosen. On a handle that bends a line it makes the line straight again.
    pub fn envelope_request(&mut self, x: f64, y: f64) -> Option<Request> {
        let (cx, cy) = (x + self.scroll_x, y + self.scroll_y);
        if let Some((l, i, handle, _)) = self.grip_at(cx, cy) {
            return match handle {
                Handle::Point(of, index) => {
                    self.selected_point = None;
                    Some(Request::EnvelopeRemove {
                        id: self.lanes.lanes[l].items[i].id.clone(),
                        of,
                        index,
                    })
                }
                Handle::Bend { of, from, .. } => {
                    let item = &self.lanes.lanes[l].items[i];
                    let [a, b] = [from, from + 1].map(|index| item.points(of)[index].value);
                    Some(Request::EnvelopeCurve {
                        id: item.id.clone(),
                        of,
                        index: from,
                        curve: xhape_project::straight(of, a, b),
                    })
                }
                Handle::Fade { .. } => None,
            };
        }
        let (id, part) = self.lanes.hit(self.px, cx, cy)?.item?;
        let &(l, i) = self.lanes.index.get(&id)?;
        if part != Part::Body || !self.picked.contains(&id) {
            return None;
        }
        let (of, at, value) = self.new_point((l, i), (cx, cy))?;
        self.choose_new(&id, of, at);
        Some(Request::EnvelopeAdd { id, of, at, value })
    }

    /// The point that is about to be added at the tick `at` is the one chosen.
    pub fn choose_new(&mut self, id: &str, of: ClipCurve, at: i64) {
        if let Some(&(l, i)) = self.lanes.index.get(id) {
            let points = self.lanes.lanes[l].items[i].points(of);
            let index = points.partition_point(|point| (point.at as i64) < at);
            self.selected_point = Some((id.to_owned(), of, vec![index]));
        }
    }

    /// The frame at `cx` of the content that the magnet picks, for something of the clip `id`.
    pub(super) fn snapped(&self, id: &str, cx: f64) -> f64 {
        let targets = edit::targets(
            &self.lanes,
            &[id].into(),
            Some(self.playhead),
            &self.mark_frames,
            self.sources,
        );
        self.magnet()
            .point((cx / self.px).round(), &targets, false)
            .0
    }

    /// The point that (`cx`, `cy`) of the content adds to a clip: the curve of that part of it, the tick of its file (at
    /// the frame the magnet picks) and the value. None where no curve is drawn.
    pub(super) fn new_point(
        &self,
        (l, i): (usize, usize),
        (cx, cy): (f64, f64),
    ) -> Option<(ClipCurve, i64, f32)> {
        let lane = &self.lanes.lanes[l];
        let item = &lane.items[i];
        let y = cy - (lane.y + CLIP_INSET / 2.0);
        // The last strip that starts above the press: the sound of a video clip is under its picture.
        let (strip, _) = lane
            .curves(item, self.px)
            .into_iter()
            .rfind(|(strip, _)| strip.top <= y.max(0.0))?;
        let left = frame_x(item.start, self.px);
        let snapped = self.snapped(&item.id, cx);
        let local = if snapped != (cx / self.px).round() {
            (snapped - item.start) * self.px
        } else {
            cx - left
        };
        let (at, value) = blocks::new_point(local, y, &strip);
        Some((strip.of, at, value))
    }
}
