//! The words the editor's glue asks of `ui/words.slint`, on the testing backend (no display).

mod common;

use slint::{ComponentHandle, Model as _};
use xhape_app::vj_view::output;
use xhape_ui::editor::{self, Label, MenuState};
use xhape_ui::{EditorWindow, TimelineData, Words};

#[test]
fn every_word_the_menus_use_should_have_its_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    let words = window.global::<Words>();
    let menus = editor::menus(&MenuState {
        timelines: vec![("Main".into(), true)],
        ..MenuState::default()
    });
    let mut keys: Vec<&str> = Vec::new();
    for menu in &menus {
        keys.push(menu.title);
        for row in &menu.rows {
            for row in std::iter::once(row).chain(&row.sub) {
                if let Label::Key(key) = row.label
                    && !key.is_empty()
                {
                    keys.push(key);
                }
            }
        }
    }
    for key in [
        "transport.state.stopped",
        "frameRate.fps2997Drop",
        "output.clock",
        "output.state.fast",
        "setup.unassigned",
        "setup.title",
        "project.untitled",
        "view.lockedPlaying",
        "live.lock.blocked",
        "show.error.ltcEmpty",
        "show.error.ltcOptions",
        "show.error.ltcTooLong",
    ] {
        keys.push(key);
    }
    assert!(keys.len() > 80);
    for key in keys {
        let text = words.invoke_label(key.into());
        assert!(
            !text.is_empty() && text != key,
            "{key} has no text in ui/words.slint"
        );
    }
    assert_eq!(
        words.invoke_label1("output.count".into(), "3".into()),
        "3 outputs"
    );
}

/// The rows of the right-click menus of the clips, lanes, headers and tabs, and the names of the tracks they add.
#[test]
fn every_word_the_context_menus_use_should_have_its_text() {
    use xhape_app::timeline_view::context::{ClipSpot, Spot, Switches, menu};
    use xhape_app::timeline_view::lanes::Kind;
    use xhape_app::timeline_view::rails::Item;
    use xhape_project::{ClipCurve, CurvePoint, EnvCurve};
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    let words = window.global::<Words>();
    let kinds = [
        Kind::Audio,
        Kind::Video,
        Kind::Notes,
        Kind::Midi,
        Kind::Osc,
        Kind::Dmx,
        Kind::Voice,
    ];
    let mut keys: Vec<&str> = vec![
        "track.kind.midi",
        "track.kind.osc",
        "track.kind.dmx",
        "track.kind.operator",
        "track.kind.notes",
        "timeline.default",
        "timeline.lockedPlaying",
    ];
    let mut spots = vec![
        Spot::Empty {
            playhead: 0,
            snap: true,
        },
        Spot::Tracks { playhead: 0 },
    ];
    for of in [ClipCurve::Volume, ClipCurve::Opacity] {
        spots.push(Spot::Point {
            id: "c".into(),
            of,
            index: 0,
            point: CurvePoint {
                at: 0,
                value: 1.0,
                curve: EnvCurve::Linear,
            },
            next: true,
            playhead: Some(1),
        });
    }
    for kind in kinds {
        for muted in [false, true] {
            spots.push(Spot::Item {
                kind,
                track: "t".into(),
                id: "i".into(),
                at: 0,
                switches: Switches {
                    muted,
                    solo: muted,
                    locked: false,
                },
                unity: !muted,
                snap: true,
                clip: Some(ClipSpot {
                    here: Some(1),
                    end: 2,
                    of: if muted {
                        ClipCurve::Volume
                    } else {
                        ClipCurve::Opacity
                    },
                    add: Some((0, 0.0)),
                    curves: vec![ClipCurve::Volume, ClipCurve::Opacity],
                    picture: ClipCurve::Opacity,
                }),
            });
            spots.push(Spot::Header {
                kind,
                track: "t".into(),
                switches: Switches {
                    muted,
                    solo: muted,
                    locked: false,
                },
                collapsed: muted,
                unity: !muted,
                playhead: 0,
                snap: false,
            });
        }
        spots.push(Spot::Lane {
            kind,
            track: "t".into(),
            switches: Switches::default(),
            at: 0,
            playhead: 0,
            snap: true,
        });
    }
    spots.push(Spot::Points);
    for (index, locked) in [(0, false), (1, false), (2, true)] {
        spots.push(Spot::Tab {
            id: "x".into(),
            index,
            count: 3,
            locked,
        });
    }
    for spot in &spots {
        for item in menu(spot, Default::default()) {
            match item {
                Item::Row { key, .. } | Item::Off { key } => keys.push(key),
                Item::Sub { key, rows } => {
                    keys.push(key);
                    keys.extend(rows.into_iter().map(|(key, ..)| key));
                }
                Item::Rule => {}
            }
        }
    }
    for key in keys {
        let text = words.invoke_label(key.into());
        assert!(
            !text.is_empty() && text != key,
            "{key} has no text in ui/words.slint"
        );
    }
}

