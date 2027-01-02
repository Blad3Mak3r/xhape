use super::{
    MASKS_SIZE, Mask, Quad, SHADER, Sizing, VERTEX_SIZE, fit, fitted_quad, mask_bytes, placement,
    transformed, vertex_bytes, vertices,
};

#[test]
fn placement_should_size_the_picture_into_the_composition() {
    let (wide, full) = ((1920, 1080), (3840, 1080));
    assert_eq!(placement(Sizing::Stretch, wide, full), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(placement(Sizing::Fit, wide, full), [0.25, 0.0, 0.5, 1.0]);
    assert_eq!(
        placement(Sizing::None, (960, 540), full),
        [0.375, 0.25, 0.25, 0.5]
    );
    let fill = placement(Sizing::Fill, wide, full);
    assert_eq!((fill[0], fill[2]), (0.0, 1.0));
    assert!((fill[3] - 2.0).abs() < 1e-6 && (fill[1] + 0.5).abs() < 1e-6);
}

#[test]
fn transformed_should_scale_about_the_centre_and_move_it() {
    let place = [0.25, 0.0, 0.5, 1.0];
    assert_eq!(transformed(place, 1.0, [0.0, 0.0]), place);
    assert_eq!(transformed(place, 2.0, [0.0, 0.0]), [0.0, -0.5, 1.0, 2.0]);
    assert_eq!(
        transformed(place, 0.5, [0.25, -0.25]),
        [0.625, 0.0, 0.25, 0.5]
    );
}

#[test]
fn the_shader_should_parse_and_validate() {
    let module = naga::front::wgsl::parse_str(SHADER).expect("the shader parses");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .expect("the shader validates");
}

#[test]
fn the_shader_should_know_every_kind_of_step_and_size_the_uniform_as_the_program() {
    use super::{EFFECTS_BANK_LEN, EFFECTS_SIZE, effects};
    let kinds = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 20, 21, 22, 23, 24, 30, 31, 32,
        33, 34, 35, 36, 37, 38, 39, 40,
    ];
    for kind in kinds {
        assert!(SHADER.contains(&format!("kind == {kind}u")), "kind {kind}");
    }
    assert!(SHADER.contains(&format!("array<vec4f, {}>", effects::MAX_STEPS * 4)));
    assert!(SHADER.contains(&format!("array<Fx, {EFFECTS_BANK_LEN}>")));
    // A uniform binding holds 64 KiB at least on every GPU wgpu runs on by default.
    const { assert!(EFFECTS_SIZE <= 65_536) };
    assert_eq!(effects::FX_FLOATS * 4, 16 + 16 * 4 * effects::MAX_STEPS);
}

#[test]
fn fit_should_letterbox_a_wide_picture_and_pillarbox_a_tall_one() {
    assert_eq!(fit((1920, 1080), (1920, 1200)), (0.0, 60.0, 1920.0, 1080.0));
    assert_eq!(
        fit((1080, 1080), (1920, 1080)),
        (420.0, 0.0, 1080.0, 1080.0)
    );
    assert_eq!(fit((1280, 720), (1920, 1080)), (0.0, 0.0, 1920.0, 1080.0));
}

#[test]
fn a_rectangle_should_have_no_perspective() {
    let quad = fitted_quad((1080, 1080), (1920, 1080));
    assert_eq!(quad.corners[0], [420.0 / 1920.0, 0.0]);
    for v in vertices(&quad) {
        assert!((v.uvq[2] - 2.0).abs() < 1e-5, "{v:?}");
    }
}

#[test]
fn a_turned_input_should_sample_the_picture_turned_about_its_middle_in_pixels() {
    // A quarter turn of a 2:1 picture's whole rectangle: its top left corner goes where its top right was.
    let quad = Quad {
        input: [0.25, 0.25, 0.5, 0.5],
        rotation: 90.0,
        aspect: 2.0,
        corners: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        mesh: None,
        shape: None,
        soft: [0.0; 4],
        gamma: 1.0,
        source: None,
    };
    let v = vertices(&quad);
    let uv = |i: usize| [v[i].uvq[0] / v[i].uvq[2], v[i].uvq[1] / v[i].uvq[2]];
    // 0.5 x 0.5 of 2:1 is 1 x 0.5 units; turned it is 0.5 x 1 (0.25 x 1 of the picture) about (0.5, 0.5).
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
    assert!(near(uv(0), [0.625, 0.0]), "{:?}", uv(0));
    assert!(near(uv(2), [0.375, 1.0]), "{:?}", uv(2));
}

