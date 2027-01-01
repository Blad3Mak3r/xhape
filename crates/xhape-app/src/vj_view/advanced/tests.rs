use xhape_project::mapping::{Point, Size, VideoScreen, apply_mapping_transform};

use super::*;

fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn screens() -> Vec<VideoScreen> {
    vec![
        serde_json::from_value(serde_json::json!({
            "id": "main", "name": "Screen 1", "enabled": true,
            "slices": [{
                "id": "a", "name": "Slice 1",
                "input": { "x": 0.0, "y": 0.0, "width": 0.5, "height": 0.5 },
                "corners": [{"x":0.0,"y":0.0},{"x":0.5,"y":0.0},{"x":0.5,"y":0.5},{"x":0.0,"y":0.5}],
            }],
            "masks": [{ "id": "m", "name": "Mask 1", "points": [
                {"x":0.6,"y":0.6},{"x":0.9,"y":0.6},{"x":0.9,"y":0.9},{"x":0.6,"y":0.9}] }],
        }))
        .unwrap(),
        serde_json::from_value(serde_json::json!({
            "id": "s2", "name": "Screen 2", "enabled": false,
        }))
        .unwrap(),
    ]
}

const SIZE: Size = Size {
    width: 1920.0,
    height: 1080.0,
};
const VIEW: (f32, f32) = (800.0, 450.0);

#[test]
fn a_drag_in_the_input_stage_moves_the_slice_and_the_release_asks_the_backend_once() {
    let mut ao = Advanced::default();
    let screens = screens();
    // The press picks the slice and begins a drag; nothing is asked yet.
    assert!(ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false));
    assert_eq!(ao.selection.surfaces, [Surface::slice("a")]);
    assert!(ao.dragging());
    // A move of under three pixels is still a click.
    assert!(!ao.drag(&screens, SIZE, pt(0.2505, 0.25), false));
    assert!(ao.drag(&screens, SIZE, pt(0.35, 0.30), false));
    let canvas = ao.canvas(&screens, SIZE).unwrap();
    let block = &canvas.blocks[0];
    assert!((block.rect.x - 0.1).abs() < 1e-4, "{:?}", block.rect);
    let commit = ao.release(SIZE, pt(0.35, 0.30), false).expect("a drag");
    assert_eq!(commit.screen, "main");
    // The same transform, applied, gives what the preview showed.
    let mut moved = screens[0].clone();
    apply_mapping_transform(&mut moved, &commit.transform).unwrap();
    assert!((moved.slices[0].input.x - 0.1).abs() < 1e-4);
    assert!(!ao.dragging());
    assert!(ao.canvas(&screens, SIZE).unwrap().blocks[0].rect.x < 1e-6);
}

#[test]
fn a_click_without_a_drag_only_picks() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    assert!(ao.release(SIZE, pt(0.25, 0.25), false).is_none());
    assert_eq!(ao.selection.surfaces.len(), 1);
    // A click on the empty picture lets go.
    assert!(ao.press(&screens, SIZE, pt(0.9, 0.9), VIEW, false));
    assert!(ao.selection.surfaces.is_empty());
    assert!(!ao.dragging());
}

#[test]
fn shift_adds_and_removes_without_a_drag() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.set_stage(Stage::Output);
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    ao.release(SIZE, pt(0.25, 0.25), false);
    assert!(ao.press(&screens, SIZE, pt(0.75, 0.75), VIEW, true));
    assert!(!ao.dragging());
    assert_eq!(ao.selection.surfaces.len(), 2);
    ao.press(&screens, SIZE, pt(0.75, 0.75), VIEW, true);
    assert_eq!(ao.selection.surfaces, [Surface::slice("a")]);
}

