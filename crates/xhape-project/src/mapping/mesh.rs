//! The mesh of a slice: a grid of points on the output that bends the slice to a surface that is not flat.

use serde::{Deserialize, Serialize};

use super::*;

/// Most cells across and down a mesh has.
pub const MAX_MESH_CELLS: u8 = 8;
/// How many pieces a mesh is drawn in across and down, at least: its curves are flattened into them.
const PIECES: usize = 32;

/// Where the slice's picture goes, as a grid of points: the picture's cells are even, and each point says where its
/// crossing lands on the output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mesh {
    /// Cells across and down, 1 to [`MAX_MESH_CELLS`]; a mesh has two cells or more.
    pub columns: u8,
    pub rows: u8,
    /// `(columns + 1) * (rows + 1)` points, a row after the other from the top left.
    pub points: Vec<Point>,
    /// Curves run through the points instead of straight lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
}

impl Mesh {
    /// The mesh that draws what the four `corners` draw, leaned in perspective as they are.
    pub fn flat(columns: u8, rows: u8, corners: [Point; 4]) -> Self {
        let place = perspective(corners);
        Self::sampled(columns, rows, false, place)
    }

    /// The same surface with other cells: the points move to where it already was.
    pub fn resampled(&self, columns: u8, rows: u8) -> Self {
        Self::sampled(columns, rows, self.smooth, |u, v| self.at(u, v))
    }

    fn sampled(columns: u8, rows: u8, smooth: bool, at: impl Fn(f32, f32) -> Point) -> Self {
        let (columns, rows) = (
            columns.clamp(1, MAX_MESH_CELLS),
            rows.clamp(1, MAX_MESH_CELLS),
        );
        let points = (0..=rows)
            .flat_map(|row| (0..=columns).map(move |column| (column, row)))
            .map(|(column, row)| {
                at(
                    f32::from(column) / f32::from(columns),
                    f32::from(row) / f32::from(rows),
                )
            })
            .collect();
        Self {
            columns,
            rows,
            points,
            smooth,
        }
    }

    /// Whether the cells are in range and more than one, and there is a point for each crossing.
    pub fn is_valid(&self) -> bool {
        let cells = 1..=MAX_MESH_CELLS;
        cells.contains(&self.columns)
            && cells.contains(&self.rows)
            && (self.columns > 1 || self.rows > 1)
            && self.points.len() == (self.width() * (usize::from(self.rows) + 1))
    }

    /// Points in a row.
    fn width(&self) -> usize {
        usize::from(self.columns) + 1
    }

    /// Where the top left, top right, bottom right and bottom left points are in the list.
    fn corner_places(&self) -> [usize; 4] {
        let columns = usize::from(self.columns);
        let last = self.points.len() - 1;
        [0, columns, last, last - columns]
    }

    pub fn corners(&self) -> [Point; 4] {
        self.corner_places().map(|at| self.points[at])
    }

    pub(super) fn set_corners(&mut self, corners: [Point; 4]) {
        for (at, corner) in self.corner_places().into_iter().zip(corners) {
            self.points[at] = corner;
        }
    }

    /// Where the point `u` across and `v` down the picture (0 to 1) goes on the output.
    pub fn at(&self, u: f32, v: f32) -> Point {
        let row = |row: usize| {
            along(usize::from(self.columns), u, self.smooth, |column| {
                self.points[row * self.width() + column]
            })
        };
        along(usize::from(self.rows), v, self.smooth, row)
    }

    /// The mesh flattened to a finer grid of small cells: how many across and down, and the points, a row after the
    /// other. The points of the mesh are among them.
    pub fn flattened(&self) -> (usize, usize, Vec<Point>) {
        let fine = |cells: u8| usize::from(cells) * PIECES.div_ceil(usize::from(cells));
        let (columns, rows) = (fine(self.columns), fine(self.rows));
        let points = (0..=rows)
            .flat_map(|row| (0..=columns).map(move |column| (column, row)))
            .map(|(column, row)| self.at(column as f32 / columns as f32, row as f32 / rows as f32))
            .collect();
        (columns, rows, points)
    }

