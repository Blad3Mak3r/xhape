//! A point-preserving scale and translation for editor canvases.

#[derive(Clone, Copy, Debug, Default)]
pub struct Point(pub f32, pub f32);

#[derive(Clone, Copy)]
pub struct Viewport {
    pub offset: Point,
    pub scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            offset: Point(0.0, 0.0),
            scale: 1.0,
        }
    }
}

impl Viewport {
    pub fn to_canvas(self, Point(x, y): Point) -> Point {
        Point(
            (x - self.offset.0) / self.scale,
            (y - self.offset.1) / self.scale,
        )
    }

    pub fn to_screen(self, Point(x, y): Point) -> Point {
        Point(
            x * self.scale + self.offset.0,
            y * self.scale + self.offset.1,
        )
    }

    pub fn zoom(&mut self, at: Point, amount: f32) {
        let anchor = self.to_canvas(at);
        self.scale = (self.scale * amount).clamp(0.1, 3.0);
        self.offset = Point(at.0 - anchor.0 * self.scale, at.1 - anchor.1 * self.scale);
    }
}
