//! The slices of a screen as an SVG, to draw them in a vector editor and bring them back: each
//! slice is a polygon in the group `output` (where its corners go on the screen) and a rectangle in
//! the group `input` (the part of the composition it cuts), both named after the slice. Pixels are
//! those of the composition, so the drawing keeps the shape of the picture.

use std::path::Path;

use xhape_project::mapping::{
    self, FULL_CORNERS, MAX_SLICES, Point, Rect, Slice, SliceSource, SoftEdge, TestCard,
    VideoScreen,
};
use xhape_project::{Project, ProjectError, ProjectState, Result};
use xhape_svg::{Outline, OutlineOut};

use crate::App;

/// The size of the drawing when the project does not set a composition.
const DEFAULT_SIZE: (u32, u32) = (1920, 1080);
/// Longest slice name, as the project keeps it.
const MAX_NAME: usize = 80;
/// How far a corner may go past the screen or the composition, as a fraction of it.
const REACH: f32 = 1.0;
/// Smallest side of an input rectangle, as a fraction of the picture.
const MIN_SIDE: f32 = 0.005;

fn invalid(why: impl Into<String>) -> ProjectError {
    ProjectError::Invalid(why.into())
}

/// The SVG of the slices of `screen`, drawn in `size` pixels.
pub fn slices_to_svg(screen: &VideoScreen, size: (u32, u32)) -> String {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let mut names: Vec<String> = Vec::new();
    for slice in &screen.slices {
        let base = slice.name.trim();
        let mut name = base.to_owned();
        let mut n = 2;
        while names.contains(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        names.push(name);
    }
    let output = screen
        .slices
        .iter()
        .zip(&names)
        .map(|(slice, name)| OutlineOut {
            id: name,
            points: slice.corners.iter().map(|p| (p.x * w, p.y * h)).collect(),
        })
        .collect();
    let input = screen
        .slices
        .iter()
        .zip(&names)
        .map(|(slice, name)| {
            let r = slice.input;
            let (x0, y0, x1, y1) = (r.x * w, r.y * h, (r.x + r.width) * w, (r.y + r.height) * h);
            let mut points = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
            if slice.rotation != 0.0 {
                // A turned part is drawn turned (reading it back takes the box round it).
                let corners = r.turned_corners(slice.rotation, w / h);
                points = corners.iter().map(|p| (p.x * w, p.y * h)).collect();
            }
            OutlineOut { id: name, points }
        })
        .collect();
    xhape_svg::write_outlines(size, &[("output", output), ("input", input)])
}

/// The slices an SVG draws, with ids from `new_id`. A shape of four vertices places a slice by its
/// corners, any other shape by the box around it; a shape in the group `input` with the same name
/// is the part of the composition it cuts, and with none the slice cuts the whole picture.
pub fn slices_from_svg(data: &[u8], mut new_id: impl FnMut() -> String) -> Result<Vec<Slice>> {
    let drawing = xhape_svg::read_outlines(data).map_err(|e| invalid(e.to_string()))?;
    let (w, h) = drawing.size;
    if !(w >= 1.0 && h >= 1.0) {
        return Err(invalid("the drawing has no size"));
    }
    let (inputs, outputs): (Vec<&Outline>, Vec<&Outline>) =
        drawing.outlines.iter().partition(|o| o.group == "input");
    if outputs.is_empty() {
        return Err(invalid("the drawing has no shapes to make slices of"));
    }
    if outputs.len() > MAX_SLICES {
        return Err(invalid(format!("more than {MAX_SLICES} shapes")));
    }
    let mut slices = Vec::with_capacity(outputs.len());
    for (at, shape) in outputs.iter().enumerate() {
        let name: String = shape.id.trim().chars().take(MAX_NAME).collect();
        let input = inputs
            .iter()
            .find(|i| !shape.id.is_empty() && i.id == shape.id)
            .map_or(Rect::FULL, |i| input_rect(&i.points, (w, h)));
        slices.push(Slice {
            id: new_id(),
            name: if name.is_empty() {
                format!("Slice {}", at + 1)
            } else {
                name
            },
            input,
            rotation: 0.0,
            corners: corners(&shape.points, (w, h)),
            hidden: false,
            mesh: None,
            pixels: None,
            soft_edge: SoftEdge::default(),
            test_card: TestCard::default(),
            source: SliceSource::default(),
        });
    }
    Ok(slices)
}

/// The box around `points` as fractions of the drawing, as (left, top, right, bottom).
fn bounds(points: &[(f32, f32)], (w, h): (f32, f32)) -> (f32, f32, f32, f32) {
    points.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(x0, y0, x1, y1), &(x, y)| (x0.min(x / w), y0.min(y / h), x1.max(x / w), y1.max(y / h)),
    )
}

fn input_rect(points: &[(f32, f32)], size: (f32, f32)) -> Rect {
    let (x0, y0, x1, y1) = bounds(points, size);
    let start = |v: f32| v.clamp(-REACH, 1.0 + REACH - MIN_SIDE);
    let (x0, y0) = (start(x0), start(y0));
    Rect {
        x: x0,
        y: y0,
        width: (x1.clamp(-REACH, 1.0 + REACH) - x0).max(MIN_SIDE),
        height: (y1.clamp(-REACH, 1.0 + REACH) - y0).max(MIN_SIDE),
    }
}

