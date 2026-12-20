//! The colour dropper: a picture of `window` is taken and shown over it (`ui/eyedropper.slint`), and a pixel of it
//! is picked. What the pick means is the caller's: it is given `#rrggbb`. Only what the window draws can be picked.

use std::rc::Rc;

use slint::ComponentHandle;

use crate::Dropper;

/// `#rrggbb` of the pixel `(x, y)` of `rgba`, which is `width` pixels wide.
fn hex_at(rgba: &[u8], width: u32, x: i32, y: i32) -> String {
    let at =
        (usize::try_from(y).unwrap_or(0) * width as usize + usize::try_from(x).unwrap_or(0)) * 4;
    match rgba.get(at..at + 3) {
        Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "#000000".to_owned(),
    }
}

/// Covers `window` with the dropper; `done` is called with the picked colour.
pub fn start<C>(window: &C, done: impl Fn(String) + 'static)
where
    C: ComponentHandle + 'static,
    for<'a> Dropper<'a>: slint::Global<'a, C>,
{
    let snapshot = match window.window().take_snapshot() {
        Ok(snapshot) => snapshot,
        Err(err) => {
            log::warn!("the colour dropper has no picture of the window: {err}");
            return;
        }
    };
    let (width, height) = (snapshot.width(), snapshot.height());
    let rgba = Rc::new(snapshot.as_bytes().to_vec());
    let dropper = window.global::<Dropper>();
    dropper.set_shot(slint::Image::from_rgba8(snapshot));
    dropper.set_shot_w(width as i32);
    dropper.set_shot_h(height as i32);
    dropper.on_hex_at({
        let rgba = rgba.clone();
        move |x, y| hex_at(&rgba, width, x, y).into()
    });
    dropper.on_colour_at({
        let rgba = rgba.clone();
        move |x, y| {
            let at = (y.max(0) as usize * width as usize + x.max(0) as usize) * 4;
            match rgba.get(at..at + 3) {
                Some([r, g, b]) => slint::Color::from_rgb_u8(*r, *g, *b),
                _ => slint::Color::from_rgb_u8(0, 0, 0),
            }
        }
    });
    let weak = window.as_weak();
    let close = move || {
        if let Some(window) = weak.upgrade() {
            window.global::<Dropper>().set_active(false);
        }
    };
    dropper.on_picked({
        let close = close.clone();
        move |x, y| {
            done(hex_at(&rgba, width, x, y));
            close();
        }
    });
    dropper.on_cancelled(close);
    dropper.set_active(true);
}
