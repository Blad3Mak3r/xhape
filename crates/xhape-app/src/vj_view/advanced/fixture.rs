//! The drawing of an LED fixture in the middle of the Advanced Output: its cells, how the wire runs through them and
//! the number of each pixel.

use xhape_project::mapping::{PixelShape, Point};

/// The most pixels that are numbered: with more, no zoom of use would leave room for them.
const MAX_LABELS: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub columns: u16,
    pub rows: u16,
    /// The middle of each pixel along the wire, as fractions of the fixture.
    pub wire: Vec<Point>,
    /// The number of each pixel, from 1 along the wire; empty when there are too many.
    pub labels: Vec<(Point, String)>,
}

impl Preview {
    pub fn of(shape: &PixelShape) -> Self {
        let (columns, rows) = (f32::from(shape.columns), f32::from(shape.rows));
        let wire: Vec<Point> = (0..shape.count())
            .map(|index| {
                let (column, row) = shape.cell(index);
                Point {
                    x: (column as f32 + 0.5) / columns,
                    y: (row as f32 + 0.5) / rows,
                }
            })
            .collect();
        let labels = if wire.len() > MAX_LABELS {
            Vec::new()
        } else {
            wire.iter()
                .enumerate()
                .map(|(at, point)| (*point, (at + 1).to_string()))
                .collect()
        };
        Self {
            columns: shape.columns,
            rows: shape.rows,
            wire,
            labels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::mapping::PixelWiring;

    #[test]
    fn the_wire_should_run_through_the_middle_of_each_cell_in_its_order() {
        let shape = PixelShape {
            columns: 2,
            rows: 2,
            wiring: PixelWiring::RowsZigzag,
            ..PixelShape::default()
        };
        let preview = Preview::of(&shape);
        let at: Vec<_> = preview.wire.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(at, [(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)]);
        assert_eq!(preview.labels[3], (preview.wire[3], "4".into()));
        let large = PixelShape {
            columns: 64,
            rows: 32,
            ..shape
        };
        assert!(Preview::of(&large).labels.is_empty());
    }
}
