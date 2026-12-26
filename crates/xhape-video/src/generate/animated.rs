//! The animated text: where each letter, word or line is as they come in, move and leave.

use std::f32::consts::TAU;

use xhape_project::generator::{TextEntrance, TextMotion, TextOrder, TextPart};
use xhape_text::{Block, Part, Pose};

use super::*;

/// How far along its animations a text is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stage {
    /// How much of the entrance and of the exit has gone by, 0 to 1.
    entered: f32,
    left: f32,
    /// The passes its motion has made.
    passes: f64,
    /// How much of the clip has gone by, 0 to 1, for a text that crosses the composition.
    across: f32,
    /// Changes as often as a scrambled letter does.
    roll: u64,
}

/// How long a scrambled letter stays, in seconds.
const ROLL: f64 = 0.05;
/// How many passes a part is behind the one before, in the motions that run through the text.
const BEHIND: f32 = 0.125;

fn scrolls(motion: TextMotion) -> bool {
    matches!(
        motion,
        TextMotion::ScrollLeft
            | TextMotion::ScrollRight
            | TextMotion::ScrollUp
            | TextMotion::ScrollDown
    )
}

/// Where the text of `generator` is at `moment`; `None` once it has left, and when it has none.
fn stage(generator: &Generator, moment: Moment<'_>) -> Option<Stage> {
    let Generator::AnimatedText {
        text,
        enter,
        motion,
        exit,
        transition,
        cycle,
        ..
    } = generator
    else {
        return None;
    };
    if text.trim().is_empty() {
        return None;
    }
    let (now, length) = (moment.elapsed.as_secs_f64(), moment.length.as_secs_f64());
    let (enters, exits) = (*enter != TextEntrance::None, *exit != TextEntrance::None);
    // A clip too short for both gives half of it to each.
    let room = if enters && exits {
        length / 2.0
    } else {
        length
    };
    let span = f64::from(*transition).min(room).max(1e-3);
    let left = if exits {
        ((now - (length - span)) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if left >= 1.0 {
        return None;
    }
    let entered = if enters { (now / span).min(1.0) } else { 1.0 };
    let still = *motion == TextMotion::None || scrolls(*motion);
    Some(Stage {
        entered: entered as f32,
        left: left as f32,
        passes: if still {
            0.0
        } else {
            progress(*cycle, moment.beats)
        },
        across: if scrolls(*motion) {
            (now / length.max(1e-3)).min(1.0) as f32
        } else {
            0.0
        },
        roll: if (entered < 1.0 && *enter == TextEntrance::Scramble)
            || (left > 0.0 && *exit == TextEntrance::Scramble)
        {
            (now / ROLL) as u64
        } else {
            0
        },
    })
}

/// Adds what tells the picture of an animated text at `moment` from the others; `None` when it shows nothing.
pub(super) fn hash(
    generator: &Generator,
    moment: Moment<'_>,
    hash: &mut DefaultHasher,
) -> Option<()> {
    let stage = stage(generator, moment)?;
    // A new picture for every 1/1024 of a pass, as an outline's.
    let passes = (stage.passes * 1024.0) as u64;
    (stage.entered.to_bits(), stage.left.to_bits(), passes).hash(hash);
    (stage.across.to_bits(), stage.roll).hash(hash);
    moment.size.hash(hash);
    Some(())
}

pub(super) fn picture(generator: &Generator, index: u64, moment: Moment<'_>) -> Frame {
    let (width, height) = picture_size(moment.size);
    let frame = |rgba: Vec<u8>| Frame {
        texture: None,
        shared: None,
        index,
        width,
        height,
        rgba: rgba.into(),
        alpha: true,
    };
    let Generator::AnimatedText {
        text,
        enter,
        motion,
        exit,
        by,
        order,
        stagger,
        amount,
        font,
        style,
        size,
        colour,
        opacity,
        align,
        position_x,
        position_y,
        rotation,
        tracking,
        leading,
        ..
    } = generator
    else {
        unreachable!("only an animated text is drawn here")
    };
    let Some(stage) = stage(generator, moment) else {
        return frame(vec![0; width as usize * height as usize * 4]);
    };
    let colour = rgb(colour).unwrap_or([255, 255, 255]);
    let mut block = Block {
        text,
        family: font,
        style,
        size: size * height as f32,
        colour,
        opacity: *opacity,
        align: text_align(*align),
        centre: [position_x * width as f32, position_y * height as f32],
        rotation: *rotation,
        tracking: *tracking,
        leading: *leading,
        fixed_digits: false,
    };
    if stage.entered >= 1.0 && stage.left <= 0.0 && *motion == TextMotion::None {
        return frame(xhape_text::rasterise(&block, width, height));
    }
    if scrolls(*motion) {
        // From just outside one edge to just outside the other.
        let [w, h] = xhape_text::block_size(&block);
        let (sin, cos) = rotation.to_radians().sin_cos();
        let reach = [
            (w * cos.abs() + h * sin.abs()) / 2.0,
            (w * sin.abs() + h * cos.abs()) / 2.0,
        ];
        let axis = usize::from(matches!(
            motion,
            TextMotion::ScrollUp | TextMotion::ScrollDown
        ));
        let along = if matches!(motion, TextMotion::ScrollLeft | TextMotion::ScrollUp) {
            1.0 - stage.across
        } else {
            stage.across
        };
        let side = [width, height][axis] as f32 + 2.0 * reach[axis];
        block.centre[axis] = along * side - reach[axis];
    }
    let by = match by {
        TextPart::Letter => Part::Letter,
        TextPart::Word => Part::Word,
        TextPart::Line => Part::Line,
        TextPart::Block => Part::Block,
    };
    frame(xhape_text::rasterise_parts(
        &block,
        (width, height),
        by,
        |parts| {
            let turns = turns(*order, parts);
            (0..parts)
                .map(|part| {
                    let mut pose = moving(*motion, part, stage.passes, *amount, colour);
                    if stage.entered < 1.0 {
                        let p = share(stage.entered, turns[part], *stagger, parts);
                        add(&mut pose, coming(*enter, p, part, stage.roll, 1.0));
                    }
                    if stage.left > 0.0 {
                        let p = 1.0 - share(stage.left, turns[part], *stagger, parts);
                        add(&mut pose, coming(*exit, p, part, stage.roll, -1.0));
                    }
                    pose
                })
                .collect()
        },
    ))
}

/// When each of `parts` parts goes in `order`, from 0 for the first to 1 for the last.
fn turns(order: TextOrder, parts: usize) -> Vec<f32> {
    let last = parts.saturating_sub(1).max(1) as f32;
    let forward = (0..parts).map(|part| part as f32 / last);
    match order {
        TextOrder::Forward => forward.collect(),
        TextOrder::Backward => forward.map(|at| 1.0 - at).collect(),
        TextOrder::Outwards => forward.map(|at| (2.0 * at - 1.0).abs()).collect(),
        TextOrder::Inwards => forward.map(|at| 1.0 - (2.0 * at - 1.0).abs()).collect(),
        TextOrder::Random => {
            let mut drawn: Vec<usize> = (0..parts).collect();
            drawn.sort_by_key(|&part| (scramble(part as u64, 0, usize::MAX), part));
            let mut turns = vec![0.0; parts];
            for (turn, part) in drawn.into_iter().enumerate() {
                turns[part] = turn as f32 / last;
            }
            turns
        }
    }
}

/// How far a part is, 0 to 1, when all of them are at `whole`: with no `stagger` they go together, and with all of it
/// one starts when the one before is done.
fn share(whole: f32, turn: f32, stagger: f32, parts: usize) -> f32 {
    let own = 1.0 + (1.0 / parts.max(1) as f32 - 1.0) * stagger;
    ((whole - turn * (1.0 - own)) / own).clamp(0.0, 1.0)
}

/// A number from -1 to 1 made from `part` and `salt`, the same each time.
fn random(part: usize, salt: u64) -> f32 {
    scramble(part as u64, salt, 2001) as f32 / 1000.0 - 1.0
}

/// Puts `more` over `pose`.
fn add(pose: &mut Pose, more: Pose) {
    for axis in 0..2 {
        pose.shift[axis] += more.shift[axis];
        pose.scale[axis] *= more.scale[axis];
    }
    pose.turn += more.turn;
    pose.opacity *= more.opacity;
    pose.other = more.other;
}

/// A part on its way in, from nothing at 0 to its place at 1. `way` is -1 for one on its way out, which goes on in the
/// direction it would have come in.
fn coming(how: TextEntrance, p: f32, part: usize, roll: u64, way: f32) -> Pose {
    let still = Pose::default();
    if p <= 0.0 && how != TextEntrance::None {
        return Pose {
            opacity: 0.0,
            ..still
        };
    }
    // How much is left to go, slowing down as it arrives.
    let away = (1.0 - p).powi(3);
    let soon = (p * 4.0).min(1.0);
    let from = |x: f32, y: f32| Pose {
        shift: [x * away * way, y * away * way],
        opacity: p,
        ..still
    };
    let sized = |scale: f32, opacity: f32| Pose {
        scale: [scale; 2],
        opacity,
        ..still
    };
    match how {
        TextEntrance::None | TextEntrance::Type => still,
        TextEntrance::Fade => Pose {
            opacity: p,
            ..still
        },
        TextEntrance::Up => from(0.0, 1.0),
        TextEntrance::Down => from(0.0, -1.0),
        TextEntrance::Left => from(2.0, 0.0),
        TextEntrance::Right => from(-2.0, 0.0),
        TextEntrance::Grow => sized(1.0 - away, soon),
        TextEntrance::Shrink => sized(1.0 + 2.0 * away, p),
        TextEntrance::Pop => {
            // Past its size by a tenth, and back.
            const OVER: f32 = 1.70158;
            let q = p - 1.0;
            sized(1.0 + (OVER + 1.0) * q.powi(3) + OVER * q.powi(2), soon)
        }
        TextEntrance::Bounce => Pose {
            shift: [0.0, -1.5 * (1.0 - landed(p))],
            opacity: soon,
            ..still
        },
        TextEntrance::Spin => Pose {
            turn: -360.0 * away * way,
            ..sized(1.0 - away, soon)
        },
        TextEntrance::Flip => Pose {
            scale: [(away * TAU / 4.0).cos(), 1.0],
            opacity: soon,
            ..still
        },
        TextEntrance::Scatter => Pose {
            shift: [6.0 * random(part, 1) * away, 4.0 * random(part, 2) * away],
            turn: 180.0 * random(part, 3) * away,
            opacity: p,
            ..still
        },
        TextEntrance::Scramble if p < 1.0 => Pose {
            other: scramble(part as u64, roll, 1000),
            ..still
        },
        TextEntrance::Scramble => still,
    }
}

/// How far something dropped is, 0 to 1, with three smaller and smaller bounces.
fn landed(p: f32) -> f32 {
    const PULL: f32 = 7.5625;
    let fall = |at: f32, low: f32| PULL * (p - at / 2.75).powi(2) + low;
    match p * 2.75 {
        ..1.0 => PULL * p * p,
        1.0..2.0 => fall(1.5, 0.75),
        2.0..2.5 => fall(2.25, 0.9375),
        _ => fall(2.625, 0.984_375),
    }
}

/// A part in its place, `passes` into the motion.
fn moving(motion: TextMotion, part: usize, passes: f64, amount: f32, colour: [u8; 3]) -> Pose {
    let still = Pose::default();
    let together = passes.fract() as f32;
    let behind = (passes - f64::from(BEHIND) * part as f64).rem_euclid(1.0) as f32;
    let sine = |at: f32| (at * TAU).sin();
    let faded = |by: f32| Pose {
        opacity: 1.0 - amount.min(1.0) * by,
        ..still
    };
    match motion {
        TextMotion::None
        | TextMotion::ScrollLeft
        | TextMotion::ScrollRight
        | TextMotion::ScrollUp
        | TextMotion::ScrollDown => still,
        TextMotion::Wave => Pose {
            shift: [0.0, -0.25 * amount * sine(behind)],
            ..still
        },
        TextMotion::Bounce => Pose {
            shift: [0.0, -0.5 * amount * (behind * TAU / 2.0).sin()],
            ..still
        },
        TextMotion::Pulse => Pose {
            scale: [1.0 + 0.3 * amount * (1.0 - together).powi(3); 2],
            ..still
        },
        TextMotion::Swing => Pose {
            turn: 15.0 * amount * sine(behind),
            ..still
        },
        TextMotion::Shake => {
            // Sixteen places in each pass.
            let step = 3 * (passes * 16.0) as u64;
            Pose {
                shift: [0, 1].map(|axis| 0.06 * amount * random(part, step + axis)),
                turn: 4.0 * amount * random(part, step + 2),
                ..still
            }
        }
        TextMotion::Spin => Pose {
            turn: 360.0 * together,
            ..still
        },
        TextMotion::Flip => Pose {
            scale: [(behind * TAU).cos(), 1.0],
            ..still
        },
        TextMotion::Float => Pose {
            shift: [1, 2].map(|salt| 0.15 * amount * sine(together + random(part, salt))),
            ..still
        },
        TextMotion::Blink => faded(if together < 0.5 { 0.0 } else { 1.0 }),
        TextMotion::Shimmer => faded(0.8 * (0.5 - 0.5 * (behind * TAU).cos())),
        TextMotion::Rainbow => {
            let hue = hue(behind);
            let much = amount.min(1.0);
            let mixed = std::array::from_fn(|c| {
                (f32::from(colour[c]) * (1.0 - much) + hue[c] * much).round() as u8
            });
            Pose {
                colour: Some(mixed),
                ..still
            }
        }
    }
}

/// The full colour at `at` round the colour wheel, 0 to 1.
fn hue(at: f32) -> [f32; 3] {
    [0.0, 2.0 / 3.0, 1.0 / 3.0]
        .map(|from| (((at + from).fract() * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{at, on_beat, text};
    use super::*;

    const ENTRANCES: [&str; 14] = [
        "type", "fade", "up", "down", "left", "right", "grow", "shrink", "pop", "bounce", "spin",
        "flip", "scatter", "scramble",
    ];
    const MOTIONS: [&str; 15] = [
        "wave",
        "bounce",
        "pulse",
        "swing",
        "shake",
        "spin",
        "flip",
        "float",
        "blink",
        "shimmer",
        "rainbow",
        "scrollLeft",
        "scrollRight",
        "scrollUp",
        "scrollDown",
    ];

    fn made(enter: &str, motion: &str, exit: &str) -> Generator {
        text(serde_json::json!({
            "kind": "animatedText", "text": "Hey you", "enter": enter, "motion": motion, "exit": exit
        }))
    }

    /// The picture of a clip of 10 seconds; `None` when it shows nothing.
    fn shown(generator: &Generator, moment: Moment<'_>) -> Option<Vec<u8>> {
        generated(generator, moment).map(|frame| frame.rgba.to_vec())
    }

    fn ink(pixels: &[u8]) -> u64 {
        pixels
            .iter()
            .skip(3)
            .step_by(4)
            .map(|&a| u64::from(a))
            .sum()
    }

    #[test]
    fn every_entrance_should_start_with_nothing_and_end_as_the_text_is() {
        let plain = shown(&made("none", "none", "none"), at(0)).unwrap();
        for enter in ENTRANCES {
            let generator = made(enter, "none", "none");
            assert_eq!(ink(&shown(&generator, at(0)).unwrap()), 0, "{enter}");
            let half = shown(&generator, at(500)).unwrap();
            assert!(ink(&half) > 0 && half != plain, "{enter}");
            assert_eq!(shown(&generator, at(1000)).unwrap(), plain, "{enter}");
        }
    }

    #[test]
    fn every_exit_should_take_the_end_of_the_clip_and_leave_nothing() {
        let plain = shown(&made("none", "none", "none"), at(0)).unwrap();
        for exit in ENTRANCES {
            let generator = made("none", "none", exit);
            assert_eq!(shown(&generator, at(9000)).unwrap(), plain, "{exit}");
            assert_ne!(shown(&generator, at(9600)).unwrap(), plain, "{exit}");
            assert_eq!(shown(&generator, at(10_000)), None, "{exit}");
        }
        assert!(
            shown(&made("up", "none", "none"), at(10_000)).is_some(),
            "it stays"
        );
    }

    #[test]
    fn a_short_clip_should_give_half_of_it_to_the_entrance_and_half_to_the_exit() {
        let generator = made("fade", "none", "fade");
        let short = |ms| Moment {
            length: Duration::from_millis(400),
            ..at(ms)
        };
        let whole = ink(&shown(&generator, short(200)).unwrap());
        for ms in [100, 300] {
            assert!(ink(&shown(&generator, short(ms)).unwrap()) < whole);
        }
    }

    #[test]
    fn every_motion_should_move_the_text_and_none_should_keep_one_picture() {
        for motion in MOTIONS {
            let generator = made("none", motion, "none");
            // The scrolls follow the clip, and the others the beats.
            let moment = |part: f64| Moment {
                elapsed: Duration::from_secs_f64(part * 10.0),
                ..on_beat(part * 4.0)
            };
            let seen = [0.3, 0.6].map(|part| shown(&generator, moment(part)).unwrap());
            assert_ne!(seen[0], seen[1], "{motion}");
            assert!(ink(&seen[0]) > 0, "{motion}");
        }
        let still = made("up", "none", "fade");
        assert_eq!(index(&still, at(2000)), index(&still, at(8000)));
    }

    #[test]
    fn a_scroll_should_cross_from_one_edge_to_the_other() {
        let middle = |generator: &Generator, ms| {
            let frame = generated(generator, at(ms)).unwrap();
            let columns: Vec<usize> = (0..frame.rgba.len() / 4)
                .filter(|p| frame.rgba[p * 4 + 3] > 100)
                .map(|p| p % frame.width as usize)
                .collect();
            (
                columns.iter().sum::<usize>() / columns.len().max(1),
                columns.len(),
            )
        };
        let left = made("none", "scrollLeft", "none");
        assert_eq!((middle(&left, 0).1, middle(&left, 10_000).1), (0, 0));
        let (early, late) = (middle(&left, 3000).0, middle(&left, 7000).0);
        assert!(early > 90 && late < 70, "{early} {late}");
        let right = made("none", "scrollRight", "none");
        assert!(middle(&right, 3000).0 < 70);
    }

    #[test]
    fn the_order_should_say_who_goes_first_and_the_stagger_how_long_the_others_wait() {
        assert_eq!(turns(TextOrder::Forward, 3), [0.0, 0.5, 1.0]);
        assert_eq!(turns(TextOrder::Backward, 3), [1.0, 0.5, 0.0]);
        assert_eq!(turns(TextOrder::Outwards, 3), [1.0, 0.0, 1.0]);
        assert_eq!(turns(TextOrder::Inwards, 3), [0.0, 1.0, 0.0]);
        let mut random = turns(TextOrder::Random, 5);
        assert_ne!(random, turns(TextOrder::Forward, 5));
        random.sort_by(f32::total_cmp);
        assert_eq!(random, turns(TextOrder::Forward, 5));
        assert_eq!(turns(TextOrder::Outwards, 1).len(), 1);
        // Together, and one after another.
        assert_eq!([0.0, 1.0].map(|turn| share(0.5, turn, 0.0, 4)), [0.5, 0.5]);
        assert_eq!([0.0, 1.0].map(|turn| share(0.25, turn, 1.0, 4)), [1.0, 0.0]);
        for stagger in [0.0, 0.7, 1.0] {
            assert!(share(1.0, 1.0, stagger, 4) > 0.9999);
        }
    }

    #[test]
    fn typing_should_show_the_letters_one_by_one() {
        let typed = text(serde_json::json!({
            "kind": "animatedText", "text": "IIII", "enter": "type", "stagger": 1.0
        }));
        let seen: Vec<u64> = [100, 300, 600, 900]
            .map(|ms| ink(&shown(&typed, at(ms)).unwrap()))
            .into();
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    }
}
