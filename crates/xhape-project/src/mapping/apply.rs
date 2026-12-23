//! Editing the slices of a screen.

use serde::Deserialize;

use super::*;
use crate::{ProjectError, Result};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MappingOp {
    /// A new slice of the whole composition on the whole screen, named "Slice n".
    Add,
    Remove {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    SetInput {
        id: String,
        input: Rect,
        /// The turn in degrees; left as it is when absent.
        #[serde(default)]
        rotation: Option<f32>,
    },
    SetCorners {
        id: String,
        corners: [Point; 4],
    },
    /// Moves the points of the slice on the output: its mesh's, or its corners.
    SetOutputPoints {
        id: String,
        points: Vec<Point>,
    },
    /// Bends the slice by a mesh of this many cells, the surface staying where it is; one cell of straight lines
    /// is the four corners alone, without a mesh.
    SetMesh {
        id: String,
        columns: u8,
        rows: u8,
    },
    /// Runs curves through the points of the mesh, or straight lines.
    SetMeshSmooth {
        id: String,
        smooth: bool,
    },
    /// Sets one side of the rectangle to a typed number of pixels of a picture of `size`.
    SetInputValue {
        id: String,
        field: RectField,
        text: String,
        size: Size,
    },
    /// Turns the slice's part of the composition to a typed number of degrees.
    SetInputRotation {
        id: String,
        text: String,
    },
    /// Turns the slice on a screen of `size` about its middle until its top side is at a typed number of degrees.
    SetOutputRotation {
        id: String,
        text: String,
        size: Size,
    },
    /// Sets one coordinate of a corner to a typed number of pixels of a screen of `size`.
    SetCornerValue {
        id: String,
        corner: usize,
        axis: Axis,
        text: String,
        size: Size,
    },
    /// Sets one side of the soft edge to a typed percentage of the slice, or its curve.
    SetSoftEdge {
        id: String,
        field: EdgeField,
        text: String,
    },
    /// Puts the slice's corners back on the corners of its rectangle, as the screen's, and flattens its mesh.
    ResetCorners {
        id: String,
    },
    SetHidden {
        id: String,
        hidden: bool,
    },
    /// Replaces the slice's test card settings; the sides are kept to the cabinet range.
    SetTestCard {
        id: String,
        card: TestCard,
    },
    /// Gives every slice of the screen this slice's test card settings, each keeping its own
    /// colour and whether it shows the card.
    CopyTestCard {
        id: String,
    },
    /// Sends the slice's part of the picture to LEDs over DMX, or no longer; the numbers are kept in range.
    SetPixels {
        id: String,
        pixels: Option<PixelMap>,
    },
    /// Chooses the picture the slice cuts: the composition, or one layer or group.
    SetSource {
        id: String,
        source: SliceSource,
    },
    /// Takes every slice away: the output shows the whole picture again.
    Clear,
}

/// A picture's or a screen's size in pixels, to turn typed pixels into fractions.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RectField {
    X,
    Y,
    Width,
    Height,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Axis {
    X,
    Y,
}

/// A typed number of pixels as a fraction of `of` pixels.
fn fraction(text: &str, of: f32) -> Result<f32> {
    let pixels = text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| ProjectError::Invalid("not a number of pixels".into()))?;
    if !(of.is_finite() && of >= 1.0) {
        return Err(ProjectError::Invalid("no size to measure pixels in".into()));
    }
    Ok(pixels / of)
}

/// A typed number of degrees.
fn degrees(text: &str) -> Result<f32> {
    text.trim()
        .trim_end_matches('°')
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(whole_turns_off)
        .ok_or_else(|| ProjectError::Invalid("not a number of degrees".into()))
}

/// The same turn from -180 to 180 degrees.
fn whole_turns_off(degrees: f32) -> f32 {
    if (-180.0..=180.0).contains(&degrees) {
        degrees
    } else {
        (degrees + 180.0).rem_euclid(360.0) - 180.0
    }
}

