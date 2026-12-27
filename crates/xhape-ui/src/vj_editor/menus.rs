//! The menus of the grid: what they show for a layer, a group, a deck or a cell, and what each row does.

use super::*;

impl VjEditor {
    /// The rows of the menus, made again when what they read changed.
    pub(super) fn refresh_menus(&self) {
        let menu_state = {
            let state = self.state.borrow();
            let project = state.document.project();
            let vj = &project.vj;
            let output = output::Menu::of(
                &state.output,
                state.record.as_ref().is_some_and(|record| record.recording),
                state.hap,
            );
            let layer = state.selected.as_ref().and_then(|id| {
                let at = vj.layers.iter().position(|layer| &layer.id == id)?;
                Some(self.layer_menu(vj, at))
            });
            VjMenuState {
                can_undo: state.document.can_undo(),
                can_redo: state.document.can_redo(),
                external: vj.clock != ClockSource::Internal,
                crossfader: state.play.crossfader,
                decks: grid::decks(vj)
                    .into_iter()
                    .map(|deck| {
                        (
                            deck.name
                                .text(|n| self.say1("vj.deck.default", &n.to_string())),
                            deck.on,
                        )
                    })
                    .collect(),
                layers: vj.layers.len(),
                clip: state.selection.clip.is_some(),
                locked: self.data().get_locked(),
                can_paste: !state.clipboard.is_empty() && state.selection.target(vj).is_some(),
                templates: state.templates.iter().map(|t| t.name.clone()).collect(),
                layer,
                dock: self
                    .dock
                    .borrow()
                    .state
                    .as_ref()
                    .map(layout::menu)
                    .unwrap_or_default(),
                output,
                display_words: output
                    .display_rows()
                    .map(|n| self.say1("vj.menu.display", &n.to_string()))
                    .collect(),
                map: self.map.borrow().on(),
            }
        };
        let mut state = self.state.borrow_mut();
        if state.menu_state.as_ref() == Some(&menu_state) {
            return;
        }
        state.menus = editor::vj_menus(&menu_state);
        state.menu_state = Some(menu_state);
        let titles = editor::titles(&state.menus, &state.keys, &|key| self.say(key));
        self.window.set_menus(titles);
    }

    pub(super) fn layer_menu(&self, vj: &Vj, at: usize) -> VjLayerMenu {
        let layer = &vj.layers[at];
        VjLayerMenu {
            name: layer
                .name
                .clone()
                .unwrap_or_else(|| self.say1("vj.layer.default", &(at + 1).to_string())),
            at,
            bypass: layer.bypass,
            solo: layer.solo,
            collapsed: layer.collapsed,
            color: layer.color,
            group: self.group_menu(vj, layer.group.as_deref(), None),
            side: match layer.crossfade {
                None => 0,
                Some(Side::A) => 1,
                Some(Side::B) => 2,
            },
            autopilot: match layer.autopilot {
                Autopilot::Off => 0,
                Autopilot::Next => 1,
                Autopilot::Previous => 2,
                Autopilot::Random => 3,
            },
        }
    }

    /// The Group submenu of a layer in the group `inside`, or of the group `moving` itself.
    pub(super) fn group_menu(
        &self,
        vj: &Vj,
        inside: Option<&str>,
        moving: Option<&str>,
    ) -> editor::GroupMenu {
        let name = |at: usize, group: &Group| {
            group
                .name
                .clone()
                .unwrap_or_else(|| self.say1("vj.group.default", &(at + 1).to_string()))
        };
        editor::GroupMenu {
            inside: inside.is_some(),
            wraps: vj.groups.len() < MAX_GROUPS
                && moving.map_or_else(
                    || vj.group_chain(inside).count() < MAX_GROUP_DEPTH,
                    |group| group_wraps(vj, group),
                ),
            targets: vj
                .groups
                .iter()
                .enumerate()
                .map(|(at, group)| {
                    let id = group.id.as_str();
                    let fits = inside != Some(id) && moving.is_none_or(|g| group_fits(vj, g, id));
                    (self.say1("vj.group.moveTo", &name(at, group)), fits)
                })
                .collect(),
        }
    }

    /// The row `index` of the Group submenu, for the layer `layer`.
    pub(super) fn layer_group_row(self: &Rc<Self>, layer: String, index: u8) {
        let op = {
            let state = self.state.borrow();
            let vj = &state.document.project().vj;
            let inside = vj
                .layers
                .iter()
                .find(|l| l.id == layer)
                .and_then(|l| l.group.clone());
            let Some(row) = group_row(vj, inside.as_deref(), index) else {
                return;
            };
            match row {
                GroupRow::New => VjOp::GroupLayers {
                    layers: vec![layer],
                },
                GroupRow::Undo(group) => VjOp::Ungroup { group },
                GroupRow::To(group) => VjOp::LayerGroup {
                    layer,
                    group,
                    to: None,
                },
            }
        };
        self.edit(op);
    }

