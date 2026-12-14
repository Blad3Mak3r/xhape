//! Navigation of the editor's viewport, independent of mapping geometry and display resolution.

use crate::viewport::{Point as Pixel, Viewport};
use xhape_project::mapping::{Point, Rect, Size};

const MARGIN: f32 = 48.0;

#[derive(Default)]
pub struct Navigation {
    area: Pixel,
    viewport: Viewport,
    pan: Option<Pixel>,
}

impl Navigation {
    pub fn resize(&mut self, width: f32, height: f32) {
        self.area = Pixel(width.max(0.0), height.max(0.0));
    }

    pub fn fit(&mut self) {
        self.viewport = Viewport::default();
    }

    pub fn zoom(&mut self, at: Point, amount: f32) {
        self.viewport.zoom(
            Pixel(at.x - self.area.0 / 2.0, at.y - self.area.1 / 2.0),
            amount,
        );
    }

    pub fn zoom_center(&mut self, amount: f32) {
        self.zoom(
            Point {
                x: self.area.0 / 2.0,
                y: self.area.1 / 2.0,
            },
            amount,
        );
    }

    pub fn begin_pan(&mut self, at: Point) {
        self.pan = Some(Pixel(at.x, at.y));
    }

    pub fn panning(&self) -> bool {
        self.pan.is_some()
    }

    pub fn pan_to(&mut self, at: Point) {
        if let Some(previous) = &mut self.pan {
            self.viewport.offset.0 += at.x - previous.0;
            self.viewport.offset.1 += at.y - previous.1;
            *previous = Pixel(at.x, at.y);
        }
    }

    pub fn end_pan(&mut self) {
        self.pan = None;
    }

    pub fn percent(&self) -> f32 {
        self.viewport.scale * 100.0
    }

    pub fn frame(&self, size: Size) -> Rect {
        let aspect = size.width / size.height;
        let width = (self.area.0 - MARGIN)
            .max(1.0)
            .min((self.area.1 - MARGIN).max(1.0) * aspect)
            * self.viewport.scale;
        let height = width / aspect;
        Rect {
            x: (self.area.0 - width) / 2.0 + self.viewport.offset.0,
            y: (self.area.1 - height) / 2.0 + self.viewport.offset.1,
            width,
            height,
        }
    }

    /// Converts viewport pixels to fractions of the picture, including points beyond its edges.
    pub fn picture_point(&self, size: Size, at: Point) -> (Point, (f32, f32)) {
        let frame = self.frame(size);
        (
            Point {
                x: (at.x - frame.x) / frame.width,
                y: (at.y - frame.y) / frame.height,
            },
            (frame.width, frame.height),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Size = Size {
        width: 1920.0,
        height: 1080.0,
    };
    const INPUT: Size = Size {
        width: 2560.0,
        height: 1280.0,
    };

    #[test]
    fn zoom_preserves_the_picture_point_under_the_pointer() {
        let mut view = Navigation::default();
        view.resize(600.0, 400.0);
        let pointer = Point { x: 510.0, y: 210.0 };
        let (before, fitted) = view.picture_point(OUTPUT, pointer);

        view.zoom(pointer, 0.5);

        let (after, zoomed) = view.picture_point(OUTPUT, pointer);
        assert!((before.x - after.x).abs() < 1e-6);
        assert!((before.y - after.y).abs() < 1e-6);
        assert_eq!(zoomed.0, fitted.0 * 0.5);
    }

    #[test]
    fn panning_reaches_past_the_picture_and_fit_resets_both_stages() {
        let mut view = Navigation::default();
        view.resize(720.0, 440.0);
        let start = Point { x: 360.0, y: 220.0 };
        let end = Point { x: 600.0, y: 420.0 };
        view.begin_pan(start);
        view.pan_to(end);
        view.end_pan();
        let (before, _) = view.picture_point(INPUT, end);
        assert_eq!(before, Point { x: 0.5, y: 0.5 });
        assert!(view.picture_point(OUTPUT, Point { x: 10.0, y: 10.0 }).0.x < 0.0);

        view.fit();
        view.resize(600.0, 400.0);
        for size in [INPUT, OUTPUT] {
            let (after, _) = view.picture_point(size, Point { x: 300.0, y: 200.0 });
            assert_eq!(after, Point { x: 0.5, y: 0.5 });
        }
    }

    #[test]
    fn zoom_stays_bounded() {
        let mut view = Navigation::default();
        view.zoom_center(0.001);
        assert_eq!(view.percent(), 10.0);
        view.zoom_center(1000.0);
        assert_eq!(view.percent(), 300.0);
    }
}