    /// The edge of the slice on the output, clockwise from the top left.
    pub fn outline(&self) -> Vec<Point> {
        let ends = [
            ((0.0, 0.0), (1.0, 0.0), self.columns),
            ((1.0, 0.0), (1.0, 1.0), self.rows),
            ((1.0, 1.0), (0.0, 1.0), self.columns),
            ((0.0, 1.0), (0.0, 0.0), self.rows),
        ];
        ends.into_iter()
            .flat_map(|(from, to, cells)| {
                let mut side = self.line(from, to, cells);
                // The next side starts where this one ends.
                side.pop();
                side
            })
            .collect()
    }

    /// The lines between the cells, inside the outline.
    pub fn inner_lines(&self) -> Vec<Vec<Point>> {
        let columns = (1..self.columns).map(|column| {
            let u = f32::from(column) / f32::from(self.columns);
            self.line((u, 0.0), (u, 1.0), self.rows)
        });
        let rows = (1..self.rows).map(|row| {
            let v = f32::from(row) / f32::from(self.rows);
            self.line((0.0, v), (1.0, v), self.columns)
        });
        columns.chain(rows).collect()
    }

    /// The line on the output between two places of the picture that `cells` cells part.
    fn line(&self, from: (f32, f32), to: (f32, f32), cells: u8) -> Vec<Point> {
        let steps = if self.smooth {
            usize::from(cells) * PIECES.div_ceil(usize::from(cells))
        } else {
            usize::from(cells)
        };
        (0..=steps)
            .map(|step| {
                let t = step as f32 / steps as f32;
                self.at(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
            })
            .collect()
    }
}

/// The place `t` (0 to 1) of a line through `cells + 1` points: straight between them, or a Catmull-Rom curve whose
/// ends run on as they came.
fn along(cells: usize, t: f32, smooth: bool, point: impl Fn(usize) -> Point) -> Point {
    let place = t.clamp(0.0, 1.0) * cells as f32;
    let cell = (place as usize).min(cells - 1);
    let t = place - cell as f32;
    let (b, c) = (point(cell), point(cell + 1));
    let weigh = |weights: [f32; 4], points: [Point; 4]| {
        let mut sum = Point { x: 0.0, y: 0.0 };
        for (weight, p) in weights.into_iter().zip(points) {
            sum.x += weight * p.x;
            sum.y += weight * p.y;
        }
        sum
    };
    if !smooth {
        return weigh([1.0 - t, t, 0.0, 0.0], [b, c, b, c]);
    }
    let beyond = |end: Point, inner: Point| Point {
        x: 2.0 * end.x - inner.x,
        y: 2.0 * end.y - inner.y,
    };
    let a = if cell == 0 {
        beyond(b, c)
    } else {
        point(cell - 1)
    };
    let d = if cell + 2 > cells {
        beyond(c, b)
    } else {
        point(cell + 2)
    };
    let (t2, t3) = (t * t, t * t * t);
    weigh(
        [
            (-t3 + 2.0 * t2 - t) / 2.0,
            (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
            (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
            (t3 - t2) / 2.0,
        ],
        [a, b, c, d],
    )
}

/// The places of the unit square on a quad, in perspective; without it when the quad is folded.
pub(super) fn perspective([p0, p1, p2, p3]: [Point; 4]) -> impl Fn(f32, f32) -> Point {
    let (dx1, dy1) = (p1.x - p2.x, p1.y - p2.y);
    let (dx2, dy2) = (p3.x - p2.x, p3.y - p2.y);
    let (sx, sy) = (p0.x - p1.x + p2.x - p3.x, p0.y - p1.y + p2.y - p3.y);
    let area = dx1 * dy2 - dx2 * dy1;
    let g = (sx * dy2 - dx2 * sy) / area;
    let h = (dx1 * sy - sx * dy1) / area;
    let seen = [1.0 + g, 1.0 + h, 1.0 + g + h].iter().all(|w| *w > 1e-3);
    // The weight of each corner; a folded quad (or one with no area, whose weights are not numbers) weighs them alike.
    let [w1, w2, w3] = if seen {
        [1.0 + g, 1.0 + g + h, 1.0 + h]
    } else {
        [1.0; 3]
    };
    move |u, v| {
        let weights = [
            (1.0 - u) * (1.0 - v),
            u * (1.0 - v) * w1,
            u * v * w2,
            (1.0 - u) * v * w3,
        ];
        let total: f32 = weights.iter().sum();
        let sum = |of: fn(&Point) -> f32| {
            weights
                .iter()
                .zip([p0, p1, p2, p3])
                .map(|(w, p)| w * of(&p))
                .sum::<f32>()
                / total
        };
        Point {
            x: sum(|p| p.x),
            y: sum(|p| p.y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn near(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5
    }

    #[test]
    fn a_flat_mesh_should_keep_the_corners_and_their_perspective() {
        let corners = [pt(0.25, 0.0), pt(0.75, 0.0), pt(1.0, 1.0), pt(0.0, 1.0)];
        let mesh = Mesh::flat(2, 2, corners);
        assert!(mesh.is_valid());
        for (a, b) in mesh.corners().into_iter().zip(corners) {
            assert!(near(a, b));
        }
        // The middle of the picture is where the diagonals of the quad cross: a third of the way down.
        assert!(near(mesh.points[4], pt(0.5, 1.0 / 3.0)));
    }

    #[test]
    fn a_folded_quad_should_still_give_points() {
        let folded = [pt(0.0, 0.0), pt(1.0, 1.0), pt(1.0, 0.0), pt(0.0, 1.0)];
        for corners in [folded, [pt(0.5, 0.5); 4]] {
            let mesh = Mesh::flat(3, 3, corners);
            assert!(
                mesh.points
                    .iter()
                    .all(|p| p.x.is_finite() && p.y.is_finite())
            );
        }
    }

    #[test]
    fn a_mesh_should_pass_through_its_points_and_curve_only_when_smooth() {
        let mut mesh = Mesh::flat(2, 2, FULL_CORNERS);
        mesh.points[1].y = 0.2;
        for smooth in [false, true] {
            mesh.smooth = smooth;
            assert!(near(mesh.at(0.5, 0.0), pt(0.5, 0.2)));
            assert!(near(mesh.at(1.0, 1.0), pt(1.0, 1.0)));
        }
        let curved = mesh.at(0.25, 0.0).y;
        mesh.smooth = false;
        assert!((mesh.at(0.25, 0.0).y - 0.1).abs() < 1e-6);
        assert!(curved > 0.11, "{curved}");
    }

    #[test]
    fn more_cells_should_leave_the_surface_where_it_was() {
        let mut mesh = Mesh::flat(2, 1, FULL_CORNERS);
        mesh.points[1].y = 0.2;
        let finer = mesh.resampled(4, 2);
        assert!(finer.is_valid());
        for (u, v) in [(0.25, 0.0), (0.5, 0.5), (0.8, 0.3)] {
            assert!(near(mesh.at(u, v), finer.at(u, v)), "{u} {v}");
        }
    }

    #[test]
    fn the_outline_should_go_round_once_and_the_lines_should_part_the_cells() {
        let mesh = Mesh::flat(3, 2, FULL_CORNERS);
        assert_eq!(mesh.outline().len(), 2 * (3 + 2));
        assert_eq!(mesh.inner_lines().len(), 2 + 1);
        let (columns, rows, points) = mesh.flattened();
        assert_eq!((columns % 3, rows % 2), (0, 0));
        assert_eq!(points.len(), (columns + 1) * (rows + 1));
    }
}