    /// Opens the menu of a layer header where it was right-clicked.
    pub(super) fn open_layer_menu(self: &Rc<Self>, at: i32) {
        if let Some(collapsed) = self.with_group(at, |group| group.collapsed) {
            let mut state = self.state.borrow_mut();
            // Where the group is among the layers of the one it is in: they are listed bottom first.
            let (top, bottom, menu) = {
                let vj = &state.document.project().vj;
                let Some(id) = self.group_id(at) else { return };
                let parent = vj.group(&id).and_then(|group| group.parent.as_deref());
                let around: Vec<bool> = vj
                    .layers
                    .iter()
                    .filter(|layer| {
                        parent.is_none_or(|p| vj.group_within(layer.group.as_deref(), p))
                    })
                    .map(|layer| vj.group_within(layer.group.as_deref(), &id))
                    .collect();
                (
                    around.last() == Some(&true),
                    around.first() == Some(&true),
                    self.group_menu(vj, parent, Some(&id)),
                )
            };
            state.context = Context::Group(usize::try_from(at).unwrap_or(0));
            self.show_context(
                &mut state,
                editor::vj_group_rows(collapsed, top, bottom, &menu),
            );
            return;
        }
        let Some(id) = self.layer_id(at) else { return };
        let (rows, index) = {
            let state = self.state.borrow();
            let vj = &state.document.project().vj;
            let Some(index) = vj.layers.iter().position(|layer| layer.id == id) else {
                return;
            };
            let menu = self.layer_menu(vj, index);
            (editor::vj_layer_rows(&menu, vj.layers.len()), index)
        };
        // A right click picks the layer the menus act on, as selecting it does.
        let _ = index;
        let mut state = self.state.borrow_mut();
        state.selected = Some(id);
        state.menu_state = None;
        state.context = Context::Layer(usize::try_from(at).unwrap_or(0));
        self.show_context(&mut state, rows);
    }

    pub(super) fn open_deck_menu(self: &Rc<Self>, at: i32) {
        let only = self.state.borrow().document.project().vj.decks.len() < 2;
        let mut state = self.state.borrow_mut();
        state.context = Context::Deck(usize::try_from(at).unwrap_or(0));
        self.show_context(&mut state, editor::vj_deck_rows(only));
    }

    pub(super) fn show_context(&self, state: &mut State, rows: Vec<editor::Row>) {
        let entries = editor::entries(&rows, &state.keys, &|key| self.say(key));
        state.context_rows = vec![Menu { title: "", rows }];
        self.view.borrow().set_menu(entries);
    }

