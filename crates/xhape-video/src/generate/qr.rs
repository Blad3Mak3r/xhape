//! The QR code.

use qrcode::{Color, EcLevel, QrCode};
use xhape_project::generator::QrCorrection;

use super::*;

/// A code's picture: the shape of the composition, with the code over a clear background.
pub(super) fn picture(generator: &Generator, index: u64, moment: Moment<'_>) -> Frame {
    let (width, height) = picture_size(moment.size);
    let Generator::QrCode {
        text,
        colour,
        background,
        size,
        margin,
        correction,
        opacity,
        position_x,
        position_y,
    } = generator
    else {
        unreachable!("only a QR code is drawn here")
    };
    let level = match correction {
        QrCorrection::Low => EcLevel::L,
        QrCorrection::Medium => EcLevel::M,
        QrCorrection::Quartile => EcLevel::Q,
        QrCorrection::High => EcLevel::H,
    };
    let light = rgb(background).unwrap_or([255, 255, 255]);
    let dark = rgb(colour).unwrap_or([0, 0, 0]);
    let mut rgba = [light[0], light[1], light[2], 0].repeat(width as usize * height as usize);
    // The text is checked to fit in any code.
    if let Ok(code) = QrCode::with_error_correction_level(text.trim().as_bytes(), level) {
        let squares = code.width();
        let margin = *margin as usize;
        let all = squares + 2 * margin;
        let side = size * height as f32;
        let corner = [
            position_x * width as f32 - side / 2.0,
            position_y * height as f32 - side / 2.0,
        ];
        // The edges of the squares are on whole pixels, so they stay sharp.
        let edges = |axis: usize, max: u32| -> Vec<usize> {
            (0..=all)
                .map(|n| (corner[axis] + side * n as f32 / all as f32).round())
                .map(|at| at.clamp(0.0, max as f32) as usize)
                .collect()
        };
        let (columns, rows) = (edges(0, width), edges(1, height));
        let alpha = (opacity * 255.0).round() as u8;
        for (row, y) in rows.windows(2).enumerate() {
            for (column, x) in columns.windows(2).enumerate() {
                let inside = |n: usize| (margin..margin + squares).contains(&n);
                let on = inside(row)
                    && inside(column)
                    && code[(column - margin, row - margin)] == Color::Dark;
                let [r, g, b] = if on { dark } else { light };
                let pixels = rgba.as_chunks_mut::<4>().0;
                for y in y[0]..y[1] {
                    let row = y * width as usize;
                    pixels[row + x[0]..row + x[1]].fill([r, g, b, alpha]);
                }
            }
        }
    }
    Frame {
        texture: None,
        shared: None,
        index,
        width,
        height,
        rgba: rgba.into(),
        alpha: true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{at, text};
    use super::*;

    fn made(json: serde_json::Value) -> Generator {
        let mut all = serde_json::json!({ "kind": "qrCode" });
        all.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        text(all)
    }

    #[test]
    fn a_code_should_have_its_corners_its_margin_and_its_colours() {
        // A code of 21 squares and no margin, at 4 pixels a square, in the middle of 160 x 90.
        let code = made(serde_json::json!({
            "text": "HELLO", "margin": 0.0, "size": 84.0 / 90.0, "correction": "low",
            "colour": "#102030", "background": "#ffeedd"
        }));
        let frame = generated(&code, at(0)).unwrap();
        let pixel = |x: usize, y: usize| &frame.rgba[(y * 160 + x) * 4..][..4];
        assert_eq!(pixel(0, 0)[3], 0, "clear around it");
        let square = |n: usize, m: usize| pixel(38 + n * 4 + 1, 3 + m * 4 + 1);
        for (n, m) in [(0, 0), (20, 0), (0, 20), (3, 3)] {
            assert_eq!(square(n, m), [16, 32, 48, 255], "{n} {m}");
        }
        assert_eq!(square(1, 1), [255, 238, 221, 255]);
        assert_eq!(square(7, 0), [255, 238, 221, 255], "the edge of the corner");
    }

    #[test]
    fn a_code_should_draw_once_and_nothing_without_a_text() {
        let code = made(serde_json::json!({}));
        assert_eq!(index(&code, at(0)), index(&code, at(5000)));
        assert_eq!(
            index(&made(serde_json::json!({ "text": " " })), at(0)),
            None
        );
        // The longest text fits with the most correction, off the edges of the picture too.
        let long = made(serde_json::json!({
            "text": "ñ".repeat(xhape_project::generator::MAX_QR / 2), "correction": "high",
            "size": 2.0, "positionX": -0.2
        }));
        let frame = generated(&long, at(0)).unwrap();
        assert!(frame.rgba.chunks(4).any(|p| p == [0, 0, 0, 255]));
    }
}
