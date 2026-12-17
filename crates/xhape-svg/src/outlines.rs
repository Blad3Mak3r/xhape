//! Closed shapes in an SVG, read from a drawing or written to one: how the slices of an output
//! travel to and from a vector editor. A shape is its outline in the pixels of the drawing and the
//! id it has there; the group it sits in tells an output shape from an input one.

use resvg::usvg::{self, tiny_skia_path::PathSegment};

use crate::SvgError;

/// One closed shape of a drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    /// The `id` of the shape, empty when it has none.
    pub id: String,
    /// The `id` of the nearest group around it that has one, empty when none does.
    pub group: String,
    /// Its vertices, in the drawing's pixels, the first not repeated at the end. A curve counts by
    /// its end point.
    pub points: Vec<(f32, f32)>,
}

/// What a drawing holds: its size and its shapes, in drawing order.
#[derive(Debug, Clone, PartialEq)]
pub struct Outlines {
    pub size: (f32, f32),
    pub outlines: Vec<Outline>,
}

/// Reads the visible shapes of an SVG that have at least three vertices.
pub fn read_outlines(data: &[u8]) -> Result<Outlines, SvgError> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &usvg::Resolvers::default())
        .map_err(|e| SvgError::Parse(e.to_string()))?;
    let size = tree.size();
    let mut outlines = Vec::new();
    collect(tree.root(), "", &mut outlines);
    Ok(Outlines {
        size: (size.width(), size.height()),
        outlines,
    })
}

fn collect(group: &usvg::Group, parent: &str, found: &mut Vec<Outline>) {
    let here = if group.id().is_empty() {
        parent
    } else {
        group.id()
    };
    for node in group.children() {
        match node {
            usvg::Node::Group(inner) => collect(inner, here, found),
            usvg::Node::Path(path) if path.is_visible() => {
                let mut points: Vec<(f32, f32)> = Vec::new();
                for segment in path.data().segments() {
                    let mut at = match segment {
                        PathSegment::MoveTo(p) | PathSegment::LineTo(p) => p,
                        PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => p,
                        PathSegment::Close => continue,
                    };
                    path.abs_transform().map_point(&mut at);
                    points.push((at.x, at.y));
                }
                if points.len() > 1 && points.first() == points.last() {
                    points.pop();
                }
                if points.len() >= 3 && points.iter().all(|(x, y)| x.is_finite() && y.is_finite()) {
                    found.push(Outline {
                        id: path.id().to_owned(),
                        group: here.to_owned(),
                        points,
                    });
                }
            }
            _ => {}
        }
    }
}

/// A shape to write: the `id` it gets and its vertices in pixels.
pub struct OutlineOut<'a> {
    pub id: &'a str,
    pub points: Vec<(f32, f32)>,
}

/// An SVG of `size` pixels with one `<g id="…">` per group, each holding a `<polygon>` per shape.
pub fn write_outlines(size: (u32, u32), groups: &[(&str, Vec<OutlineOut<'_>>)]) -> String {
    let (w, h) = size;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n"
    );
    for (name, shapes) in groups {
        svg.push_str(&format!("  <g id=\"{}\">\n", escape(name)));
        for shape in shapes {
            let points = shape
                .points
                .iter()
                .map(|(x, y)| format!("{},{}", round(*x), round(*y)))
                .collect::<Vec<_>>()
                .join(" ");
            svg.push_str(&format!(
                "    <polygon id=\"{}\" fill=\"none\" stroke=\"#000\" points=\"{points}\"/>\n",
                escape(shape.id)
            ));
        }
        svg.push_str("  </g>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

/// A coordinate to a hundredth of a pixel, without a trailing zero.
fn round(v: f32) -> String {
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(id: &str) -> OutlineOut<'_> {
        OutlineOut {
            id,
            points: vec![(10.0, 20.0), (110.5, 20.0), (110.5, 70.25), (10.0, 70.0)],
        }
    }

    #[test]
    fn written_shapes_should_read_back_with_their_ids_and_groups() {
        let svg = write_outlines(
            (1920, 1080),
            &[("output", vec![quad("A & B")]), ("input", vec![quad("C")])],
        );
        let read = read_outlines(svg.as_bytes()).unwrap();
        assert_eq!(read.size, (1920.0, 1080.0));
        assert_eq!(read.outlines.len(), 2);
        assert_eq!(read.outlines[0].id, "A & B");
        assert_eq!(read.outlines[0].group, "output");
        assert_eq!(read.outlines[0].points, quad("").points);
        assert_eq!(read.outlines[1].group, "input");
    }

    #[test]
    fn rectangles_and_transforms_should_come_out_in_drawing_pixels() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <g transform="translate(10 20)"><rect id="r" x="0" y="0" width="50" height="30"/></g>
            <line x1="0" y1="0" x2="5" y2="5" stroke="#000"/></svg>"##;
        let read = read_outlines(svg).unwrap();
        assert_eq!(read.outlines.len(), 1);
        let r = &read.outlines[0];
        assert_eq!((r.id.as_str(), r.group.as_str()), ("r", ""));
        assert_eq!(
            r.points,
            vec![(10.0, 20.0), (60.0, 20.0), (60.0, 50.0), (10.0, 50.0)]
        );
    }

    #[test]
    fn a_file_that_is_not_svg_should_be_refused() {
        assert!(read_outlines(b"nope").is_err());
    }
}
