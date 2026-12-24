//! The rails: markers, regions, tempo changes, loops and waits.

use super::*;

/// What a refused text of a popover says, as the key of its words.
const BPM_INVALID: &str = "tempo.bpm.invalid";

impl TimelineView {
    pub(super) fn rail_marks(&self, rail: u8) -> &[Mark] {
        if rail == 0 {
            &self.marks
        } else {
            &self.controls
        }
    }

    pub(super) fn rail_marks_mut(&mut self, rail: u8) -> &mut Vec<Mark> {
        if rail == 0 {
            &mut self.marks
        } else {
            &mut self.controls
        }
    }

    /// Draws the marks again, where they are now.
    pub(super) fn redraw_marks(&mut self) {
        self.marks_shown.clear();
        self.controls_shown.clear();
        self.update_marks();
    }

    /// The frame under a pixel of the clip area, as the pointer reads it.
    pub(super) fn rail_frame(&self, x: f64) -> f64 {
        ((x + self.scroll_x) / self.px).round().max(0.0)
    }

    /// Picks the mark `id` (or lets go of the one picked); the items are let go of in the same breath.
    pub(super) fn pick_mark(&mut self, window: &EditorWindow, id: Option<String>) {
        if self.picked_mark == id {
            return;
        }
        self.picked_mark = id;
        self.stop_rename(window);
        self.redraw_marks();
        self.show_popover(window);
    }

    /// Lets go of the picked mark.
    pub fn picked_mark(&self) -> Option<&str> {
        self.picked_mark.as_deref()
    }

    pub fn drop_mark(&mut self, window: &EditorWindow) {
        self.pick_mark(window, None);
    }

    /// The press of the primary button on a rail at `x` of the clip area. A mark is picked and can be dragged; the
    /// empty marker lane begins a region.
    pub fn rail_press(&mut self, window: &EditorWindow, rail: u8, x: f64, alt: bool) {
        let cx = x + self.scroll_x;
        let pointer = self.rail_frame(x);
        self.rail = RailGesture::None;
        match rails::hit(self.rail_marks(rail), self.px, cx) {
            Some((index, part)) => {
                let mark = self.rail_marks(rail)[index].clone();
                self.set_selection(window, Vec::new());
                self.pick_mark(window, Some(mark.id.clone()));
                let rest: Vec<Mark> = self
                    .marks
                    .iter()
                    .filter(|m| m.id != mark.id)
                    .cloned()
                    .collect();
                let targets = edit::targets(
                    &self.lanes,
                    &HashSet::new(),
                    Some(self.playhead),
                    &mark_frames(&rest),
                    self.sources,
                );
                self.rail = RailGesture::Move {
                    rail,
                    index,
                    press_x: cx,
                    drag: rails::Drag::new(&mark, part, pointer, targets),
                    moved: false,
                    placed: None,
                };
            }
            None => {
                self.pick_mark(window, None);
                if rail == 0 {
                    let targets = edit::targets(
                        &self.lanes,
                        &HashSet::new(),
                        Some(self.playhead),
                        &self.mark_frames,
                        self.sources,
                    );
                    self.rail = RailGesture::Draw {
                        press_x: cx,
                        draw: rails::Draw::new(pointer, &self.magnet(), alt, targets),
                        moved: false,
                        placed: None,
                    };
                }
            }
        }
    }

    /// The pointer moved with a press on a rail: the mark shows where it would land.
    pub fn rail_moved(&mut self, window: &EditorWindow, x: f64, alt: bool) {
        let (cx, pointer, magnet) = (x + self.scroll_x, self.rail_frame(x), self.magnet());
        let mut gesture = std::mem::take(&mut self.rail);
        let guide = match &mut gesture {
            RailGesture::None => return,
            RailGesture::Move {
                rail,
                index,
                press_x,
                drag,
                moved,
                placed,
            } => {
                if !*moved && (cx - *press_x).abs() < rails::DRAG_PX {
                    self.rail = gesture;
                    return;
                }
                *moved = true;
                let now = drag.place(pointer, &magnet, alt);
                if let Some(mark) = self.rail_marks_mut(*rail).get_mut(*index) {
                    (mark.start, mark.end) = (now.start, now.end);
                }
                *placed = Some(now);
                now.guide
            }
            RailGesture::Draw {
                press_x,
                draw,
                moved,
                placed,
            } => {
                if !*moved && (cx - *press_x).abs() < rails::DRAG_PX {
                    self.rail = gesture;
                    return;
                }
                let first = !*moved;
                *moved = true;
                let now = draw.place(pointer, &magnet, alt);
                if first {
                    self.marks.push(Mark {
                        id: DRAWING.into(),
                        kind: MarkKind::Region,
                        start: now.start,
                        end: now.end,
                        name: String::new(),
                        color: None,
                        hex: None,
                    });
                } else if let Some(mark) = self.marks.last_mut() {
                    (mark.start, mark.end) = (now.start, now.end);
                }
                *placed = Some(now);
                now.guide
            }
        };
        self.rail = gesture;
        self.redraw_marks();
        window
            .global::<TimelineData>()
            .set_guide_x(guide.map_or(-1.0, |f| len(frame_x(f, self.px))));
    }

