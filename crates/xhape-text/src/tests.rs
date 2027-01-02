use super::*;

fn block(text: &str) -> Block<'_> {
    Block {
        text,
        family: BUNDLED_FAMILY,
        style: "Regular",
        size: 40.0,
        colour: [255, 128, 0],
        opacity: 1.0,
        align: Align::Center,
        centre: [100.0, 50.0],
        rotation: 0.0,
        tracking: 0.0,
        leading: 0.0,
        fixed_digits: false,
    }
}

fn draw(block: &Block<'_>) -> Vec<u8> {
    // The bundled face, so the test needs no font of the machine.
    rasterise_with(&bundled(400), block, 200, 100)
}

/// The columns (first, last) with any glyph, over the rows from `from` to `to`.
fn extent(picture: &[u8], rows: std::ops::Range<usize>) -> Option<(usize, usize)> {
    let lit = |x: usize| rows.clone().any(|y| picture[(y * 200 + x) * 4 + 3] > 0);
    let first = (0..200).find(|&x| lit(x))?;
    Some((first, (0..200).rev().find(|&x| lit(x))?))
}

fn covered(picture: &[u8]) -> usize {
    picture.chunks(4).filter(|p| p[3] > 0).count()
}

#[test]
fn the_bundled_font_should_draw_accents_and_keep_the_colour_everywhere() {
    let picture = draw(&block("Canción"));
    assert_eq!(picture.len(), 200 * 100 * 4);
    assert!(covered(&picture) > 200, "some glyphs");
    assert!(picture.chunks(4).all(|p| p[..3] == [255, 128, 0]));
    let plain = draw(&block("Cancion"));
    assert_ne!(picture, plain, "the accent is drawn");
}

#[test]
fn different_text_should_draw_different_pixels() {
    assert_ne!(draw(&block("one")), draw(&block("two")));
    assert_eq!(
        draw(&block("one")),
        draw(&block("one")),
        "and the same text the same"
    );
}

#[test]
fn empty_text_and_no_opacity_should_draw_nothing() {
    assert_eq!(covered(&draw(&block(" \n "))), 0);
    let mut clear = block("text");
    clear.opacity = 0.0;
    assert_eq!(covered(&draw(&clear)), 0);
}

#[test]
fn align_should_move_the_short_line_against_the_long_one() {
    let text = "WWWWWWWW\nii";
    // The second line is in the lower half of the block, below the centre row of 50.
    let lower = 50..100;
    let small = |align| Block {
        size: 16.0,
        align,
        ..block(text)
    };
    let (left, centre, right) = (
        small(Align::Left),
        small(Align::Center),
        small(Align::Right),
    );
    let first = |b: &Block<'_>| extent(&draw(b), lower.clone()).unwrap().0;
    let (l, c, r) = (first(&left), first(&centre), first(&right));
    assert!(l < c && c < r, "{l} {c} {r}");
}

#[test]
fn position_and_size_should_move_and_grow_the_block() {
    let mut moved = block("W");
    moved.centre = [150.0, 50.0];
    let (a, b) = (
        extent(&draw(&block("W")), 0..100).unwrap(),
        extent(&draw(&moved), 0..100).unwrap(),
    );
    assert!(b.0 > a.0 + 40, "{a:?} {b:?}");
    let mut big = block("W");
    big.size = 80.0;
    assert!(covered(&draw(&big)) > covered(&draw(&block("W"))) * 2);
}

#[test]
fn tracking_should_widen_a_line_and_leading_should_tall_the_block() {
    let mut wide = block("WWW");
    wide.tracking = 0.5;
    let (a, b) = (
        extent(&draw(&block("WWW")), 0..100).unwrap(),
        extent(&draw(&wide), 0..100).unwrap(),
    );
    assert!(b.1 - b.0 > a.1 - a.0 + 20);
    let rows = |picture: &[u8]| {
        let lit: Vec<usize> = (0..100)
            .filter(|&y| (0..200).any(|x| picture[(y * 200 + x) * 4 + 3] > 0))
            .collect();
        lit.last().unwrap() - lit.first().unwrap()
    };
    let two = Block {
        size: 16.0,
        ..block("W\nW")
    };
    let loose = Block {
        leading: 0.5,
        ..two.clone()
    };
    assert!(rows(&draw(&loose)) > rows(&draw(&two)) + 5);
}