#[test]
fn a_trapezoid_should_weigh_its_wide_side_more() {
    // The top edge is half as wide as the bottom: the picture is seen leaning away.
    let quad = Quad {
        input: [0.0, 0.0, 1.0, 1.0],
        rotation: 0.0,
        aspect: 1.0,
        corners: [[0.25, 0.0], [0.75, 0.0], [1.0, 1.0], [0.0, 1.0]],
        mesh: None,
        shape: None,
        soft: [0.0; 4],
        gamma: 1.0,
        source: None,
    };
    let v = vertices(&quad);
    // The narrow top is far away: its corners (0, 1) weigh less than the bottom's (2, 3).
    assert!(v[0].uvq[2] < v[2].uvq[2]);
    // Divided out, every corner still samples its own corner of the picture.
    let uv = |i: usize| [v[i].uvq[0] / v[i].uvq[2], v[i].uvq[1] / v[i].uvq[2]];
    assert_eq!(
        (uv(0), uv(1), uv(2), uv(5)),
        ([0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0])
    );
}

#[test]
fn the_masks_should_fill_their_uniform_exactly() {
    let square = Mask {
        points: vec![[0.1, 0.1], [0.2, 0.1], [0.2, 0.2], [0.1, 0.2]],
        invert: true,
    };
    let line = Mask {
        points: vec![[0.0, 0.0], [1.0, 1.0]],
        invert: false,
    };
    let bytes = mask_bytes(&[line, square], (1920, 1080));
    assert_eq!(bytes.len() as u64, MASKS_SIZE);
    let float = |at: usize| f32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
    let int = |at: usize| u32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
    // A line is no shape: only the square is drawn, from the first point, inverted.
    assert_eq!((float(0), float(4), float(8)), (1920.0, 1080.0, 1.0));
    assert_eq!((int(16), int(20), int(24)), (0, 4, 1));
    assert_eq!(float(16 + 16 * 8 + 8), 0.2);
}

#[test]
fn a_vertex_should_carry_its_place_in_the_quad() {
    let quad = Quad {
        soft: [0.25, 0.0, 0.0, 2.0],
        gamma: 2.2,
        ..fitted_quad((1920, 1080), (1920, 1080))
    };
    let v = vertices(&quad);
    assert_eq!(
        [v[2].local[0] / v[2].uvq[2], v[2].local[1] / v[2].uvq[2]],
        [1.0, 1.0]
    );
    // A fade past the whole quad is cut to it.
    assert_eq!((v[0].soft, v[0].gamma), ([0.25, 0.0, 0.0, 1.0], 2.2));
    assert_eq!(vertex_bytes(&v).len(), 6 * 23 * 4);
    assert_eq!(VERTEX_SIZE, 23 * 4);
}

#[test]
fn a_lost_device_is_replaced_and_the_screen_draws_again() {
    use super::{Blend, Effects, Item, Picture, Pixels, Post, Screen, device_resets};
    use std::sync::atomic::Ordering;
    let Ok(mut screen) = Screen::offscreen() else {
        return;
    };
    assert!(!screen.device_lost());
    // The flag the device's lost callback sets.
    screen.lost.store(true, Ordering::Relaxed);
    assert!(screen.device_lost());
    let before = device_resets();
    screen.recover().unwrap();
    assert!(!screen.device_lost(), "a new device is not lost");
    assert!(device_resets() > before);
    let red = Picture {
        id: 1,
        width: 1,
        height: 1,
        pixels: Pixels::Rgba(&[255, 0, 0, 255]),
        graph: None,
        graph_effects: None,
        projection: None,
        place: [0.0, 0.0, 1.0, 1.0],
        opacity: 1.0,
        blend: Blend::Alpha,
        mixer: None,
        effects: Effects::default(),
        nearest: false,
    };
    let _ = screen.capture(&[Item::Picture(red)], (4, 4), &Post::default(), 1);
    let frame = screen.capture_finish().pop().unwrap();
    assert_eq!(&frame.rgba[..4], [255, 0, 0, 255]);
}

#[test]
fn a_surface_stays_lost_after_three_refreshes_in_a_row() {
    let mut run = super::LostRun::default();
    assert!(!run.lost());
    assert!(!run.lost());
    run.drawn();
    assert!(!run.lost(), "a drawn frame starts the count again");
    assert!(!run.lost());
    assert!(run.lost());
    assert!(run.lost());
}

#[test]
fn intel_gen7_should_match_only_intel_gen7() {
    for device in [0x0A26, 0x0D22, 0x0412, 0x0C02, 0x0166, 0x0F31] {
        assert!(super::intel_gen7(0x8086, device), "{device:#06x}");
    }
    assert!(!super::intel_gen7(0x8086, 0x0A84), "Broxton");
    assert!(!super::intel_gen7(0x8086, 0x1916), "Skylake");
    assert!(!super::intel_gen7(0x1002, 0x0A26), "AMD");
}

/// A picture "in a texture" whose copy is made on request, as a decoder's is.
#[derive(Debug)]
struct Fake(Option<std::sync::Arc<[u8]>>);

const FAKE: xhape_core::YuvFormat = xhape_core::YuvFormat {
    wide: false,
    every_row: false,
    matrix: xhape_core::YuvMatrix::Bt709,
    range: xhape_core::YuvRange::Full,
};