    /// The button went up on a rail: the edit the drag asks for, if any. `label` names a region that was drawn.
    pub fn rail_released(&mut self, window: &EditorWindow, label: &str) -> Option<Request> {
        window.global::<TimelineData>().set_guide_x(-1.0);
        match std::mem::take(&mut self.rail) {
            RailGesture::Move {
                drag,
                moved: true,
                placed: Some(placed),
                ..
            } => drag.request(&placed, &self.timeline_id, &self.control_items),
            RailGesture::Draw {
                draw,
                moved: true,
                placed: Some(placed),
                ..
            } => {
                self.marks.retain(|m| m.id != DRAWING);
                self.redraw_marks();
                draw.request(&placed, label)
            }
            _ => None,
        }
    }

    /// Escape in the middle of a drag: the mark goes back. Whether there was a drag.
    pub fn rail_cancel(&mut self, window: &EditorWindow) -> bool {
        let gesture = std::mem::take(&mut self.rail);
        let moved = match gesture {
            RailGesture::Move {
                rail,
                index,
                drag,
                moved,
                ..
            } => {
                if let Some(mark) = self.rail_marks_mut(rail).get_mut(index) {
                    (mark.start, mark.end) = (drag.start, drag.end);
                }
                moved
            }
            RailGesture::Draw { moved, .. } => {
                self.marks.retain(|m| m.id != DRAWING);
                moved
            }
            RailGesture::None => false,
        };
        if moved {
            self.redraw_marks();
            window.global::<TimelineData>().set_guide_x(-1.0);
        }
        moved
    }

    /// A double click on a rail: the name of the mark under it is typed over.
    pub fn rail_double_click(&mut self, window: &EditorWindow, rail: u8, x: f64) {
        let hit = rails::hit(self.rail_marks(rail), self.px, x + self.scroll_x);
        if let Some((index, _)) = hit {
            let mark = &self.rail_marks(rail)[index];
            if mark.kind != MarkKind::Tempo {
                let id = mark.id.clone();
                self.start_rename(window, &id);
            }
        }
    }

    /// Shows the field that types over the name of the mark `id`.
    pub fn start_rename(&mut self, window: &EditorWindow, id: &str) {
        let found = [0u8, 1].into_iter().find_map(|rail| {
            self.rail_marks(rail)
                .iter()
                .find(|m| m.id == id)
                .map(|m| (rail, m.clone()))
        });
        let Some((rail, mark)) = found else { return };
        self.renaming = Some(id.to_owned());
        let data = window.global::<TimelineData>();
        data.set_rename_in(0);
        data.set_rename_rail(i32::from(rail));
        data.set_rename_x(len(frame_x(mark.start, self.px)));
        data.set_rename_w(len((frame_x(mark.end, self.px)
            - frame_x(mark.start, self.px))
        .max(0.0)));
        data.set_rename_text(mark.name.as_str().into());
        data.set_rename_on(true);
    }

    pub fn stop_rename(&mut self, window: &EditorWindow) {
        self.renaming = None;
        self.naming = None;
        window.global::<TimelineData>().set_rename_on(false);
    }

    /// The name typed over a mark: the edit it asks. The field is gone either way.
    pub fn rename_request(&mut self, window: &EditorWindow, text: &str) -> Option<Request> {
        if let Some(naming) = self.naming.clone() {
            self.stop_rename(window);
            let name = text.trim().to_owned();
            return match naming {
                Naming::Track(id) if !name.is_empty() => Some(Request::RenameTrack { id, name }),
                // A blank name takes the clip's own name away.
                Naming::Clip(id) => Some(Request::RenameClip { id, name }),
                Naming::Point(id, of, index) => {
                    let &(l, i) = self.lanes.index.get(&id)?;
                    let point = self.lanes.lanes[l].items[i].points(of).get(index)?;
                    Some(Request::EnvelopeMove {
                        id,
                        of,
                        index,
                        at: point.at as i64,
                        value: blocks::typed_value(of, &name)?,
                    })
                }
                Naming::Timeline(id) if !name.is_empty() => {
                    Some(Request::RenameTimeline { id, name })
                }
                _ => None,
            };
        }
        let id = self.renaming.clone()?;
        self.stop_rename(window);
        let kind = self
            .marks
            .iter()
            .chain(&self.controls)
            .find(|m| m.id == id)?
            .kind;
        rails::rename(kind, &id, text, &self.control_items, &self.timeline_id)
    }