/// Applies `op` to `slices`; `new_id` names a new slice. The caller validates the result.
pub fn apply(
    slices: &mut Vec<Slice>,
    op: MappingOp,
    new_id: impl FnOnce() -> String,
) -> Result<()> {
    let find = |slices: &mut Vec<Slice>, id: &str| -> Result<usize> {
        slices
            .iter()
            .position(|slice| slice.id == id)
            .ok_or_else(|| ProjectError::Invalid(format!("no slice {id}")))
    };
    match op {
        MappingOp::Add => {
            let number = (1..)
                .find(|n| !slices.iter().any(|s| s.name == format!("Slice {n}")))
                .unwrap_or(1);
            slices.push(Slice {
                id: new_id(),
                name: format!("Slice {number}"),
                input: Rect::FULL,
                rotation: 0.0,
                corners: FULL_CORNERS,
                mesh: None,
                pixels: None,
                hidden: false,
                soft_edge: SoftEdge::default(),
                test_card: TestCard::default(),
                source: SliceSource::default(),
            });
        }
        MappingOp::SetSource { id, source } => {
            let at = find(slices, &id)?;
            slices[at].source = source;
        }
        MappingOp::Remove { id } => {
            let at = find(slices, &id)?;
            slices.remove(at);
        }
        MappingOp::Rename { id, name } => {
            let at = find(slices, &id)?;
            slices[at].name = name.trim().to_owned();
        }
        MappingOp::SetInput {
            id,
            input,
            rotation,
        } => {
            let at = find(slices, &id)?;
            if let Some(rotation) = rotation {
                slices[at].rotation = whole_turns_off(finite_or(rotation, 0.0));
            }
            slices[at].input = clamp_rect(input);
        }
        MappingOp::SetCorners { id, corners } => {
            let at = find(slices, &id)?;
            slices[at].set_corners(corners.map(within_reach));
        }
        MappingOp::SetOutputPoints { id, points } => {
            let at = find(slices, &id)?;
            let points: Vec<_> = points.into_iter().map(within_reach).collect();
            slices[at].set_output_points(&points)?;
        }
        MappingOp::SetMesh { id, columns, rows } => {
            let at = find(slices, &id)?;
            let slice = &mut slices[at];
            slice.mesh = (columns > 1 || rows > 1).then(|| {
                let mut mesh = match &slice.mesh {
                    Some(mesh) => mesh.resampled(columns, rows),
                    None => Mesh::flat(columns, rows, slice.corners),
                };
                // A curve may bulge past the points it runs through.
                mesh.points = mesh.points.into_iter().map(within_reach).collect();
                mesh
            });
        }
        MappingOp::SetMeshSmooth { id, smooth } => {
            let at = find(slices, &id)?;
            if let Some(mesh) = &mut slices[at].mesh {
                mesh.smooth = smooth;
            }
        }
        MappingOp::SetInputValue {
            id,
            field,
            text,
            size,
        } => {
            let at = find(slices, &id)?;
            let mut r = slices[at].input;
            let (start, end) = (*REACH.start(), *REACH.end());
            // A side that would run too far off the picture is shortened, and a position moves the
            // rectangle without changing its size.
            match field {
                RectField::X => r.x = fraction(&text, size.width)?.clamp(start, end - r.width),
                RectField::Y => r.y = fraction(&text, size.height)?.clamp(start, end - r.height),
                RectField::Width => {
                    r.width = fraction(&text, size.width)?.clamp(MIN_SIDE, end - r.x)
                }
                RectField::Height => {
                    r.height = fraction(&text, size.height)?.clamp(MIN_SIDE, end - r.y)
                }
            }
            slices[at].input = clamp_rect(r);
        }
        MappingOp::SetInputRotation { id, text } => {
            let at = find(slices, &id)?;
            slices[at].rotation = degrees(&text)?;
        }
        MappingOp::SetOutputRotation { id, text, size } => {
            let at = find(slices, &id)?;
            // A screen without a size has no aspect to turn in.
            fraction("0", size.width.min(size.height))?;
            let slice = &mut slices[at];
            let turn = degrees(&text)? - tilt_of(&slice.corners, size.width / size.height);
            let points = turned_points(slice.output_points(), turn, size);
            if !points
                .iter()
                .all(|p| REACH.contains(&p.x) && REACH.contains(&p.y))
            {
                return Err(ProjectError::Invalid(
                    "the slice would be too far off the screen".into(),
                ));
            }
            slice.set_output_points(&points)?;
        }
        MappingOp::SetCornerValue {
            id,
            corner,
            axis,
            text,
            size,
        } => {
            let at = find(slices, &id)?;
            let mut corners = slices[at].corners;
            let point = corners
                .get_mut(corner)
                .ok_or_else(|| ProjectError::Invalid(format!("no corner {corner}")))?;
            match axis {
                Axis::X => {
                    point.x = fraction(&text, size.width)?.clamp(*REACH.start(), *REACH.end())
                }
                Axis::Y => {
                    point.y = fraction(&text, size.height)?.clamp(*REACH.start(), *REACH.end())
                }
            }
            slices[at].set_corners(corners);
        }
        MappingOp::SetSoftEdge { id, field, text } => {
            let at = find(slices, &id)?;
            let value = text
                .trim()
                .trim_end_matches('%')
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| ProjectError::Invalid("not a number".into()))?;
            let percent = |v: f32| (v / 100.0).clamp(0.0, 1.0);
            let edge = &mut slices[at].soft_edge;
            match field {
                EdgeField::Left => edge.left = percent(value),
                EdgeField::Right => edge.right = percent(value),
                EdgeField::Top => edge.top = percent(value),
                EdgeField::Bottom => edge.bottom = percent(value),
                EdgeField::Gamma => edge.gamma = value.clamp(*GAMMA.start(), *GAMMA.end()),
            }
        }
        MappingOp::ResetCorners { id } => {
            let at = find(slices, &id)?;
            let Rect {
                x,
                y,
                width,
                height,
            } = slices[at].input;
            let slice = &mut slices[at];
            slice.corners = [
                Point { x, y },
                Point { x: x + width, y },
                Point {
                    x: x + width,
                    y: y + height,
                },
                Point { x, y: y + height },
            ];
            if let Some(mesh) = &mut slice.mesh {
                mesh.points = Mesh::flat(mesh.columns, mesh.rows, slice.corners).points;
            }
        }
        MappingOp::SetHidden { id, hidden } => {
            let at = find(slices, &id)?;
            slices[at].hidden = hidden;
        }
        MappingOp::SetTestCard { id, mut card } => {
            let at = find(slices, &id)?;
            let (low, high) = (*CABINET_SIDES.start(), *CABINET_SIDES.end());
            card.cabinet_width = card.cabinet_width.clamp(low, high);
            card.cabinet_height = card.cabinet_height.clamp(low, high);
            card.guide_width = card.guide_width.clamp(1, 12);
            card.label_y = card.label_y.min(100);
            card.logo_size = card.logo_size.clamp(*LOGO_SIZES.start(), *LOGO_SIZES.end());
            card.validate()?;
            slices[at].test_card = card;
        }
        MappingOp::SetPixels { id, mut pixels } => {
            let at = find(slices, &id)?;
            if let Some(pixels) = &mut pixels {
                pixels.tidy();
            }
            slices[at].pixels = pixels;
        }
        MappingOp::CopyTestCard { id } => {
            let at = find(slices, &id)?;
            let from = slices[at].test_card.clone();
            // Every setting but the colour and whether the slice shows it on its own.
            for slice in slices.iter_mut() {
                slice.test_card = TestCard {
                    base: std::mem::take(&mut slice.test_card.base),
                    show: slice.test_card.show,
                    ..from.clone()
                };
            }
        }
        MappingOp::Clear => slices.clear(),
    }
    Ok(())
}

