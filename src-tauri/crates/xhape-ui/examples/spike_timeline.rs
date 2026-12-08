//! Spike 1: 16 tracks x 2,000 clips, (a) every clip an element vs (b) the model culled in Rust.
//! `cargo run -p xhape-ui --example spike_timeline --release` (XSPIKE=gpu under xvfb for the GPU backend).

mod spike_common;

use std::rc::Rc;

use slint::{Color, Model, ModelRc, VecModel};
use spike_common::{phase, run, tile};

slint::slint! {
    #[edition = "1.19"]
    export { TimelineAll, TimelineCulled, Clip, TrackClips, Vis } from "ui/spike/timeline.slint";
}

const TRACKS: usize = 16;
const CLIPS: usize = 2000;
const VIEW_W: f32 = 1600.0;
const SLOT: usize = 256;

fn clips(tiles: &[slint::Image]) -> Vec<Vec<Clip>> {
    (0..TRACKS)
        .map(|t| {
            (0..CLIPS)
                .map(|i| Clip {
                    start: (i * 10 + t) as f32,
                    dur: 8.0,
                    label: format!("Clip {i}").into(),
                    color: Color::from_rgb_u8((40 + t * 12) as u8, 90, (200 - t * 8) as u8),
                    tile: tiles[(i + t) % tiles.len()].clone(),
                })
                .collect()
        })
        .collect()
}

/// The clips of every track that meet [scroll, scroll + view]; binary search per track, pixels computed here.
fn visible(
    data: &[Vec<Clip>],
    scroll: f32,
    zoom: f32,
    rel: bool,
    mut put: impl FnMut(usize, usize, Vis),
) {
    let end = scroll + VIEW_W / zoom;
    for (t, track) in data.iter().enumerate() {
        let lo = track.partition_point(|c| c.start + c.dur < scroll);
        let hi = track.partition_point(|c| c.start < end);
        for (i, c) in track.iter().enumerate().take(hi).skip(lo) {
            put(
                t,
                i,
                Vis {
                    x: (c.start - if rel { scroll } else { 0.0 }) * zoom,
                    y: t as f32 * 50.0,
                    w: c.dur * zoom,
                    label: c.label.clone(),
                    color: c.color,
                    tile: c.tile.clone(),
                    show: true,
                },
            );
        }
    }
}

fn sweep(i: usize) -> f32 {
    (i as f32 * 7.0) % 18000.0
}

fn zoom_sweep(i: usize) -> f32 {
    0.8 + 7.2 * (1.0 + (i as f32 * 0.05).sin()) / 2.0
}

