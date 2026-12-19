//! The colour dropper: the screen under `origin` is captured once, shown whole in a window of its own and a pixel of
//! it is picked. What the pick means is the caller's: it is given `#rrggbb`.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, Image, PhysicalPosition, Rgba8Pixel, SharedPixelBuffer};

use crate::EyedropperWindow;

thread_local! {
    /// The window while it is open, so it lives until a pick or Escape.
    static OPEN: RefCell<Option<EyedropperWindow>> = const { RefCell::new(None) };
}

/// `#rrggbb` of the pixel `(x, y)` of `rgba`, which is `width` pixels wide.
fn hex_at(rgba: &[u8], width: u32, x: i32, y: i32) -> String {
    let at =
        (usize::try_from(y).unwrap_or(0) * width as usize + usize::try_from(x).unwrap_or(0)) * 4;
    match rgba.get(at..at + 3) {
        Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "#000000".to_owned(),
    }
}

/// Opens the dropper over the screen that holds `origin`; `done` is called with the picked colour.
pub fn start(origin: &slint::Window, done: impl Fn(String) + 'static) {
    let size = origin.size();
    let at = origin.position();
    let centre_x = at.x + i32::try_from(size.width / 2).unwrap_or(0);
    let centre_y = at.y + i32::try_from(size.height / 2).unwrap_or(0);
    let Some(shot) = xhape_app::screen::grab(centre_x, centre_y) else {
        log::warn!("the colour dropper has no screen to pick from");
        return;
    };
    let window = match EyedropperWindow::new() {
        Ok(window) => window,
        Err(err) => {
            log::error!("the colour dropper did not open: {err}");
            return;
        }
    };
    crate::apply_theme!(window);
    let (width, height) = (shot.width, shot.height);
    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&shot.rgba, width, height);
    window.set_shot(Image::from_rgba8(pixels));
    window.set_shot_w(width as i32);
    window.set_shot_h(height as i32);
    let rgba = Rc::new(shot.rgba);
    window.on_hex_at({
        let rgba = rgba.clone();
        move |x, y| hex_at(&rgba, width, x, y).into()
    });
    window.on_colour_at({
        let rgba = rgba.clone();
        move |x, y| {
            let at = (y.max(0) as usize * width as usize + x.max(0) as usize) * 4;
            match rgba.get(at..at + 3) {
                Some([r, g, b]) => slint::Color::from_rgb_u8(*r, *g, *b),
                _ => slint::Color::from_rgb_u8(0, 0, 0),
            }
        }
    });
    window.on_picked(move |x, y| {
        done(hex_at(&rgba, width, x, y));
        close();
    });
    window.on_cancelled(close);
    window.window().on_close_requested(|| {
        close();
        slint::CloseRequestResponse::HideWindow
    });
    window
        .window()
        .set_position(PhysicalPosition::new(shot.x, shot.y));
    if let Err(err) = window.show() {
        log::error!("the colour dropper did not show: {err}");
        return;
    }
    window.window().set_fullscreen(true);
    OPEN.with(|open| *open.borrow_mut() = Some(window));
}

fn close() {
    // Dropped from an event queue turn, not from inside its own callback.
    slint::invoke_from_event_loop(|| {
        OPEN.with(|open| {
            if let Some(window) = open.borrow_mut().take() {
                let _ = window.hide();
            }
        });
    })
    .ok();
}
