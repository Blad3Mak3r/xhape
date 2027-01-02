//! An animated text that rains: its parts are drawn once, on the CPU, in a sheet, and a graph of the GPU rains them.

use std::sync::Arc;

use xhape_project::generator::{TextPart, TextRain};
use xhape_project::graph::{Patch, text_rain};
use xhape_text::Block;

use super::animated::part;
use super::*;

/// The settings of a text its sheet depends on.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    text: String,
    by: TextPart,
    font: String,
    style: String,
    colour: String,
    align: TextAlign,
    tracking: f32,
    leading: f32,
    composition: (u32, u32),
}

/// The last sheet of a clip, drawn again only when what is on it changes: how it rains is the graph's.
#[derive(Default)]
pub struct RainingText {
    drawn: Option<(Look, Option<Sheet>)>,
}

struct Sheet {
    frame: Arc<Frame>,
    grid: (u32, u32),
    /// How high a cell is for a text one high.
    cell: f32,
    /// Set while large emoji are not ready: see [`xhape_text::Sheet::waiting`].
    waiting: Option<u64>,
}

/// A text that rains, ready to be drawn.
pub struct Raining {
    pub patch: Patch,
    /// What the Media node [`xhape_project::graph::RAIN_PICTURE`] of the graph shows.
    pub sheet: Arc<Frame>,
    pub opacity: f32,
}

impl RainingText {
    /// The rain of `generator` in a composition of `composition` pixels; `None` when it is not a text that rains, or
    /// has nothing to show.
    pub fn of(&mut self, generator: &Generator, composition: (u32, u32)) -> Option<Raining> {
        let (look, size, opacity, rain) = settings(generator, composition)?;
        let stale = |sheet: &Sheet| sheet.waiting.is_some_and(|from| from != xhape_text::late());
        if self
            .drawn
            .as_ref()
            .is_none_or(|(drawn, sheet)| *drawn != look || sheet.as_ref().is_some_and(stale))
        {
            let sheet = draw(&look);
            self.drawn = Some((look, sheet));
        }
        let sheet = self.drawn.as_ref()?.1.as_ref()?;
        Some(Raining {
            patch: text_rain(sheet.grid, size * sheet.cell, rain),
            sheet: Arc::clone(&sheet.frame),
            opacity,
        })
    }
}

fn settings(generator: &Generator, composition: (u32, u32)) -> Option<(Look, f32, f32, TextRain)> {
    let Generator::AnimatedText {
        text,
        by,
        font,
        style,
        colour,
        align,
        tracking,
        leading,
        size,
        opacity,
        rain,
        ..
    } = generator
    else {
        return None;
    };
    generator.rains().then(|| {
        let look = Look {
            text: text.clone(),
            by: *by,
            font: font.clone(),
            style: style.clone(),
            colour: colour.clone(),
            align: *align,
            tracking: *tracking,
            leading: *leading,
            composition,
        };
        (look, *size, *opacity, **rain)
    })
}

fn draw(look: &Look) -> Option<Sheet> {
    let (width, height) = picture_size(look.composition);
    let block = Block {
        text: &look.text,
        family: &look.font,
        style: &look.style,
        size: 1.0,
        colour: rgb(&look.colour).unwrap_or([255; 3]),
        opacity: 1.0,
        align: text_align(look.align),
        centre: [0.0; 2],
        rotation: 0.0,
        tracking: look.tracking,
        leading: look.leading,
        fixed_digits: false,
    };
    let drawn = xhape_text::sheet(&block, part(look.by), (width, height))?;
    // The screens keep the picture of a node by its index.
    let mut index = DefaultHasher::new();
    format!("{look:?}").hash(&mut index);
    drawn.waiting.hash(&mut index);
    Some(Sheet {
        frame: Arc::new(Frame {
            texture: None,
            shared: None,
            drawing: None,
            index: index.finish(),
            width,
            height,
            rgba: drawn.rgba.into(),
            alpha: true,
        }),
        grid: (drawn.columns, drawn.rows),
        cell: height as f32 / drawn.rows as f32 / drawn.em,
        waiting: drawn.waiting,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (u32, u32) = (1920, 1080);

    fn text(more: serde_json::Value) -> Generator {
        let mut json =
            serde_json::json!({ "kind": "animatedText", "text": "Hey", "motion": "rain" });
        json.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_sheet_should_be_drawn_again_only_when_what_is_on_it_changes() {
        let mut raining = RainingText::default();
        let mut sheet = |more| raining.of(&text(more), HD).unwrap().sheet;
        let first = sheet(serde_json::json!({}));
        for same in [
            serde_json::json!({ "size": 0.4 }),
            serde_json::json!({ "opacity": 0.5, "density": 0.9, "turnsX": 3.0 }),
        ] {
            assert!(Arc::ptr_eq(&first, &sheet(same)));
        }
        for other in [
            serde_json::json!({ "text": "You" }),
            serde_json::json!({ "colour": "#ff0000" }),
            serde_json::json!({ "by": "block" }),
        ] {
            assert_ne!(first.index, sheet(other).index);
        }
    }

    #[test]
    fn copies_should_be_as_big_as_the_text_however_the_sheet_is_cut() {
        for by in ["letter", "block"] {
            let size = |size: f32| {
                let text = text(serde_json::json!({ "by": by, "size": size }));
                let rain = RainingText::default().of(&text, HD).unwrap();
                let node = rain.patch.nodes.iter().find(|n| n.id == "output").unwrap();
                node.values["size"]
            };
            // A cell takes the ink of the letters and its margin, which is about as high as the text.
            assert!((0.1..0.26).contains(&size(0.2)), "{by}: {}", size(0.2));
            assert!((size(0.2) - 2.0 * size(0.1)).abs() < 1e-4);
        }
    }

    #[test]
    fn only_a_text_with_letters_should_rain() {
        let mut raining = RainingText::default();
        let mut none = |more| raining.of(&text(more), HD).is_none();
        assert!(none(serde_json::json!({ "text": " \n " })));
        assert!(none(serde_json::json!({ "motion": "wave" })));
        assert!(!none(serde_json::json!({})));
    }
}