#[test]
fn the_faceplate_should_show_the_readout_and_the_lamps_of_a_show() {
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    assert_eq!(window.get_glyphs().row_count(), 0, "empty until it is fed");
    let project = xhape_project::Project::new("Show", xhape_core::FrameRate::Fps25);
    let active = project.timelines[0].id.clone();
    common::feed_faceplate(&window, &project, &active);
    assert!(!window.get_timecode().is_empty());
}

/// The rows of the VJ menus and of the right-click menus of the clip grid.
#[test]
fn every_word_the_vj_clip_menus_use_should_have_its_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    let words = window.global::<Words>();
    let state = editor::VjMenuState {
        clip: true,
        can_paste: true,
        ..editor::VjMenuState::default()
    };
    let mut rows: Vec<editor::Row> = editor::vj_menus(&state)
        .into_iter()
        .flat_map(|menu| menu.rows)
        .collect();
    // The other words of the recording row.
    for (recording, hap) in [(true, None), (false, Some(false))] {
        let state = editor::VjMenuState {
            output: output::Menu {
                recording,
                hap,
                ..output::Menu::default()
            },
            ..editor::VjMenuState::default()
        };
        rows.extend(editor::vj_menus(&state).remove(2).rows);
    }
    rows.extend(editor::vj_clip_rows(
        xhape_project::vj::Trigger::Piano,
        2,
        true,
        Some(true),
        true,
        false,
    ));
    rows.extend(editor::vj_slot_rows(true));
    rows.extend(editor::vj_column_rows());
    let mut keys: Vec<&str> = vec!["vj.trigger.short.normal", "vj.trigger.short.piano"];
    keys.push("vj.trigger.short.toggle");
    keys.extend(["vj.playback.short.once", "vj.playback.short.pingPong"]);
    for row in &rows {
        for row in std::iter::once(row).chain(&row.sub) {
            if let Label::Key(key) = row.label
                && !key.is_empty()
            {
                keys.push(key);
            }
        }
    }
    for key in keys {
        let text = words.invoke_label(key.into());
        assert!(
            !text.is_empty() && text != key,
            "{key} has no text in ui/words.slint"
        );
    }
}

/// The Output menu follows what the output reports: what is ticked, the displays it lists and the row that records.
#[test]
fn the_output_menu_should_tick_what_the_output_reports() {
    let state = editor::VjMenuState {
        output: output::Menu {
            disabled: true,
            displays: 2,
            fullscreen: Some(2),
            ..output::Menu::default()
        },
        display_words: vec!["Display 1".into(), "Display 2".into()],
        ..editor::VjMenuState::default()
    };
    let menus = editor::vj_menus(&state);
    let rows = &menus[6].rows;
    assert_eq!(menus[6].title, "vj.menu.output");
    let ticked = |key: &'static str| {
        rows.iter()
            .find(|row| row.label == Label::Key(key))
            .is_some_and(|row| row.checked)
    };
    assert!(ticked("vj.menu.disableOutput"));
    assert!(!ticked("vj.menu.testCard"));
    let fullscreen = rows
        .iter()
        .find(|row| row.label == Label::Key("vj.menu.fullscreen"))
        .unwrap();
    let ticks: Vec<bool> = fullscreen.sub.iter().map(|row| row.checked).collect();

    assert_eq!(ticks, [false, true]);
    assert_eq!(fullscreen.sub[1].run, Some(editor::Run::Fullscreen(2)));
    assert_eq!(fullscreen.sub[1].action, Some("fullscreen2"));
}