#[test]
fn rotation_should_turn_a_wide_block_tall() {
    let mut turned = block("WWWWWW");
    turned.rotation = 90.0;
    let flat = draw(&block("WWWWWW"));
    let upright = draw(&turned);
    let width = |p: &[u8]| {
        let (a, b) = extent(p, 0..100).unwrap();
        b - a
    };
    assert!(width(&upright) < width(&flat) / 2);
}

#[test]
fn a_missing_family_should_fall_back_to_the_bundled_font() {
    let font = font("No Such Family 7", "Bold");
    assert!(font.has('A'));
    assert!(families().iter().any(|f| f.name == BUNDLED_FAMILY));
}

fn width_of(text: &str, tracking: f32) -> f32 {
    let face = bundled(400);
    layout_line(&face, (400, Style::Normal), 100.0, text, tracking, false).width
}

#[test]
fn shaping_should_kern_pairs_the_font_kerns_in_gpos() {
    let (pair, apart) = (width_of("AV", 0.0), width_of("A", 0.0) + width_of("V", 0.0));
    assert!(pair < apart - 1.0, "{pair} is not under {apart}");
}

#[test]
fn tracking_should_still_widen_a_shaped_line() {
    let loose = width_of("AVA", 10.0);
    assert!(
        (loose - (width_of("AVA", 0.0) + 20.0)).abs() < 0.5,
        "{loose}"
    );
}

#[test]
fn fixed_digits_should_give_every_clock_the_same_width() {
    let face = bundled(700);
    let clock =
        |text, fixed| layout_line(&face, (700, Style::Normal), 100.0, text, 0.0, fixed).width;
    let (ones, eights) = ("00:11:11", "08:58:48");
    assert!(clock(eights, false) - clock(ones, false) > 1.0);
    assert!((clock(eights, true) - clock(ones, true)).abs() < 0.01);
}

#[test]
fn runs_should_split_where_the_face_changes_and_keep_joiners_with_what_they_follow() {
    let face = |c: char| u8::from(c.is_ascii());
    let runs = split_runs("ab\u{416}\u{200D}c", face);
    assert_eq!(runs, vec![(1, "ab"), (0, "\u{416}\u{200D}"), (1, "c")]);
    assert!(split_runs("", face).is_empty());
}

#[test]
fn a_character_no_font_has_should_not_stop_the_line_and_keep_the_others_in_place() {
    // A private use character: no face has it, so it draws as a blank or the face's own gap.
    let plain = width_of("AB", 0.0);
    let with = width_of("A\u{10FFFD}B", 0.0);
    assert!(with >= plain, "{with} {plain}");
    assert!(with < plain + 200.0, "{with} {plain}");
    let mut text = block("A\u{10FFFD}B \u{416}\u{2605}\u{1F389}");
    text.size = 20.0;
    assert!(covered(&draw(&text)) > 0);
}

#[test]
fn a_character_the_chosen_face_lacks_should_fall_through_to_a_face_that_has_it() {
    // The bundled subset is Latin only: Cyrillic is absent, so another face is looked for.
    let inter = bundled(400);
    assert!(!inter.has('\u{416}'));
    let found = face_for(&inter, (400, Style::Normal), '\u{416}');
    assert!(
        found.has('\u{416}') || Arc::ptr_eq(&found, &inter),
        "a face with it, or the chosen one when the machine has none"
    );
    assert!(width_of("\u{416}\u{416}", 0.0) >= 0.0);
}

#[test]
fn moving_and_fading_a_block_should_reuse_the_glyphs_it_drew() {
    let mut a = block("cached");
    let first = draw_block(&bundled(400), &a);
    a.centre = [10.0, 10.0];
    a.rotation = 30.0;
    a.opacity = 0.5;
    assert!(Arc::ptr_eq(&first, &draw_block(&bundled(400), &a)));
    a.size = 41.0;
    assert!(!Arc::ptr_eq(&first, &draw_block(&bundled(400), &a)));
}

