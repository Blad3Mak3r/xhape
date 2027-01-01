//! The QR code.

use qrcode::{Color, EcLevel, QrCode};
use xhape_project::generator::QrCorrection;
use xhape_project::mapping::Rect;

use super::*;

/// Xhape's symbol, in one colour.
static SYMBOL: LazyLock<Option<xhape_svg::Svg>> = LazyLock::new(|| {
    xhape_svg::Svg::from_data(include_bytes!(
        "../../../../branding/logo/xhape-symbol-mono-black.svg"
    ))
    .ok()
});

/// A code's picture: the shape of the composition, with the code over a clear background.
pub(super) fn picture(generator: &Generator, index: u64, moment: Moment<'_>) -> Frame {
    let (width, height) = picture_size(moment.size);
    let Generator::QrCode {
        text,
        colour,
        background,
        size,
        margin,
        icon,
        correction,
        opacity,
        position_x,
        position_y,
    } = generator
    else {
        unreachable!("only a QR code is drawn here")
    };
    let level = match correction {
        // The symbol hides part of the code.
        _ if *icon => EcLevel::H,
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
        if *icon {
            // Nine squares of 33, as in the code of the web remote; an odd number, to be in the middle.
            let hidden = (squares * 3 / 11 - 1) | 1;
            let square = side / all as f32;
            let place = Rect {
                x: corner[0] + (all - hidden) as f32 / 2.0 * square,
                y: corner[1] + (all - hidden) as f32 / 2.0 * square,
                width: hidden as f32 * square,
                height: hidden as f32 * square,
            };
            symbol(&mut rgba, (width, height), place, light, dark);
        }
    }
    Frame {
        texture: None,
        shared: None,
        strokes: None,
        index,
        width,
        height,
        rgba: rgba.into(),
        alpha: true,
    }
}

/// Draws the symbol in `dark` over `place`, cleared to `light`, keeping how solid the code is.
fn symbol(
    rgba: &mut [u8],
    (width, height): (u32, u32),
    place: Rect,
    light: [u8; 3],
    dark: [u8; 3],
) {
    let (left, top) = (place.x.round() as i64, place.y.round() as i64);
    let side = (place.x + place.width).round() as i64 - left;
    // The light round it, as wide as in the code of the web remote.
    let gap = (side as f32 / 18.0).round() as i64;
    let across = side - 2 * gap;
    let Some(drawn) = SYMBOL.as_ref().filter(|_| across > 0) else {
        return;
    };
    let drawn = drawn.rasterise(across as u32, across as u32, true);
    let pixels = rgba.as_chunks_mut::<4>().0;
    for y in top.max(0)..(top + side).min(height.into()) {
        for x in left.max(0)..(left + side).min(width.into()) {
            let (u, v) = (x - left - gap, y - top - gap);
            let inside = (0..across).contains(&u) && (0..across).contains(&v);
            let ink = if inside {
                f32::from(drawn[(v * across + u) as usize * 4 + 3]) / 255.0
            } else {
                0.0
            };
            let pixel = &mut pixels[y as usize * width as usize + x as usize];
            for c in 0..3 {
                pixel[c] = (f32::from(light[c]) * (1.0 - ink) + f32::from(dark[c]) * ink) as u8;
            }
        }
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
            "text": "HELLO", "margin": 0.0, "size": 84.0 / 90.0, "correction": "low", "icon": false,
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

    #[test]
    fn the_symbol_should_be_in_the_middle_with_the_most_correction() {
        let code = |icon: bool, correction: &str| {
            let code = made(serde_json::json!({ "icon": icon, "correction": correction }));
            generated(
                &code,
                Moment {
                    size: (640, 360),
                    ..at(0)
                },
            )
            .unwrap()
            .rgba
        };
        assert_eq!(code(true, "low"), code(true, "high"));
        assert_ne!(code(false, "low"), code(false, "high"));
        let (with, without) = (code(true, "high"), code(false, "high"));
        let apart: Vec<(usize, usize)> = (0..640 * 360)
            .filter(|p| with[p * 4..p * 4 + 4] != without[p * 4..p * 4 + 4])
            .map(|p| (p % 640, p / 640))
            .collect();
        assert!(apart.len() > 200);
        assert!(
            apart
                .iter()
                .all(|&(x, y)| x.abs_diff(320) < 30 && y.abs_diff(180) < 30)
        );
    }
}