impl xhape_core::SharedPicture for Fake {
    fn handle(&self) -> isize {
        0
    }
    fn key(&self) -> u64 {
        1
    }
    fn adapter_luid(&self) -> u64 {
        0
    }
    fn texture_size(&self) -> (u32, u32, u32) {
        (2, 2, 1)
    }
    fn array_layer(&self) -> u32 {
        0
    }
    fn format(&self) -> xhape_core::SharedFormat {
        xhape_core::SharedFormat::Yuv(FAKE)
    }
    fn planes(&self) -> Option<std::sync::Arc<[u8]>> {
        self.0.clone()
    }
}

#[test]
fn a_shared_picture_should_read_as_its_copy_and_as_black_without_one() {
    use super::Pixels;
    let planes: std::sync::Arc<[u8]> = vec![200, 200, 200, 200, 128, 128].into();
    let shared: std::sync::Arc<dyn xhape_core::SharedPicture> =
        std::sync::Arc::new(Fake(Some(planes.clone())));
    let pixels = Pixels::Shared(&shared);
    assert!(pixels.fits(2, 2) && pixels.blocks().is_none());
    let want = Pixels::Yuv(&planes, FAKE).rgba(2, 2);
    assert_eq!(pixels.rgba(2, 2), want);
    assert_eq!(pixels.rgba_in(2, 2, &mut Vec::new()), &want[..]);
    let lost: std::sync::Arc<dyn xhape_core::SharedPicture> = std::sync::Arc::new(Fake(None));
    assert_eq!(Pixels::Shared(&lost).rgba(2, 1), vec![0; 8]);
}

#[test]
fn slanted_edges_are_smooth_and_two_slices_that_share_one_leave_no_line() {
    use super::{Blend, Effects, Item, Picture, Pixels, Post, Quad, Screen, fitted_quad};
    let Ok(mut screen) = Screen::offscreen() else {
        return;
    };
    let size = (64, 64);
    let quad = |corners| Quad {
        corners,
        ..fitted_quad(size, size)
    };
    let left = quad([[0.0, 0.0], [0.3, 0.0], [0.6, 1.0], [0.0, 1.0]]);
    let right = quad([[0.3, 0.0], [1.0, 0.0], [1.0, 1.0], [0.6, 1.0]]);
    for transparent in [false, true] {
        screen.set_transparent(transparent);
        let mut drawn = |quads: &[Quad]| {
            let white = Picture {
                id: 1,
                width: 1,
                height: 1,
                pixels: Pixels::Rgba(&[255; 4]),
                graph: None,
                graph_effects: None,
                projection: None,
                place: [0.0, 0.0, 1.0, 1.0],
                opacity: 1.0,
                blend: Blend::Alpha,
                mixer: None,
                effects: Effects::default(),
                nearest: false,
            };
            let items = [Item::Picture(white)];
            let _ = screen.capture_through(&items, size, quads, &[], &Post::default(), 1);
            let frame = screen.capture_finish().pop().unwrap();
            // What is clear keeps the colour of the slice beside it.
            let channel = if transparent { 3 } else { 0 };
            let light = frame.rgba.iter().skip(channel).step_by(4);
            light.copied().collect::<Vec<u8>>()
        };
        let between = |light: &[u8]| light.iter().filter(|v| (20..236).contains(*v)).count();
        let alone = drawn(std::slice::from_ref(&left));
        assert!(
            between(&alone) > 30,
            "{transparent}: {} between",
            between(&alone)
        );
        assert_eq!((alone[32 * 64], alone[32 * 64 + 63]), (255, 0));
        let both = drawn(&[left.clone(), right.clone()]);
        assert!(both.iter().all(|v| *v >= 254), "a line between the slices");
        // An upright edge stays as sharp as it was.
        let upright = drawn(&[quad([[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]])]);
        assert_eq!(between(&upright), 0);
    }
}

#[test]
fn a_quad_that_moves_is_drawn_where_it_went_and_one_that_stays_is_kept() {
    use super::{Post, Quad, Screen, fitted_quad};
    let Ok(mut screen) = Screen::offscreen() else {
        return;
    };
    let size = (64, 64);
    let quad = |right: f32| Quad {
        corners: [[0.0, 0.0], [right, 0.0], [right, 1.0], [0.0, 1.0]],
        ..fitted_quad(size, size)
    };
    let white = || {
        crate::Item::Picture(crate::Picture {
            id: 1,
            width: 1,
            height: 1,
            pixels: crate::Pixels::Rgba(&[255; 4]),
            graph: None,
            graph_effects: None,
            projection: None,
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: crate::Effects::default(),
            nearest: false,
        })
    };
    let mut lit = |right: f32| {
        let _ = screen.capture_through(&[white()], size, &[quad(right)], &[], &Post::default(), 1);
        let frame = screen.capture_finish().pop().unwrap();
        frame.rgba.chunks(4).filter(|p| p[0] > 200).count()
    };
    let (half, whole) = (64 * 32, 64 * 64);
    assert_eq!(
        [0.5, 0.5, 1.0, 0.5].map(&mut lit),
        [half, half, whole, half]
    );
}