#[test]
fn a_colour_tile_should_land_at_its_offset_and_keep_the_pixels_under_it_when_clear() {
    let tile = colour::Tile {
        x: -1,
        y: -1,
        w: 2,
        h: 1,
        rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
        room: None,
    };
    let mut canvas = vec![0u8; 4 * 3 * 4];
    canvas[(2 * 4 + 1) * 4..][..4].copy_from_slice(&[0, 9, 0, 255]);
    over(&mut canvas, (4, 3), &tile, 2, 2);
    // Tile origin (2, 2) minus (1, 1): the red pixel is at (1, 1), the clear one over (2, 1).
    assert_eq!(&canvas[(4 + 1) * 4..][..4], &[255, 0, 0, 255]);
    assert_eq!(&canvas[(2 * 4 + 1) * 4..][..4], &[0, 9, 0, 255]);
}

#[test]
fn style_names_should_read_back() {
    for (weight, style) in [
        (400, Style::Normal),
        (700, Style::Normal),
        (400, Style::Italic),
        (700, Style::Italic),
        (300, Style::Oblique),
    ] {
        assert_eq!(parse_style(&style_name(weight, style)), (weight, style));
    }
    assert_eq!(style_name(700, Style::Italic), "Bold Italic");
    assert_eq!(parse_style("nonsense"), (400, Style::Normal));
}

/// Columns (first, last) of the ink of `text` in a bitmap as wide as its own cover.
fn ink_columns(block: &Block<'_>) -> (usize, usize, usize) {
    let cover = draw_lines(
        &bundled(if block.style == "Bold" { 700 } else { 400 }),
        block,
    );
    let lit = |x: usize| (0..cover.height).any(|y| cover.ink.bytes[y * cover.width + x] > 0);
    let first = (0..cover.width).find(|&x| lit(x)).unwrap();
    let last = (0..cover.width).rev().find(|&x| lit(x)).unwrap();
    (first, last, cover.width)
}

#[test]
fn ink_should_stay_inside_the_bitmap_for_overhanging_glyphs() {
    for text in ["BEBA", "AVA", "W", "AVATAR", "fj"] {
        for tracking in [0.0, 0.1, -0.05] {
            for style in ["Regular", "Bold"] {
                let size = 300.0;
                let (first, last, width) = ink_columns(&Block {
                    size,
                    tracking,
                    style,
                    ..block(text)
                });
                assert!(
                    first >= 1 && last + 2 <= width,
                    "{text} {style} {tracking}: {first}..{last} of {width}"
                );
            }
        }
    }
}

#[test]
fn drawn_ink_should_match_the_measured_width() {
    // At tracking 0 the line is as wide as its advances: the ink is within a few percent of it.
    let b = Block {
        size: 300.0,
        ..block("BEBA")
    };
    let face = bundled(400);
    let measured = layout_line(&face, parse_style("Regular"), 300.0, "BEBA", 0.0, false).width;
    let (first, last, _) = ink_columns(&b);
    let ink = (last - first) as f32;
    assert!(
        (ink - measured).abs() < measured * 0.08,
        "ink {ink} vs measured {measured}"
    );
}

#[test]
fn letters_should_not_overlap_at_zero_tracking() {
    let face = bundled(400);
    let line = layout_line(&face, parse_style("Regular"), 300.0, "BEBA", 0.0, false);
    let boxes: Vec<(i64, i64)> = line
        .glyphs
        .iter()
        .map(|g| {
            let ink = outline::ink(&face, g.id, 300.0, [g.x, 0.0]).unwrap();
            (ink.left, ink.left + ink.width as i64)
        })
        .collect();
    for pair in boxes.windows(2) {
        assert!(pair[0].1 <= pair[1].0, "{pair:?}");
    }
}

/// `text` with each part `by` as `poses` says.
fn parts(text: &str, by: Part, poses: impl FnOnce(usize) -> Vec<Pose>) -> Vec<u8> {
    drawn_parts(&block(text), (200, 100), by, poses)
}

#[test]
fn a_block_should_be_cut_in_letters_words_and_lines_without_its_spaces() {
    let count = |by| {
        let mut found = 0;
        parts(" one  two\n\nthree", by, |n| {
            found = n;
            Vec::new()
        });
        found
    };
    assert_eq!(
        [Part::Letter, Part::Word, Part::Line, Part::Block].map(count),
        [11, 3, 2, 1]
    );
}