    /// What a right click on a rail at `x` landed on.
    pub fn rail_spot(&self, rail: u8, x: f64) -> Spot {
        match rails::hit(self.rail_marks(rail), self.px, x + self.scroll_x) {
            Some((index, _)) => {
                let mark = &self.rail_marks(rail)[index];
                Spot::Mark {
                    kind: mark.kind,
                    id: mark.id.clone(),
                    hex: mark.hex.clone(),
                }
            }
            None if rail == 0 => Spot::Lane(self.rail_frame(x) as u64),
            None => Spot::Controls(self.rail_frame(x) as u64),
        }
    }

    /// The timeline the rails edit.
    pub fn timeline_id(&self) -> &str {
        &self.timeline_id
    }

    /// Delete with a mark picked: the edit that removes it.
    pub fn delete_mark_request(&self) -> Option<Request> {
        let id = self.picked_mark.as_ref()?;
        let kind = self
            .marks
            .iter()
            .chain(&self.controls)
            .find(|m| &m.id == id)?
            .kind;
        rails::Action::Delete {
            kind,
            id: id.clone(),
        }
        .request(&self.timeline_id, &|key| key.to_owned())
    }

    /// Writes the popover of the picked tempo change, wait or loop, or hides it.
    pub fn show_popover(&self, window: &EditorWindow) {
        let data = window.global::<TimelineData>();
        data.set_pop_kind(0);
        data.set_pop_invalid(false);
        let Some(id) = self.picked_mark.as_deref() else {
            return;
        };
        let at = |frame: u64| SharedString::from(editor::readout(frame, self.rate()));
        if let Some(form) = TempoForm::of(&self.tempo_changes, id) {
            data.set_pop_x(len(frame_x(form.at as f64, self.px)));
            data.set_pop_bpm(form.bpm.to_string().into());
            data.set_pop_beats(i32::from(form.beats) - 1);
            data.set_pop_unit(
                BEAT_UNITS
                    .iter()
                    .position(|&u| u == form.unit)
                    .map_or(-1, |i| i as i32),
            );
            data.set_pop_kind(1);
        } else if let Some(form) = ControlForm::of(&self.control_items, &self.timeline_id, id) {
            data.set_pop_x(len(frame_x(form.control.at as f64, self.px)));
            data.set_pop_name(form.control.name.as_str().into());
            data.set_pop_at(at(form.control.at));
            data.set_pop_end(at(form.end().unwrap_or(0)));
            data.set_pop_repeat(i32::from(form.turns().is_some()));
            data.set_pop_turns(form.turns().unwrap_or(2).to_string().into());
            data.set_pop_kind(if form.is_loop() { 3 } else { 2 });
        }
    }

    /// A field of the popover was typed: 0 BPM, 1 name, 2 position, 3 end, 4 turns. `Err` is the key of what to say.
    pub fn popover_typed(
        &self,
        window: &EditorWindow,
        field: i32,
        text: &str,
    ) -> Result<Option<Request>, &'static str> {
        let id = self.picked_mark.as_deref().ok_or("")?;
        if field == 0 {
            let form = TempoForm::of(&self.tempo_changes, id).ok_or("")?;
            return match form.with_bpm(text) {
                Some(request) => Ok((edit::parse_bpm(text) != Some(form.bpm)).then_some(request)),
                None => {
                    window.global::<TimelineData>().set_pop_invalid(true);
                    Err(BPM_INVALID)
                }
            };
        }
        let form = ControlForm::of(&self.control_items, &self.timeline_id, id).ok_or("")?;
        let field = match field {
            1 => Field::Name,
            2 => Field::At,
            3 => Field::End,
            _ => Field::Turns,
        };
        form.typed(field, text, self.rate())
            .map_err(|why| match why {
                rails::Refused::Timecode => "field.timecodeInvalid",
                rails::Refused::Number => "field.integerInvalid",
                rails::Refused::Name => "",
            })
    }

    /// A list of the popover was picked: 0 beats, 1 beat unit, 2 repeat.
    pub fn popover_picked(&self, what: i32, index: i32) -> Option<Request> {
        let id = self.picked_mark.as_deref()?;
        let index = usize::try_from(index).ok()?;
        match what {
            0 => TempoForm::of(&self.tempo_changes, id)
                .map(|form| form.with_beats(u8::try_from(index + 1).unwrap_or(1))),
            1 => {
                let unit = *BEAT_UNITS.get(index)?;
                TempoForm::of(&self.tempo_changes, id).map(|form| form.with_unit(unit))
            }
            _ => ControlForm::of(&self.control_items, &self.timeline_id, id)?.repeat(index == 1),
        }
    }

    /// Delete in the popover: removes the tempo change, wait or loop.
    pub fn popover_delete(&self) -> Option<Request> {
        let id = self.picked_mark.as_deref()?;
        match TempoForm::of(&self.tempo_changes, id) {
            Some(form) => Some(form.remove()),
            None => ControlForm::of(&self.control_items, &self.timeline_id, id)
                .map(|form| form.remove()),
        }
    }
}