/// Top left, top right, bottom right and bottom left of a shape, kept within the screen's reach.
fn corners(points: &[(f32, f32)], size: (f32, f32)) -> [Point; 4] {
    let (w, h) = size;
    let mut four: [Point; 4] = if let [a, b, c, d] = points {
        let mut by_y = [*a, *b, *c, *d];
        by_y.sort_by(|p, q| p.1.total_cmp(&q.1));
        let (mut top, mut bottom) = ([by_y[0], by_y[1]], [by_y[2], by_y[3]]);
        top.sort_by(|p, q| p.0.total_cmp(&q.0));
        bottom.sort_by(|p, q| q.0.total_cmp(&p.0));
        [top[0], top[1], bottom[0], bottom[1]].map(|(x, y)| Point { x: x / w, y: y / h })
    } else {
        let (x0, y0, x1, y1) = bounds(points, size);
        [
            Point { x: x0, y: y0 },
            Point { x: x1, y: y0 },
            Point { x: x1, y: y1 },
            Point { x: x0, y: y1 },
        ]
    };
    for p in &mut four {
        p.x = p.x.clamp(-REACH, 1.0 + REACH);
        p.y = p.y.clamp(-REACH, 1.0 + REACH);
    }
    if four == [Point { x: 0.0, y: 0.0 }; 4] {
        return FULL_CORNERS;
    }
    four
}

/// Writes the slices of screen `screen` of `project` as an SVG file at `path`.
pub fn video_slices_svg_export(project: &Project, screen: &str, path: &Path) -> Result<()> {
    let screens = mapping::screens(&project.output.screens);
    let screen = screens
        .iter()
        .find(|s| s.id == screen)
        .ok_or_else(|| invalid(format!("no screen {screen}")))?;
    let size = project
        .output
        .composition
        .map_or(DEFAULT_SIZE, |c| (c.width, c.height));
    std::fs::write(path, slices_to_svg(screen, size))?;
    Ok(())
}

impl App {
    /// Replaces the slices of screen `screen` with the shapes of the SVG at `path`, as one project
    /// edit.
    pub fn video_slices_svg_import(
        &self,
        project: Project,
        screen: &str,
        path: &Path,
    ) -> Result<ProjectState> {
        let slices = slices_from_svg(&xhape_project::limits::read_document(path)?, || {
            uuid::Uuid::new_v4().to_string()
        })?;
        let mut session = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        session.sync(project)?;
        session.change(|project, _| {
            mapping::screen_mut(&mut project.output.screens, screen)?.slices = slices;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(name: &str, input: Rect, corners: [Point; 4]) -> Slice {
        Slice {
            id: name.into(),
            name: name.into(),
            input,
            rotation: 0.0,
            corners,
            hidden: false,
            mesh: None,
            pixels: None,
            soft_edge: SoftEdge::default(),
            test_card: TestCard::default(),
            source: SliceSource::default(),
        }
    }

    fn p(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    #[test]
    fn slices_should_round_trip_through_an_svg() {
        let mut screen = mapping::screens(&[]).remove(0);
        screen.slices = vec![
            slice(
                "Left wall",
                Rect {
                    x: 0.0,
                    y: 0.25,
                    width: 0.5,
                    height: 0.5,
                },
                [p(0.1, 0.1), p(0.6, 0.2), p(0.55, 0.9), p(0.05, 0.8)],
            ),
            // Hanging off the composition.
            slice(
                "Left wall",
                Rect {
                    x: -0.25,
                    y: 0.5,
                    width: 0.5,
                    height: 1.0,
                },
                FULL_CORNERS,
            ),
        ];
        let svg = slices_to_svg(&screen, (1000, 500));
        let mut n = 0;
        let back = slices_from_svg(svg.as_bytes(), || {
            n += 1;
            format!("id{n}")
        })
        .unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(
            (back[0].name.as_str(), back[1].name.as_str()),
            ("Left wall", "Left wall 2")
        );
        assert_eq!(back[0].id, "id1");
        for (got, want) in back.iter().zip(&screen.slices) {
            assert_eq!(got.input, want.input);
            for (a, b) in got.corners.iter().zip(&want.corners) {
                assert!((a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
            }
        }
        assert!(mapping::validate(&back).is_ok());
    }

    #[test]
    fn a_shape_that_is_not_a_quad_should_become_its_box() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <polygon id="tri" points="10,10 90,10 50,60"/></svg>"#;
        let slices = slices_from_svg(svg, || "x".into()).unwrap();
        assert_eq!(slices[0].input, Rect::FULL);
        assert_eq!(
            slices[0].corners,
            [p(0.1, 0.1), p(0.9, 0.1), p(0.9, 0.6), p(0.1, 0.6)]
        );
    }

    #[test]
    fn a_drawing_with_no_shapes_should_be_refused() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
        assert!(slices_from_svg(svg, || "x".into()).is_err());
    }
}
