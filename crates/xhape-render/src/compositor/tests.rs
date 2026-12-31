use std::time::Instant;

use super::*;
use crate::{Blend, Item, Mask, Picture, Pixels, Post, Quad, Time, fitted_quad};
use xhape_project::vj::{Effect, EffectKind};
use xhape_project::vj_effects::FeedbackBlend;

/// Held by each test that shares: they run in one process, where they would share one composition.
static ALONE: Mutex<()> = Mutex::new(());

pub(crate) fn alone() -> MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pictures of `size` that change with `frame`, one for each blend.
fn pixels(frame: u64, size: (u32, u32)) -> Vec<Vec<u8>> {
    (0..3u64)
        .map(|layer| {
            (0..u64::from(size.0) * u64::from(size.1))
                .flat_map(|at| {
                    let value = at * (layer + 3) + frame * 37;
                    [value as u8, (value / 7) as u8, (value / 91) as u8, 200]
                })
                .collect()
        })
        .collect()
}

fn items(frame: u64, size: (u32, u32), pixels: &[Vec<u8>]) -> Vec<Item<'_>> {
    let blends = [Blend::Alpha, Blend::Screen, Blend::Difference];
    let pictures = pixels
        .iter()
        .zip(blends)
        .enumerate()
        .map(|(layer, (pixels, blend))| Picture {
            id: frame * 8 + layer as u64 + 1,
            width: size.0,
            height: size.1,
            pixels: Pixels::Rgba(pixels),
            place: [0.0, 0.0, 1.0, 1.0],
            projection: None,
            opacity: 0.8,
            blend,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            nearest: false,
        })
        .collect::<Vec<_>>();
    // The last layer is a route too, for a slice to cut.
    let route = Item::Route {
        index: 0,
        pictures: vec![pictures[2]],
        mask: None,
        opacity: 1.0,
        transition: None,
    };
    std::iter::once(route)
        .chain(pictures.into_iter().map(Item::Picture))
        .collect()
}

/// A composition whose frames depend on the ones before.
fn post(frame: u64) -> Post {
    let effect = |kind| Effect {
        id: "e".into(),
        bypass: false,
        solo: false,
        modulation: Default::default(),
        kind,
    };
    let feedback = effect(EffectKind::Feedback {
        amount: 0.7,
        zoom: 1.1,
        rotate: 5.0,
        x: 0.0,
        y: 0.0,
        hue: 20.0,
        blend: FeedbackBlend::Add,
    });
    let bloom = effect(EffectKind::Bloom {
        threshold: 0.3,
        intensity: 0.5,
        radius: 1.0,
    });
    let time = Time {
        seconds: frame as f64 / 60.0,
        beats: frame as f64 / 30.0,
    };
    Post::new(&[feedback, bloom], time, 1.0 / 60.0)
}

/// What the screens show: the whole, a leaning slice with a soft edge, and the route.
fn mappings(size: (u32, u32)) -> Vec<(Vec<Quad>, Vec<Mask>)> {
    let whole = fitted_quad(size, size);
    let leaning = Quad {
        input: [0.25, 0.0, 0.5, 1.0],
        corners: [[0.1, 0.0], [0.9, 0.1], [1.0, 1.0], [0.0, 0.9]],
        soft: [0.2, 0.0, 0.0, 0.0],
        ..whole.clone()
    };
    let route = Quad {
        source: Some(0),
        ..whole
    };
    let mask = Mask {
        points: vec![[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]],
        invert: false,
    };
    vec![
        (vec![], vec![]),
        (vec![leaning], vec![mask]),
        (vec![route], vec![]),
    ]
}

fn screens(count: usize, make: fn() -> Result<Screen, RenderError>) -> Option<Vec<Screen>> {
    let screens: Result<Vec<_>, _> = (0..count).map(|_| make()).collect();
    if screens.is_err() {
        eprintln!("no graphics adapter: GPU part skipped");
    }
    screens.ok()
}

/// `frames` of the show on each screen, `[frame][screen]`, telling them the frame when `sharing`.
fn play(screens: &mut [Screen], frames: u64, size: (u32, u32), sharing: bool) -> Vec<Vec<Vec<u8>>> {
    let mappings = mappings(size);
    (0..frames)
        .map(|frame| {
            let pixels = pixels(frame, size);
            let (items, post) = (items(frame, size, &pixels), post(frame));
            let shown = screens.iter_mut().zip(mappings.iter().cycle());
            shown
                .map(|(screen, (quads, masks))| {
                    if sharing {
                        screen.show_frame(FrameId {
                            show: 1,
                            count: frame,
                        });
                    }
                    let mut done = screen.capture_through(&items, size, quads, masks, &post, frame);
                    done.extend(screen.capture_finish());
                    assert_eq!(screen.errors().lock().unwrap().take(), None);
                    done.pop().expect("a picture").rgba
                })
                .collect()
        })
        .collect()
}

#[test]
fn screens_should_show_from_one_composition_what_each_draws_alone() {
    let _alone = alone();
    let size = (64, 36);
    let Some(mut alone) = screens(3, Screen::offscreen) else {
        return;
    };
    let mut sharing = screens(3, Screen::offscreen_sharing).expect("the adapter is there");
    if !sharing.iter().all(Screen::is_sharing) {
        eprintln!("the screens of this backend do not share: skipped");
        return;
    }
    let expected = play(&mut alone, 6, size, false);
    let shown = play(&mut sharing, 6, size, true);
    for (frame, (expected, shown)) in expected.iter().zip(&shown).enumerate() {
        for (screen, (expected, shown)) in expected.iter().zip(shown).enumerate() {
            assert!(expected.iter().any(|&byte| byte > 60), "a picture");
            assert!(expected == shown, "frame {frame}, screen {screen}");
        }
    }
    let count = |screens: &mut [Screen]| {
        let mut stats = crate::DrawStats::default();
        for screen in screens {
            stats.add(&screen.take_stats());
        }
        (stats.compositions, stats.uploads)
    };
    assert_eq!(count(&mut alone), (18, 72), "one each");
    assert_eq!(count(&mut sharing), (6, 24), "one for all");
}