#[test]
fn a_corner_of_a_slice_drags_alone_and_the_scale_handle_keeps_the_opposite_corner() {
    let mut ao = Advanced::default();
    ao.tools.linked = false;
    let screens = screens();
    ao.set_stage(Stage::Output);
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    ao.release(SIZE, pt(0.25, 0.25), false);
    // The corner at the bottom right.
    ao.press(&screens, SIZE, pt(0.5, 0.5 - 2.0 / 450.0), VIEW, false);
    assert_eq!(ao.selection.points, [2]);
    assert!(ao.drag(&screens, SIZE, pt(0.7, 0.6), false));
    let commit = ao.release(SIZE, pt(0.7, 0.6), false).unwrap();
    let mut moved = screens[0].clone();
    apply_mapping_transform(&mut moved, &commit.transform).unwrap();
    let c = moved.slices[0].corners;
    assert!(
        c[2].x > 0.6 && c[0].x < 1e-4 && c[1].x - 0.5 < 1e-4,
        "{c:?}"
    );
}

#[test]
fn a_mesh_is_picked_by_its_points_and_loses_those_it_no_longer_has() {
    let mut ao = Advanced::default();
    let mut screens = screens();
    screens[0].slices[0].mesh = Some(xhape_project::mapping::Mesh::flat(
        2,
        2,
        screens[0].slices[0].corners,
    ));
    ao.set_stage(Stage::Output);
    ao.press(&screens, SIZE, pt(0.2, 0.2), VIEW, false);
    ao.release(SIZE, pt(0.2, 0.2), false);
    let canvas = ao.canvas(&screens, SIZE).unwrap();
    let shape = canvas.shapes.iter().find(|s| s.selected).unwrap();
    assert_eq!((shape.points.len(), shape.lines.len()), (9, 2));
    let middle = shape.points[4];
    ao.press(&screens, SIZE, middle, VIEW, false);
    ao.release(SIZE, middle, false);
    assert_eq!(ao.selection.points, [4]);
    ao.normalize(&screens);
    assert_eq!(ao.selection.points, [4]);
    screens[0].slices[0].mesh = None;
    ao.normalize(&screens);
    assert!(ao.selection.points.is_empty());
}

#[test]
fn a_linked_corner_takes_the_corners_on_its_edges_along() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.set_stage(Stage::Output);
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    ao.release(SIZE, pt(0.25, 0.25), false);
    ao.press(&screens, SIZE, pt(0.5, 0.5 - 2.0 / 450.0), VIEW, false);
    assert!(ao.drag(&screens, SIZE, pt(0.7, 0.6), false));
    let commit = ao.release(SIZE, pt(0.7, 0.6), false).unwrap();
    let mut moved = screens[0].clone();
    apply_mapping_transform(&mut moved, &commit.transform).unwrap();
    let c = moved.slices[0].corners;
    assert!(
        (c[1].x - c[2].x).abs() < 1e-4 && (c[3].y - c[2].y).abs() < 1e-4,
        "{c:?}"
    );
}

#[test]
fn rotate_turns_the_whole_slice_from_a_corner_and_the_box_turns_with_it() {
    let mut ao = Advanced::default();
    let mut screens = screens();
    ao.set_stage(Stage::Output);
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    ao.release(SIZE, pt(0.25, 0.25), false);
    // A corner picked in Move is no longer picked alone in Rotate.
    ao.press(&screens, SIZE, pt(0.5, 0.5), VIEW, false);
    ao.release(SIZE, pt(0.5, 0.5), false);
    assert_eq!(ao.selection.points, [2]);
    ao.set_mode(Mode::Rotate);
    assert!(ao.selection.points.is_empty());
    let commit = {
        ao.press(&screens, SIZE, pt(0.5, 0.5), VIEW, false);
        assert!(ao.drag(&screens, SIZE, pt(0.4, 0.6), false));
        ao.release(SIZE, pt(0.4, 0.6), false).unwrap()
    };
    apply_mapping_transform(&mut screens[0], &commit.transform).unwrap();
    let corners = screens[0].slices[0].corners;
    let turn = xhape_project::mapping::turn_of(&corners, 1920.0 / 1080.0);
    assert!(turn > 0.1, "a turned rectangle: {corners:?}");
    ao.set_mode(Mode::Scale);
    let frame = ao.canvas(&screens, SIZE).unwrap().frame.unwrap();
    for (a, b) in frame.iter().zip(corners) {
        assert!((a.x - b.x).hypot(a.y - b.y) < 1e-4, "{frame:?} {corners:?}");
    }
}