fn within_reach(p: Point) -> Point {
    Point {
        x: p.x.clamp(*REACH.start(), *REACH.end()),
        y: p.y.clamp(*REACH.start(), *REACH.end()),
    }
}

/// Keeps a rectangle within [`REACH`] and at least [`MIN_SIDE`] on each side.
fn clamp_rect(rect: Rect) -> Rect {
    let (start, end) = (*REACH.start(), *REACH.end());
    let width = finite_or(rect.width, 1.0).clamp(MIN_SIDE, end - start);
    let height = finite_or(rect.height, 1.0).clamp(MIN_SIDE, end - start);
    Rect {
        x: finite_or(rect.x, 0.0).clamp(start, end - width),
        y: finite_or(rect.y, 0.0).clamp(start, end - height),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_should_show_the_whole_picture_on_the_whole_screen() {
        let slices = added();
        assert_eq!(slices[0].name, "Slice 1");
        assert_eq!(
            (slices[0].input, slices[0].corners),
            (Rect::FULL, FULL_CORNERS)
        );
        let mut more = slices.clone();
        apply(&mut more, MappingOp::Add, || "s2".into()).unwrap();
        assert_eq!(more[1].name, "Slice 2");
        assert!(validate(&more).is_ok());
    }

    #[test]
    fn set_input_should_let_the_rectangle_hang_off_the_picture_within_reach() {
        let mut slices = added();
        let input = Rect {
            x: 1.8,
            y: -0.2,
            width: 0.5,
            height: 0.0,
        };
        apply(
            &mut slices,
            MappingOp::SetInput {
                id: "s1".into(),
                input,
                rotation: None,
            },
            String::new,
        )
        .unwrap();
        let r = slices[0].input;
        assert_eq!((r.x, r.y, r.width, r.height), (1.5, -0.2, 0.5, MIN_SIDE));
        assert!(validate(&slices).is_ok());
    }

    #[test]
    fn a_mesh_should_keep_its_outer_points_on_the_corners() {
        let mut slices = added();
        let mut go = |op| {
            apply(&mut slices, op, String::new).unwrap();
            validate(&slices).unwrap();
            slices[0].clone()
        };
        let id = || "s1".to_owned();
        let cells = |columns, rows| MappingOp::SetMesh {
            id: id(),
            columns,
            rows,
        };
        assert_eq!(go(cells(3, 2)).output_points().len(), 12);
        // A corner typed or placed moves the mesh's point, and a mesh's outer point moves the corner.
        let mut corners = FULL_CORNERS;
        corners[2] = Point { x: 0.9, y: 0.8 };
        let set = go(MappingOp::SetCorners { id: id(), corners });
        assert_eq!(set.output_points()[11], corners[2]);
        let mut points = set.output_points().to_vec();
        points[0] = Point { x: 0.1, y: -5.0 };
        let moved = go(MappingOp::SetOutputPoints { id: id(), points });
        assert_eq!(moved.corners[0], Point { x: 0.1, y: -1.0 });
        let flat = go(MappingOp::ResetCorners { id: id() });
        assert_eq!(flat.corners, FULL_CORNERS);
        let middle = flat.output_points()[5];
        assert!((middle.x - 1.0 / 3.0).abs() < 1e-5 && (middle.y - 0.5).abs() < 1e-5);
        // One cell is the corners alone, and is not written.
        let plain = go(cells(1, 1));
        assert!(serde_json::to_value(&plain).unwrap().get("mesh").is_none());
        let wrong = MappingOp::SetOutputPoints {
            id: id(),
            points: vec![Point { x: 0.0, y: 0.0 }],
        };
        assert!(apply(&mut slices, wrong, String::new).is_err());
    }

    #[test]
    fn pixels_should_be_kept_in_range_and_refused_when_there_are_too_many() {
        let mut slices = added();
        let mut go = |pixels| {
            let op = MappingOp::SetPixels {
                id: "s1".into(),
                pixels,
            };
            apply(&mut slices, op, String::new).unwrap();
            (validate(&slices).is_ok(), slices[0].pixels.clone())
        };
        let (ok, set) = go(Some(PixelMap {
            shape: PixelShape {
                columns: 0,
                ..PixelShape::default()
            },
            channel: 600,
            host: " node ".into(),
            level: 3.0,
            ..PixelMap::default()
        }));
        let set = set.unwrap();
        assert!(ok);
        assert_eq!((set.shape.columns, set.channel, set.level), (1, 510, 1.0));
        assert_eq!(set.host, "node");
        let many = PixelMap {
            shape: PixelShape {
                columns: 512,
                rows: 512,
                ..PixelShape::default()
            },
            ..PixelMap::default()
        };
        assert!(!go(Some(many)).0);
        assert_eq!(go(None), (true, None));
    }

    #[test]
    fn a_mesh_with_missing_points_should_be_refused() {
        let mut slices = added();
        let mut mesh = Mesh::flat(2, 2, FULL_CORNERS);
        mesh.points.pop();
        slices[0].mesh = Some(mesh);
        assert!(validate(&slices).is_err());
    }

    #[test]
    fn reset_corners_should_put_the_slice_where_its_rectangle_is() {
        let mut slices = added();
        let input = Rect {
            x: 0.5,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        };
        apply(
            &mut slices,
            MappingOp::SetInput {
                id: "s1".into(),
                input,
                rotation: None,
            },
            String::new,
        )
        .unwrap();
        apply(
            &mut slices,
            MappingOp::ResetCorners { id: "s1".into() },
            String::new,
        )
        .unwrap();
        assert_eq!(slices[0].corners[0], Point { x: 0.5, y: 0.0 });
        assert_eq!(slices[0].corners[2], Point { x: 1.0, y: 1.0 });
    }

    #[test]
    fn a_typed_angle_should_turn_the_slice_on_either_stage() {
        let size = Size {
            width: 1920.0,
            height: 1080.0,
        };
        let aspect = size.width / size.height;
        let id = || "s1".to_owned();
        let mut slices = added();
        let mut go = |op| apply(&mut slices, op, String::new).map(|()| slices[0].clone());
        let input = |text: &str| MappingOp::SetInputRotation {
            id: id(),
            text: text.into(),
        };
        assert_eq!(go(input(" 30° ")).unwrap().rotation, 30.0);
        assert_eq!(go(input("180")).unwrap().rotation, 180.0);
        assert_eq!(go(input("270")).unwrap().rotation, -90.0);
        assert!(go(input("x")).is_err());

        let output = |text: &str| MappingOp::SetOutputRotation {
            id: id(),
            text: text.into(),
            size,
        };
        // The angle is where it ends, not how much it moves, and going back leaves it as it was.
        for typed in ["20", "20", "-75.5", "0"] {
            let slice = go(output(typed)).unwrap();
            let is = tilt_of(&slice.corners, aspect);
            assert!(
                (is - typed.parse::<f32>().unwrap()).abs() < 0.01,
                "{typed}: {is}"
            );
        }
        let back = go(output("0")).unwrap().corners;
        for (is, was) in back.iter().zip(FULL_CORNERS) {
            assert!((is.x - was.x).abs() < 1e-4 && (is.y - was.y).abs() < 1e-4);
        }
    }

    #[test]
    fn corners_should_stop_a_screen_away_from_the_edges() {
        let mut slices = added();
        let far = [Point { x: -9.0, y: 0.0 }; 4];
        apply(
            &mut slices,
            MappingOp::SetCorners {
                id: "s1".into(),
                corners: far,
            },
            String::new,
        )
        .unwrap();
        assert_eq!(slices[0].corners[0].x, -1.0);
        assert!(validate(&slices).is_ok());
    }

    #[test]
    fn typed_pixels_should_set_the_rectangle_and_the_corners() {
        let mut slices = added();
        let size = Size {
            width: 1920.0,
            height: 1080.0,
        };
        let input = |field, text: &str| MappingOp::SetInputValue {
            id: "s1".into(),
            field,
            text: text.into(),
            size,
        };
        apply(&mut slices, input(RectField::Width, "960"), String::new).unwrap();
        apply(&mut slices, input(RectField::X, " 1536 "), String::new).unwrap();
        let r = slices[0].input;
        // Past the right edge it keeps its size.
        assert_eq!((r.x, r.width), (0.8, 0.5));
        assert!(apply(&mut slices, input(RectField::Y, "abc"), String::new).is_err());
        let corner = MappingOp::SetCornerValue {
            id: "s1".into(),
            corner: 2,
            axis: Axis::Y,
            text: "540".into(),
            size,
        };
        apply(&mut slices, corner, String::new).unwrap();
        assert_eq!(slices[0].corners[2], Point { x: 1.0, y: 0.5 });
        let missing = MappingOp::SetCornerValue {
            id: "s1".into(),
            corner: 4,
            axis: Axis::X,
            text: "0".into(),
            size,
        };
        assert!(apply(&mut slices, missing, String::new).is_err());
        assert!(validate(&slices).is_ok());
    }

    #[test]
    fn a_slice_should_take_a_layer_or_group_as_its_source_and_keep_it_in_the_file() {
        let mut slices = Vec::new();
        apply(&mut slices, MappingOp::Add, || "a".into()).unwrap();
        assert!(slices[0].source.is_composition());
        let op = |source| MappingOp::SetSource {
            id: "a".into(),
            source,
        };
        apply(&mut slices, op(SliceSource::Group("g".into())), String::new).unwrap();
        let json = serde_json::to_string(&slices[0]).unwrap();
        let back: Slice = serde_json::from_str(&json).unwrap();
        assert_eq!(back.source, SliceSource::Group("g".into()));
        assert!(
            apply(
                &mut slices,
                MappingOp::SetSource {
                    id: "x".into(),
                    source: SliceSource::Composition
                },
                String::new
            )
            .is_err()
        );
    }

    #[test]
    fn soft_edges_should_take_percentages_and_a_curve() {
        let mut slices = added();
        let edge = |field, text: &str| MappingOp::SetSoftEdge {
            id: "s1".into(),
            field,
            text: text.into(),
        };
        apply(&mut slices, edge(EdgeField::Right, "15 %"), String::new).unwrap();
        apply(&mut slices, edge(EdgeField::Left, "250"), String::new).unwrap();
        apply(&mut slices, edge(EdgeField::Gamma, "9"), String::new).unwrap();
        let e = slices[0].soft_edge;
        assert_eq!((e.left, e.right, e.gamma), (1.0, 0.15, 5.0));
        assert!(apply(&mut slices, edge(EdgeField::Top, "x"), String::new).is_err());
        assert!(validate(&slices).is_ok());
        let json = serde_json::to_value(&slices[0]).unwrap();
        assert_eq!(json["softEdge"]["right"], 0.15f32 as f64);
        let plain = serde_json::to_value(&added()[0]).unwrap();
        assert!(plain.get("softEdge").is_none());
    }
}