#[test]
fn a_screen_should_go_back_to_its_own_composition_and_never_to_an_older_frame() {
    let _alone = alone();
    let size = (32, 18);
    let Some(mut screens) = screens(2, Screen::offscreen_sharing) else {
        return;
    };
    if !screens.iter().all(Screen::is_sharing) {
        return;
    }
    let sources: Vec<_> = (0..3).map(|frame| pixels(frame, size)).collect();
    let mut draw = |screen: usize, frame: u64, id: Option<(u64, u64)>| {
        let screen = &mut screens[screen];
        if let Some((show, count)) = id {
            screen.show_frame(FrameId { show, count });
        }
        let items = items(frame, size, &sources[frame as usize]);
        screen.capture(&items, size, &Post::default(), frame);
        screen.capture_finish().pop().expect("a picture").rgba
    };
    let first = draw(0, 0, Some((1, 1)));
    let second = draw(0, 1, Some((1, 2)));
    assert_ne!(first, second);
    assert_eq!(draw(1, 0, Some((1, 1))), second, "the later one is there");
    assert_eq!(draw(1, 0, Some((2, 1))), first, "of another project state");
    assert_eq!(draw(1, 2, None), draw(0, 2, Some((2, 2))), "its own");
    assert_eq!(draw(0, 1, Some((2, 2))), draw(1, 2, None));
}

#[test]
fn the_screens_of_a_lost_device_should_share_the_new_one() {
    let _alone = alone();
    let size = (32, 18);
    let Some(mut screens) = screens(2, Screen::offscreen_sharing) else {
        return;
    };
    if !screens.iter().all(Screen::is_sharing) {
        return;
    }
    let before = play(&mut screens, 1, size, true);
    let errors = screens[0].errors();
    screens[0]
        .lost
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(screens.iter().all(Screen::device_lost), "one device");
    for screen in &mut screens {
        screen.recover().expect("a new device");
        assert!(!screen.device_lost() && Arc::ptr_eq(&screen.errors(), &errors));
    }
    let [one, two] = [0, 1].map(|at: usize| screens[at].compositor.clone().expect("sharing"));
    assert!(Arc::ptr_eq(&one, &two));
    let after = play(&mut screens, 1, size, true);
    assert!(after == before, "the same pictures");
}

#[test]
fn a_composition_that_panicked_should_not_be_taken_by_the_next_screen() {
    let _alone = alone();
    let Some(screens) = screens(1, Screen::offscreen_sharing) else {
        return;
    };
    let Some(broken) = screens[0].compositor.clone() else {
        return;
    };
    let drawing = Arc::clone(&broken);
    let panicked = std::thread::spawn(move || {
        let _composer = drawing.lock();
        panic!("halfway through a frame, as the test wants");
    });
    assert!(panicked.join().is_err());

    let next = Screen::offscreen_sharing().expect("another screen");
    let next = next.compositor.expect("sharing");
    assert!(!Arc::ptr_eq(&next, &broken));
}

/// Prints what a frame of the show costs on 1 to 4 screens, each with its own composition and
/// all with one: `cargo test --release -p xhape-render composition_costs -- --ignored --nocapture`
#[test]
#[ignore = "a measure, to be run on a real GPU"]
fn composition_costs() {
    let _alone = alone();
    let size = (1920, 1080);
    let sources: Vec<_> = (0..4).map(|frame| pixels(frame, size)).collect();
    let frames = 8;
    for (name, sharing) in [("own", false), ("one", true)] {
        for count in 1..=4 {
            let make = if sharing {
                Screen::offscreen_sharing
            } else {
                Screen::offscreen
            };
            let opening = Instant::now();
            let mut screens = screens(count, make).expect("a graphics adapter");
            let opening = opening.elapsed();
            let targets: Vec<_> = screens
                .iter()
                .map(|screen| crate::monitor_texture(&screen.device, size))
                .collect();
            let mut draw = |frame: u64| {
                let pixels = &sources[frame as usize % sources.len()];
                let (items, post) = (items(frame, size, pixels), post(frame));
                for (screen, target) in screens.iter_mut().zip(&targets) {
                    if sharing {
                        screen.show_frame(FrameId {
                            show: 1,
                            count: frame,
                        });
                    }
                    assert!(screen.render_to(&items, size, &post, target));
                }
                for screen in &screens {
                    let _ = screen.device.poll(wgpu::PollType::wait_indefinitely());
                }
            };
            draw(0);
            let started = Instant::now();
            for frame in 1..=frames {
                draw(frame);
            }
            let each = started.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            let mut stats = crate::DrawStats::default();
            for screen in &mut screens {
                stats.add(&screen.take_stats());
            }
            println!(
                "{name} composition, {count} screens on {}: {each:.2} ms a frame, {:.0} MB uploaded a frame, opened in {} ms",
                screens[0].adapter().backend,
                stats.upload_bytes as f64 / 1e6 / (frames + 1) as f64,
                opening.as_millis(),
            );
        }
    }
}