#[test]
fn escape_puts_a_drag_back_and_then_lets_go_of_the_selection() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    ao.drag(&screens, SIZE, pt(0.4, 0.4), false);
    assert!(ao.escape());
    assert!(!ao.dragging());
    assert_eq!(ao.selection.surfaces.len(), 1);
    assert!(ao.canvas(&screens, SIZE).unwrap().blocks[0].rect.x < 1e-6);
    assert!(ao.escape());
    assert!(ao.selection.surfaces.is_empty());
    assert!(!ao.escape());
}

#[test]
fn the_stages_keep_what_belongs_to_them() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.set_stage(Stage::Output);
    ao.select("main", Some(Surface::mask("m")), false);
    ao.set_mode(Mode::Rotate);
    assert_eq!(ao.mode, Mode::Rotate);
    ao.set_stage(Stage::Input);
    assert_eq!(ao.mode, Mode::Rotate, "the input stage rotates too");
    assert!(ao.selection.surfaces.is_empty(), "a mask is not in it");
    // Picking a mask in the tree goes to the stage that has it.
    ao.select("main", Some(Surface::mask("m")), false);
    assert_eq!(ao.stage, Stage::Output);
    ao.normalize(&screens);
    assert_eq!(ao.selection.surfaces.len(), 1);
}

#[test]
fn what_is_gone_is_let_go_and_a_screen_that_is_gone_falls_back_to_the_first() {
    let mut ao = Advanced::default();
    let mut screens = screens();
    ao.select("main", Some(Surface::slice("a")), false);
    screens[0].slices.clear();
    ao.normalize(&screens);
    assert!(ao.selection.surfaces.is_empty());
    ao.select("s2", None, false);
    screens.truncate(1);
    ao.normalize(&screens);
    assert_eq!(ao.screen, "main");
}

#[test]
fn the_tree_lists_each_screen_with_its_shapes_and_the_adds_of_the_current_one() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.select("main", Some(Surface::slice("a")), false);
    let tree = ao.tree(&screens, None);
    let kinds: Vec<RowKind> = tree.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RowKind::Screen,
            RowKind::Slice,
            RowKind::Mask,
            RowKind::Adds,
            RowKind::Screen
        ]
    );
    assert!(tree[1].selected && !tree[0].selected && !tree[2].selected);
    assert!(tree[4].hidden, "a screen that does not output is struck");
    // The eye of a slice flips its hiding.
    assert!(matches!(
        Advanced::hide(&tree[1]),
        Some(Request::Mapping { .. })
    ));
    assert!(Advanced::hide(&tree[0]).is_none());
}

#[test]
fn what_an_edit_added_is_picked() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.after(&After::Last(Added::Mask), &screens);
    assert_eq!(ao.selection.surfaces, [Surface::mask("m")]);
    assert_eq!(ao.stage, Stage::Output);
    ao.after(&After::Last(Added::Screen), &screens);
    assert_eq!(ao.screen, "s2");
    assert!(ao.selection.surfaces.is_empty());
}

#[test]
fn the_guides_of_a_snap_are_drawn_only_when_the_tool_is_on() {
    let mut ao = Advanced::default();
    let screens = screens();
    ao.tools.snap = true;
    ao.tools.grid = true;
    ao.press(&screens, SIZE, pt(0.25, 0.25), VIEW, false);
    // Near the grid line at 200 px, which is 0.104 of the width.
    ao.drag(&screens, SIZE, pt(0.25 + 0.103, 0.25), false);
    let on = ao.canvas(&screens, SIZE).unwrap();
    assert!(on.grid.is_some());
    assert!(!on.guides.is_empty() || !on.segments.is_empty());
    ao.tools.guides = false;
    let off = ao.canvas(&screens, SIZE).unwrap();
    assert!(off.guides.is_empty() && off.segments.is_empty());
}