    /// A row of the menu of a layer or a deck was chosen.
    pub(super) fn context_row(self: &Rc<Self>, context: Context, index: u8) {
        match context {
            Context::None => {}
            Context::Presets => self.preset_row(usize::from(index)),
            Context::Gear => self.gear_row(usize::from(index)),
            Context::Group(at) => {
                let row = i32::try_from(at).unwrap_or(0);
                let Some(group) = self.group_id(row) else {
                    return;
                };
                let collapsed = self.with_group(row, |g| g.collapsed).unwrap_or(false);
                match index {
                    0 => self.data().set_renaming_layer(row),
                    1 => self.edit(VjOp::GroupCollapse {
                        group,
                        on: !collapsed,
                    }),
                    2 | 3 => self.edit(VjOp::MoveGroup {
                        group,
                        up: index == 2,
                    }),
                    4 => self.edit(VjOp::Ungroup { group }),
                    _ => {
                        let row = {
                            let state = self.state.borrow();
                            let vj = &state.document.project().vj;
                            let parent = vj.group(&group).and_then(|g| g.parent.as_deref());
                            group_row(vj, parent, index)
                        };
                        match row {
                            Some(GroupRow::New) => self.edit(VjOp::WrapGroup { group }),
                            Some(GroupRow::To(parent)) => {
                                self.edit(VjOp::GroupInto { group, parent });
                            }
                            Some(GroupRow::Undo(_)) | None => {}
                        }
                    }
                }
            }
            Context::Column(at) => {
                let at = i32::try_from(at).unwrap_or(0);
                match index {
                    0 => self.data().set_renaming_column(at),
                    _ => {
                        if let Some(column) = self.column_id(at) {
                            self.edit(VjOp::RemoveColumn { column });
                        }
                    }
                }
            }
            Context::Slot(..) => {
                if index == 0 {
                    self.run(Run::PasteClip);
                }
            }
            Context::Clip(row, column) => {
                let Some(clip) = self.selected_clip() else {
                    return;
                };
                match index {
                    0 => self.run(Run::CutClip),
                    1 => self.run(Run::CopyClip),
                    2 => self.run(Run::PasteClip),
                    3 => self.run(Run::DuplicateClip),
                    4 => {
                        let columns = self.data().get_columns().row_count();
                        let cell = i64::from(row) * columns as i64 + i64::from(column);
                        self.data()
                            .set_renaming_cell(i32::try_from(cell).unwrap_or(-1));
                    }
                    5 => self.run(Run::ClearClip),
                    6 | 7 | 15 => self.edit(VjOp::ClipTrigger {
                        clip: clip.id,
                        trigger: match index {
                            6 => Trigger::Normal,
                            7 => Trigger::Piano,
                            _ => Trigger::Toggle,
                        },
                    }),
                    16 => {
                        let id = clip.id.clone();
                        // The preview may be drawing: its lock is not waited for here.
                        self.background(
                            move |app| app.vj_clip_place(&id),
                            move |editor, place| match place {
                                Ok(at) => editor.edit(VjOp::ClipThumbnail {
                                    clip: clip.id,
                                    at: Some(at),
                                }),
                                Err(err) => log::warn!("no thumbnail was taken: {err}"),
                            },
                        );
                    }
                    17 => self.edit(VjOp::ClipThumbnail {
                        clip: clip.id,
                        at: None,
                    }),
                    12 => self.show_in_media(&clip.id),
                    13 => self.reveal_media(&clip.id),
                    14 => self.edit(VjOp::ClipFit {
                        clip: clip.id,
                        fit: None,
                    }),
                    _ => {
                        let fit = [
                            VideoFit::Fit,
                            VideoFit::Fill,
                            VideoFit::Stretch,
                            VideoFit::None,
                        ]
                        .get(usize::from(index - 8))
                        .copied();
                        if let Some(fit) = fit {
                            self.edit(VjOp::ClipFit {
                                clip: clip.id,
                                fit: Some(fit),
                            });
                        }
                    }
                }
            }
            Context::Deck(at) => {
                let at = i32::try_from(at).unwrap_or(0);
                match index {
                    0 => self.data().set_renaming_deck(at),
                    _ => self.run(Run::RemoveDeckAt(index_of(at))),
                }
            }
            Context::Layer(at) => {
                let row = i32::try_from(at).unwrap_or(0);
                let Some(id) = self.layer_id(row) else { return };
                let layer = self.with_layer(row, |layer| (layer.collapsed, layer.autopilot));
                let Some((collapsed, _)) = layer else { return };
                let position = self
                    .state
                    .borrow()
                    .document
                    .project()
                    .vj
                    .layers
                    .iter()
                    .position(|l| l.id == id);
                match index {
                    0 => self.data().set_renaming_layer(row),
                    1 => self.edit(VjOp::LayerCollapse {
                        layer: id,
                        on: !collapsed,
                    }),
                    2 | 3 => {
                        if let Some(position) = position {
                            let to = if index == 2 {
                                position + 1
                            } else {
                                position.saturating_sub(1)
                            };
                            self.edit(VjOp::MoveLayer { layer: id, to });
                        }
                    }
                    4..=7 => self.edit(VjOp::LayerAutopilot {
                        layer: id,
                        mode: match index {
                            4 => Autopilot::Off,
                            5 => Autopilot::Next,
                            6 => Autopilot::Previous,
                            _ => Autopilot::Random,
                        },
                    }),
                    9..=17 => self.edit(VjOp::LayerColor {
                        layer: id,
                        color: usize::from(index)
                            .checked_sub(10)
                            .and_then(|at| LayerColor::ALL.get(at).copied()),
                    }),
                    8 => self.edit(VjOp::RemoveLayer { layer: id }),
                    _ => self.layer_group_row(id, index),
                }
            }
        }
    }

    /// Opens the menu of the cell at `row` and `column` where it was right-clicked.
    pub(super) fn open_cell_menu(&self, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        // A right click on a clip of the selection keeps the others: the menu acts on all of them.
        let kept = target
            .clip
            .as_ref()
            .is_some_and(|clip| self.state.borrow().selection.contains(&clip.id));
        if !kept {
            self.select(row, column);
        } else if let Some(clip) = &target.clip {
            self.state.borrow_mut().selection.focus(&clip.id);
            self.show_inspector(Tab::Clip, false);
            self.refresh();
        }
        let mut state = self.state.borrow_mut();
        let can_paste = !state.clipboard.is_empty();
        let rows = match &target.clip {
            None => {
                state.context = Context::Slot(row, column);
                editor::vj_slot_rows(can_paste)
            }
            Some(clip) => {
                state.context = Context::Clip(row, column);
                let found = state.document.project().vj.find_clip(&clip.id);
                let thumbnail = found.is_some_and(|(_, found)| found.thumbnail.is_some());
                let (trigger, fit) = found.map_or((Trigger::Normal, 0), |(_, found)| {
                    (
                        found.trigger,
                        match found.fit {
                            None => 0,
                            Some(VideoFit::Fit) => 1,
                            Some(VideoFit::Fill) => 2,
                            Some(VideoFit::Stretch) => 3,
                            Some(VideoFit::None) => 4,
                        },
                    )
                });
                let video =
                    browse::on_disk(state.document.project(), &state.library.offline, &clip.id);
                let sound = found.is_some_and(|(_, found)| {
                    let videos = &state.document.project().videos;
                    videos.iter().any(|v| v.id == found.asset && v.is_sound())
                });
                editor::vj_clip_rows(trigger, fit, can_paste, video, thumbnail, sound)
            }
        };
        self.show_context(&mut state, rows);
    }
}