#[test]
fn both_editors_offer_the_same_windowed_and_fullscreen_routes() {
    let output = output::Menu {
        displays: 2,
        windowed: Some(2),
        ..Default::default()
    };
    let words = vec!["Display 1".into(), "Display 2".into()];
    let cue = editor::cue_output(&output, &words);
    let menus = editor::vj_menus(&editor::VjMenuState {
        output,
        display_words: words,
        ..Default::default()
    });
    for menu in [&cue, &menus[6]] {
        let rows = |key| {
            &menu
                .rows
                .iter()
                .find(|r| r.label == Label::Key(key))
                .unwrap()
                .sub
        };
        let windowed = rows("vj.menu.windowed");
        assert_eq!(windowed.len(), 2);
        assert!(windowed[1].checked && !windowed[0].checked);
        assert_eq!(windowed[1].run, Some(editor::Run::Windowed(2)));
        assert!(rows("vj.menu.fullscreen").iter().all(|r| !r.checked));
        assert!(
            menu.rows
                .iter()
                .any(|r| r.run == Some(editor::Run::AdvancedOutput))
        );
    }
}

#[test]
fn ltc_dialog_starts_with_the_wav_defaults() {
    use xhape_app::export::LtcOptions;
    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    let panel = window.global::<xhape_ui::LtcExport>();
    panel.set_visible(true);
    let options =
        LtcOptions::from_selection(panel.get_rate(), panel.get_depth(), &panel.get_pre_roll())
            .unwrap();
    let defaults = LtcOptions::default();
    assert_eq!(options.sample_rate, defaults.sample_rate);
    assert_eq!(options.depth, defaults.depth);
    assert_eq!(options.pre_roll_seconds, defaults.pre_roll_seconds);
}

#[test]
fn ltc_confirmation_shows_the_saved_path_until_dismissed() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, WindowEvent, update_timers_and_animations};

    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    let panel = window.global::<xhape_ui::LtcExport>();
    let shown = |label: &str| {
        ElementHandle::find_by_accessible_label(&window, label)
            .next()
            .is_some()
    };
    let path = "/shows/Gira de verano/Señal LTC.wav";
    panel.invoke_open(60);
    panel.set_pre_roll("5".into());
    update_timers_and_animations();
    assert!(shown("Export…"));

    panel.set_saved_path(path.into());
    update_timers_and_animations();
    assert!(panel.get_visible());
    assert!(shown("LTC exported") && shown(path));
    assert!(!shown("Export…"));

    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!panel.get_visible());
    panel.invoke_open(60);
    update_timers_and_animations();
    assert!(shown("Export…") && !shown(path));
    assert_eq!(panel.get_pre_roll(), "5");
}

/// A name typed over a track gives the keyboard back when it is left with a key, changed or not.
#[test]
fn the_shortcuts_work_after_a_name_is_left() {
    use slint::platform::{Key, WindowEvent, update_timers_and_animations};
    use std::{cell::RefCell, rc::Rc};

    i_slint_backend_testing::init_no_event_loop();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    let keys = Rc::new(RefCell::new(String::new()));
    let heard = keys.clone();
    window.on_key(move |text, _, _, _, _| {
        heard.borrow_mut().push_str(&text);
        true
    });
    let press = |text: slint::SharedString| {
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        update_timers_and_animations();
    };
    let data = window.global::<TimelineData>();
    let weak = window.as_weak();
    data.on_rename_done(move || {
        let window = weak.unwrap();
        window.global::<TimelineData>().set_rename_on(false);
    });
    data.set_rename_in(1);
    for leave in [Key::Escape, Key::Return] {
        data.set_rename_on(true);
        update_timers_and_animations();
        press("a".into());
        assert_eq!(*keys.borrow(), "", "the name takes what is typed");
        data.set_rename_text("Song".into());
        press(leave.into());
        assert!(!data.get_rename_on());
        press("z".into());
        assert_eq!(keys.take(), "z");
    }
}

#[test]
fn a_clip_of_only_sound_should_have_no_picture_to_resize_or_take() {
    let rows = |sound| {
        editor::vj_clip_rows(
            xhape_project::vj::Trigger::Normal,
            0,
            false,
            Some(true),
            false,
            sound,
        )
        .len()
    };
    // The rule, the head and the five fits, then the two of the thumbnail and their rule.
    assert_eq!(rows(false) - rows(true), 10);
}