#[test]
fn parts_left_alone_should_be_drawn_where_the_block_is() {
    let whole = draw(&block("Hey"));
    let still = parts("Hey", Part::Letter, |n| vec![Pose::default(); n]);
    let ink = |pixels: &[u8]| {
        pixels
            .iter()
            .skip(3)
            .step_by(4)
            .map(|&a| u64::from(a))
            .sum::<u64>()
    };
    assert!(ink(&whole).abs_diff(ink(&still)) < ink(&whole) / 50);
    let apart = whole
        .iter()
        .zip(&still)
        .skip(3)
        .step_by(4)
        .filter(|(a, b)| a.abs_diff(**b) > 140)
        .count();
    assert!(apart < 5, "no more than half a pixel away: {apart}");
}

#[test]
fn a_part_should_move_fade_and_change_colour_by_itself() {
    let red = |moved: Pose| {
        parts("II", Part::Letter, |n| {
            assert_eq!(n, 2);
            vec![
                Pose {
                    opacity: 0.0,
                    ..Pose::default()
                },
                Pose {
                    colour: Some([255, 0, 0]),
                    ..moved
                },
            ]
        })
    };
    let top = |pixels: &[u8]| {
        let (at, lit) = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .find(|(_, p)| p[3] > 200)
            .unwrap();
        assert_eq!(lit[..3], [255, 0, 0]);
        at / 200
    };
    let still = top(&red(Pose::default()));
    let down = top(&red(Pose {
        shift: [0.0, 0.5],
        ..Pose::default()
    }));
    assert_eq!(down - still, 20, "half an em of 40");
    let small = top(&red(Pose {
        scale: [0.5, 0.5],
        ..Pose::default()
    }));
    assert!(small > still + 3, "it shrinks about its middle");
    let none = red(Pose {
        scale: [0.0, 1.0],
        ..Pose::default()
    });
    assert!(none.iter().skip(3).step_by(4).all(|&a| a == 0));
}

#[test]
fn a_sheet_should_hold_each_different_part_whole_in_a_cell_of_its_own() {
    let size = (320, 180);
    for (text, by, parts) in [
        ("banana", Part::Letter, 3),
        ("one two one", Part::Word, 2),
        ("one two\n\nthree", Part::Line, 2),
        ("one two\nthree", Part::Block, 1),
        // More than a sheet holds of the first, and one far wider than high.
        ("a bc def ghij klmno pqrstu", Part::Word, 6),
        ("a very very long line of text in a sheet", Part::Block, 1),
    ] {
        let sheet = sheet(&block(text), by, size).unwrap();
        let cells = (sheet.columns * sheet.rows) as usize;
        assert!(cells >= parts, "{text}");
        assert_eq!(sheet.rgba.len(), 320 * 180 * 4);
        let (wide, tall) = (320.0 / sheet.columns as f32, 180.0 / sheet.rows as f32);
        let mut looks = std::collections::HashSet::new();
        for cell in 0..cells {
            let (column, row) = (cell as u32 % sheet.columns, cell as u32 / sheet.columns);
            let (left, top) = (column as f32 * wide, row as f32 * tall);
            let mut ink = 0;
            for y in top.ceil() as usize..(top + tall) as usize {
                for x in left.ceil() as usize..(left + wide) as usize {
                    let alpha = sheet.rgba[(y * 320 + x) * 4 + 3];
                    let edge = (x as f32 - left).min(left + wide - 1.0 - x as f32) < 1.0
                        || (y as f32 - top).min(top + tall - 1.0 - y as f32) < 1.0;
                    assert!(!edge || alpha == 0, "{text}: cell {cell} reaches its edge");
                    ink += usize::from(alpha > 127);
                }
            }
            assert!(ink > 0, "{text}: cell {cell} is empty");
            looks.insert(ink);
        }
        assert!(looks.len() >= parts.min(2), "{text}");
    }
    assert!(sheet(&block(" \n "), Part::Letter, size).is_none());
    let all: String = ('!'..='~').collect();
    let full = sheet(&block(&all), Part::Letter, size).unwrap();
    assert!(full.columns * full.rows >= 64);
}

fn drawn_parts(
    block: &Block<'_>,
    size: (u32, u32),
    by: Part,
    poses: impl FnOnce(usize) -> Vec<Pose>,
) -> Vec<u8> {
    Lettering::parts(block, size, by, poses).rgba()
}