#[test]
fn a_shape_is_chosen_and_its_points_are_dragged_on_the_picture() {
    let mut ao = Advanced::default();
    let mut screens = screens();
    ao.select("main", Some(Surface::slice("a")), false);
    let size = Size {
        width: 1920.0,
        height: 1080.0,
    };
    let edit = |ao: &mut Advanced,
                screens: &mut [VideoScreen],
                label: &str,
                ask: &dyn Fn(&Row) -> Outcome| {
        let list = screens.to_vec();
        let ctx = Context {
            screen: &list[0],
            overlaps: false,
            status: None,
            picture: size,
            display: size,
            images: Vec::new(),
            screens: &list,
            fixtures: &[],
            library: &[],
            vj: None,
        };
        let rows = ao.rows(&ctx);
        let row = rows
            .iter()
            .find(|row| matches!(row.label, Word::Key(key) if key == label))
            .unwrap_or_else(|| panic!("no row {label}"));
        let Outcome::Edit(Request::Mapping { op, .. }, after) = ask(row) else {
            panic!("{label} asked nothing")
        };
        xhape_project::mapping::apply(&mut screens[0].slices, op, String::new).unwrap();
        ao.after(&after, screens);
    };
    edit(&mut ao, &mut screens, "setup.video.maskShape", &|row| {
        let Body::Select { options, .. } = &row.body else {
            panic!("not a list")
        };
        let triangle = options
            .iter()
            .position(|o| *o == Word::Key("setup.video.shape.triangle"));
        row.picked(triangle.unwrap())
    });
    assert_eq!(screens[0].slices[0].output_points().len(), 3);
    // The point is taken where it is on the picture and the rest stays.
    let aspect = size.width / size.height;
    let before = screens[0].slices[0].input_points(aspect);
    let view = (960.0, 540.0);
    assert!(ao.press(&screens, size, before[2], view, false));
    assert_eq!(ao.selection.points, [2]);
    let to = Point {
        x: before[2].x + 0.1,
        y: before[2].y - 0.05,
    };
    assert!(ao.drag(&screens, size, to, false));
    let canvas = ao.canvas(&screens, size).unwrap();
    let near = |a: Point, b: Point| (a.x - b.x).hypot(a.y - b.y) < 1e-3;
    assert!(
        canvas.grips.iter().any(|g| near(g.at, to)),
        "the draft shows it"
    );
    let commit = ao.release(size, to, false).unwrap();
    xhape_project::mapping::apply_mapping_transform(&mut screens[0], &commit.transform).unwrap();
    let after = screens[0].slices[0].input_points(aspect);
    assert!(near(after[2], to) && near(after[0], before[0]) && near(after[1], before[1]));
    // The switch is of the point that is picked.
    ao.normalize(&screens);
    edit(&mut ao, &mut screens, "setup.video.curvedPoints", &|row| {
        row.flipped(true)
    });
    let shape = screens[0].slices[0].shape.as_ref().unwrap();
    assert_eq!(
        shape.points.iter().map(|p| p.curved).collect::<Vec<_>>(),
        [false, false, true]
    );
}

/// Makes the edit `outcome` asks for and picks what it says, as the window does.
fn edit_points(ao: &mut Advanced, screens: &mut [VideoScreen], outcome: Outcome) {
    let Outcome::Edit(request, after) = outcome else {
        panic!("asked nothing")
    };
    match request {
        Request::Mapping { op, .. } => {
            xhape_project::mapping::apply(&mut screens[0].slices, op, String::new).unwrap();
        }
        Request::Mask { op, .. } => {
            xhape_project::mapping::edit_masks(&mut screens[0].masks, op, String::new).unwrap();
        }
        _ => panic!("another request"),
    }
    ao.after(&after, screens);
}

