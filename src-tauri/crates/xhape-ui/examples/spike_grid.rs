//! Spike 2: the clip grid, 8 layers x 64 (then 512) columns, scrolled; 50 cells change state or thumbnail per frame.

mod spike_common;

use std::rc::Rc;

use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use spike_common::{phase, run};

slint::slint! {
    #[edition = "1.19"]
    export { Grid, Cell } from "ui/spike/grid.slint";
}

/// A 120 x 68 picture, as a decoded thumbnail would be.
fn thumb(seed: u32) -> Image {
    let (w, h) = (120u32, 68u32);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        *p = Rgba8Pixel {
            r: (x * 2 + seed * 9) as u8,
            g: (y * 3) as u8,
            b: (seed * 31) as u8,
            a: 255,
        };
    }
    Image::from_rgba8(buf)
}

fn cells(cols: usize, thumbs: &[Image]) -> Vec<Cell> {
    (0..8 * cols)
        .map(|i| Cell {
            thumb: thumbs[i % thumbs.len()].clone(),
            state: (i % 5 == 0) as i32,
            name: format!("Clip {i}").into(),
        })
        .collect()
}

fn main() {
    spike_common::init();
    let thumbs: Vec<_> = (0..16).map(thumb).collect();
    let win = Grid::new().unwrap();
    let model = Rc::new(VecModel::from(cells(64, &thumbs)));
    win.set_cells(ModelRc::from(model.clone()));
    win.set_cols(64);
    let (w1, w2, w3, w4) = (win.as_weak(), win.as_weak(), win.as_weak(), win.as_weak());
    let (m2, m3, m4) = (model.clone(), model.clone(), model.clone());
    let t3 = thumbs.clone();
    let scroll = |i: usize, span: f32| (i as f32 * 9.0) % span;
    run(
        &win,
        1600,
        600,
        vec![
            phase("grid 8x64: scroll", 4.0, move |i| {
                w1.unwrap().set_scroll_x(scroll(i, 6000.0));
            }),
            phase(
                "grid 8x64: scroll + 50 state changes/frame",
                4.0,
                move |i| {
                    w2.unwrap().set_scroll_x(scroll(i, 6000.0));
                    for k in 0..50 {
                        let row = (i * 50 + k * 7) % m2.row_count();
                        let mut c = m2.row_data(row).unwrap();
                        c.state = (c.state + 1) % 4;
                        m2.set_row_data(row, c);
                    }
                },
            ),
            phase(
                "grid 8x64: scroll + 50 new thumbnails/frame",
                4.0,
                move |i| {
                    w3.unwrap().set_scroll_x(scroll(i, 6000.0));
                    for k in 0..50 {
                        let row = (i * 50 + k * 7) % m3.row_count();
                        let mut c = m3.row_data(row).unwrap();
                        c.thumb = thumb((i + k) as u32);
                        c.state = 1;
                        m3.set_row_data(row, c);
                    }
                },
            ),
            phase("grid 8x512 (4096 cells): scroll + 50 states", 4.0, {
                let big = Rc::new(VecModel::from(cells(512, &t3)));
                let mut first = true;
                move |i| {
                    let w = w4.unwrap();
                    if first {
                        first = false;
                        w.set_cols(512);
                        w.set_cells(ModelRc::from(big.clone()));
                    }
                    w.set_scroll_x(scroll(i, 60000.0));
                    for k in 0..50 {
                        let row = (i * 50 + k * 7) % big.row_count();
                        let mut c = big.row_data(row).unwrap();
                        c.state = (c.state + 1) % 4;
                        big.set_row_data(row, c);
                    }
                    let _ = &m4;
                }
            }),
        ],
    );
}