#[test]
fn a_large_letter_should_have_edges_as_sharp_as_drawn_at_its_own_size() {
    let size = (480, 280);
    for em in [129.6, 152.0, 190.0] {
        let block = Block {
            size: em,
            centre: [240.3, 140.4],
            ..block("Rag")
        };
        let soft = |letters: Lettering| {
            let alpha = letters.rgba().into_iter().skip(3).step_by(4);
            alpha.filter(|a| (12..243).contains(a)).count() as f32
        };
        let own = draw_lines(&bundled(400), &block);
        let own = soft(Lettering::of_cover(Some(&own), &block, size));
        let stretched = soft(Lettering::of(&block, size));
        assert!(
            stretched < own * 1.2,
            "{em}: {stretched} soft pixels, {own}"
        );
    }
}

/// A made-up variable font: an `I` a tenth of an em wide at weight 400 and below, and two at 700, and an emoji of two
/// colours that leans most of an em out of its room on the left.
const TEST_FONT: &[u8] = include_bytes!("../fonts/test.ttf");

#[test]
fn a_variable_font_should_be_as_bold_as_asked() {
    let wide = |weight| {
        let face = Face::open(TEST_FONT, 0, Some(weight)).unwrap();
        let ink = outline::ink(&face, face.glyph('I'), 100.0, [0.0; 2]).unwrap();
        ink.width
    };
    assert_eq!([wide(400), wide(700)], [10, 20]);
}

/// A family of its own for a test, so none finds the glyphs another one drew.
fn test_family(name: &'static str) -> Block<'static> {
    let face = Face::open(TEST_FONT, 0, None).unwrap();
    locked(&fonts().named).insert((name.to_owned(), "regular".to_owned()), face);
    Block {
        family: name,
        ..block("😀")
    }
}

#[test]
fn an_emoji_should_be_whole_when_it_leans_out_of_its_room() {
    // Small ones are drawn with their block, and large ones by themselves.
    for (name, em) in [("leaning", 100.0), ("leaning, large", 200.0)] {
        let block = Block {
            size: em,
            centre: [500.0, 250.0],
            ..test_family(name)
        };
        let rgba = Lettering::of(&block, (1000, 500)).rgba();
        let row = rgba.chunks(4000).nth(250).unwrap();
        let wide = row.chunks(4).filter(|p| p[3] > 128).count() as f32;
        assert!((wide - 1.7 * em).abs() < 4.0, "{wide} of {em}");
    }
}

#[test]
fn a_sheet_should_leave_room_round_an_emoji_so_a_rain_keeps_its_gaps() {
    let drawn = sheet(&test_family("rain"), Part::Letter, (320, 180)).unwrap();
    let tall = 180.0 / drawn.rows as f32 / drawn.em;
    // An em and a quarter of one on each side, and the edge of the cell.
    assert!((1.5..1.7).contains(&tall), "{tall} ems");
}

#[test]
fn a_large_emoji_should_be_drawn_meanwhile_and_sharp_once_it_is_ready() {
    let block = Block {
        size: 900.0,
        ..test_family("late")
    };
    let em = || Lettering::of(&block, (64, 64)).glyphs()[0].em;
    let before = late();
    assert_eq!(em(), SMALL_EM);
    let asked = std::time::Instant::now();
    while late() == before || em() < 900.0 {
        assert!(asked.elapsed().as_secs() < 30, "never ready");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn numbers_and_latin_words_should_keep_their_direction_in_a_hebrew_line() {
    let want = (400, Style::Normal);
    let chosen = bundled(400);
    let read = |line| {
        runs(&chosen, want, line)
            .iter()
            .map(|run| (run.text.trim().to_owned(), run.rtl))
            .filter(|(text, _)| !text.is_empty())
            .collect::<Vec<_>>()
    };
    let all = read("שלום abc 123 עולם");
    let shown: Vec<_> = all
        .iter()
        .map(|(text, rtl)| (text.as_str(), *rtl))
        .collect();
    assert_eq!(shown, [("עולם", true), ("abc 123", false), ("שלום", true)]);
    assert_eq!(read("plain 1"), [("plain 1".to_owned(), false)]);
}