fn main() {
    spike_common::init();
    let tiles: Vec<_> = (0..8).map(|s| tile(128, 32, s)).collect();
    let data = Rc::new(clips(&tiles));
    let (zin, zout) = (8.0f32, 0.8f32);

    // (a)
    let all = TimelineAll::new().unwrap();
    all.set_tracks(ModelRc::new(VecModel::from(
        data.iter()
            .map(|c| TrackClips {
                clips: ModelRc::new(VecModel::from(c.clone())),
            })
            .collect::<Vec<_>>(),
    )));
    all.set_zoom(zin);
    let (a, b, c) = (all.as_weak(), all.as_weak(), all.as_weak());
    spike_common::run(
        &all,
        1600,
        800,
        vec![
            phase(
                "a all: scroll, zoom in (~20 visible/track)",
                4.0,
                move |i| {
                    a.unwrap().set_zoom(zin);
                    a.unwrap().set_scroll(sweep(i));
                },
            ),
            phase(
                "a all: scroll, zoom out (~200 visible/track)",
                4.0,
                move |i| {
                    b.unwrap().set_zoom(zout);
                    b.unwrap().set_scroll(sweep(i));
                },
            ),
            phase("a all: zoom sweep", 4.0, move |i| {
                c.unwrap().set_scroll(5000.0);
                c.unwrap().set_zoom(zoom_sweep(i));
            }),
        ],
    );
    drop(all);

    // (b1) the model is replaced on every scroll
    let culled = TimelineCulled::new().unwrap();
    let model = Rc::new(VecModel::<Vis>::default());
    culled.set_clips(ModelRc::from(model.clone()));
    let step = |model: Rc<VecModel<Vis>>, data: Rc<Vec<Vec<Clip>>>, zoom: f32, zs: bool| {
        move |i: usize| {
            let (scroll, zoom) = if zs {
                (5000.0, zoom_sweep(i))
            } else {
                (sweep(i), zoom)
            };
            let mut v = Vec::new();
            visible(&data, scroll, zoom, true, |_, _, vis| v.push(vis));
            model.set_vec(v);
        }
    };
    let b1 = vec![
        phase(
            "b1 culled, set_vec: scroll, zoom in",
            4.0,
            step(model.clone(), data.clone(), zin, false),
        ),
        phase(
            "b1 culled, set_vec: scroll, zoom out",
            4.0,
            step(model.clone(), data.clone(), zout, false),
        ),
        phase(
            "b1 culled, set_vec: zoom sweep",
            4.0,
            step(model.clone(), data.clone(), zin, true),
        ),
    ];
    run(&culled, 1600, 800, b1);
    drop(culled);

    // (b2) a pool of rows: clip i of a track is always in slot i % SLOT, so a scroll only changes the rows
    // of the clips that enter or leave
    let culled = TimelineCulled::new().unwrap();
    let hidden = Vis {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        label: "".into(),
        color: Color::default(),
        tile: Default::default(),
        show: false,
    };
    let pool = Rc::new(VecModel::from(vec![hidden.clone(); TRACKS * SLOT]));
    culled.set_clips(ModelRc::from(pool.clone()));
    let seen = Rc::new(std::cell::RefCell::new(vec![usize::MAX; TRACKS * SLOT]));
    let last_zoom = Rc::new(std::cell::Cell::new(0.0f32));
    let weak = culled.as_weak();
    let step = |pool: Rc<VecModel<Vis>>, data: Rc<Vec<Vec<Clip>>>, zoom: f32, zs: bool| {
        let (seen, last_zoom, weak) = (seen.clone(), last_zoom.clone(), weak.clone());
        let hidden = hidden.clone();
        move |i: usize| {
            let (scroll, zoom) = if zs {
                (5000.0, zoom_sweep(i))
            } else {
                (sweep(i), zoom)
            };
            let mut now = vec![usize::MAX; TRACKS * SLOT];
            let mut seen = seen.borrow_mut();
            let zoomed = last_zoom.replace(zoom) != zoom;
            visible(&data, scroll, zoom, false, |t, ci, vis| {
                let slot = t * SLOT + ci % SLOT;
                now[slot] = ci;
                // only the clips that enter are written (all of them when the zoom changed)
                if zoomed || seen[slot] != ci {
                    pool.set_row_data(slot, vis);
                }
            });
            weak.unwrap().set_scroll_px(scroll * zoom);
            for (slot, n) in now.iter().enumerate() {
                if *n == usize::MAX && seen[slot] != usize::MAX {
                    pool.set_row_data(slot, hidden.clone());
                }
            }
            *seen = now;
        }
    };
    let b2 = vec![
        phase(
            "b2 culled, pool: scroll, zoom in",
            4.0,
            step(pool.clone(), data.clone(), zin, false),
        ),
        phase(
            "b2 culled, pool: scroll, zoom out",
            4.0,
            step(pool.clone(), data.clone(), zout, false),
        ),
        phase(
            "b2 culled, pool: zoom sweep",
            4.0,
            step(pool.clone(), data.clone(), zin, true),
        ),
    ];
    run(&culled, 1600, 800, b2);
    println!("pool rows: {}", pool.row_count());
}