fn pointer(at: Point) -> Pointer {
    Pointer { at, viewport: VIEW }
}

#[test]
fn a_double_click_on_a_line_adds_a_point_there_and_delete_takes_it_away() {
    for stage in [Stage::Input, Stage::Output] {
        let mut ao = Advanced::default();
        let mut screens = screens();
        ao.set_stage(stage);
        // Just outside the top side, where a press picks nothing.
        let asked = ao.double_click(&screens, SIZE, SIZE, pointer(pt(0.1, -0.005)));
        edit_points(&mut ao, &mut screens, asked);
        assert_eq!(ao.selection.single(), Some(&Surface::slice("a")));
        assert_eq!(ao.selection.points, [1]);
        let points = screens[0].slices[0].output_points();
        assert_eq!(points.len(), 5);
        assert!((points[1].x - 0.1).abs() < 1e-4 && points[1].y.abs() < 1e-4);
        // Away from the lines, and on a point, there is nothing to add.
        for at in [pt(0.25, 0.25), points[1]] {
            let asked = ao.double_click(&screens, SIZE, SIZE, pointer(at));
            assert_eq!(asked, Outcome::Nothing);
        }
        let asked = ao.delete_points(&screens, SIZE);
        edit_points(&mut ao, &mut screens, asked);
        assert_eq!(screens[0].slices[0].output_points().len(), 4);
        // Nothing is picked now, and three points are the least.
        assert_eq!(ao.delete_points(&screens, SIZE), Outcome::Nothing);
        ao.selection.points = vec![0, 1];
        assert_eq!(ao.delete_points(&screens, SIZE), Outcome::Nothing);
    }
}

#[test]
fn a_right_click_offers_what_a_point_or_a_line_can_do() {
    let mut ao = Advanced::default();
    let mut screens = screens();
    ao.set_stage(Stage::Output);
    assert!(
        ao.menu(&screens, SIZE, SIZE, pointer(pt(0.25, 0.25)))
            .is_empty()
    );
    let words = |keys: &[(Key, Outcome)]| -> Vec<Word> {
        keys.iter().map(|(key, _)| key.text.clone()).collect()
    };
    // A side of the mask, then one of its points.
    let mut keys = ao.menu(&screens, SIZE, SIZE, pointer(pt(0.9, 0.7)));
    assert_eq!(words(&keys), [Word::Key("setup.video.addPointHere")]);
    edit_points(&mut ao, &mut screens, keys.remove(0).1);
    assert_eq!(screens[0].masks[0].points.len(), 5);
    assert!((screens[0].masks[0].points[2].y - 0.7).abs() < 1e-4);
    let mut keys = ao.menu(&screens, SIZE, SIZE, pointer(pt(0.9, 0.7)));
    assert_eq!(words(&keys), [Word::Key("setup.video.removePoint")]);
    edit_points(&mut ao, &mut screens, keys.remove(0).1);
    assert_eq!(screens[0].masks[0].points.len(), 4);
    // Two corners of the slice: both curve, and both cannot go.
    ao.select("main", Some(Surface::slice("a")), false);
    ao.selection.points = vec![1, 2];
    let mut keys = ao.menu(&screens, SIZE, SIZE, pointer(pt(0.5, 0.5)));
    assert_eq!(
        words(&keys),
        [
            Word::Key("setup.video.curvedPoints"),
            Word::Key("envelope.removePoints")
        ]
    );
    assert!(keys[1].0.disabled && !keys[0].0.on);
    edit_points(&mut ao, &mut screens, keys.remove(0).1);
    let shape = screens[0].slices[0].shape.as_ref().unwrap();
    let curved: Vec<bool> = shape.points.iter().map(|p| p.curved).collect();
    assert_eq!(curved, [false, true, true, false]);
}
