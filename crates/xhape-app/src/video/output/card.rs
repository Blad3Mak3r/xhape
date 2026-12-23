use super::*;

/// How a slice is marked on the test card.
pub(super) fn card_slice(slice: &xhape_project::mapping::Slice) -> CardSlice {
    let r = slice.input;
    CardSlice {
        name: slice.name.clone(),
        input: [r.x, r.y, r.width, r.height],
        rotation: slice.rotation,
        card: slice.test_card.clone(),
        logo: None,
    }
}

/// The card of a screen with no slices: the whole picture, under the screen's name.
pub(super) fn whole_card(screen: &str) -> CardSlice {
    CardSlice {
        name: screen.to_owned(),
        input: [0.0, 0.0, 1.0, 1.0],
        rotation: 0.0,
        card: Default::default(),
        logo: None,
    }
}

/// The longest side an SVG logo is drawn at: a card's logo is a fraction of a screen.
const LOGO_LONGEST: u32 = 1024;

/// The logos read so far, by the id of the project's image; `None` for one that could not be.
static LOGOS: OnceLock<Mutex<HashMap<String, Option<Logo>>>> = OnceLock::new();

/// Forgets the logos that could not be read, which may be there now.
pub(super) fn retry_logos() {
    if let Some(known) = LOGOS.get() {
        known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, logo| logo.is_some());
    }
}

/// Reads the image `id` of the project, once: FFmpeg decodes its first picture.
fn logo_for(session: &SharedSession, cache: &Path, id: &str) -> Option<Logo> {
    let known = LOGOS.get_or_init(Default::default);
    if let Some(found) = known.lock().unwrap_or_else(PoisonError::into_inner).get(id) {
        return found.clone();
    }
    let path = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .video_file(id, cache);
    // An embedded image still being unpacked is asked again, not remembered as unreadable.
    if matches!(path, Err(xhape_project::ProjectError::Extracting(_))) {
        return None;
    }
    let logo = path.ok().and_then(|path| {
        let frame = xhape_video::first_frame(&path, LOGO_LONGEST).ok()?;
        Some(Logo {
            id: id.to_owned(),
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba().into(),
        })
    });
    known
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.to_owned(), logo.clone());
    logo
}

/// Gives each slice that shows a logo its picture.
pub(super) fn with_logos(slices: &mut [CardSlice], session: &SharedSession, cache: &Path) {
    for slice in slices {
        if slice.card.show_logo && !slice.card.logo.is_empty() {
            slice.logo = logo_for(session, cache, &slice.card.logo);
        }
    }
}

/// What the test card says of a screen: its name and the size of its window in pixels.
pub(super) fn card_caption(name: &str, width: u32, height: u32) -> String {
    format!("{name}  {width} x {height}")
}

pub(super) fn title(name: &str) -> String {
    format!("Xhape video · {name}")
}

/// The width of a monitor's picture while it shows cards: enough to read them.
const CARD_WIDTH: u32 = 960;

#[derive(PartialEq)]
struct CardPreviewInput {
    size: (u32, u32),
    caption: String,
    everywhere: bool,
    slices: Vec<CardSlice>,
}

/// A width, a height and its RGBA pixels.
type Raster = (u32, u32, Vec<u8>);

/// The cards of a screen as its monitors lay them over the composition, clear where there is none. The raster is
/// kept, so cards that did not change cost nothing.
#[derive(Default)]
pub(super) struct CardPreview {
    input: Option<CardPreviewInput>,
    raster: Arc<Raster>,
}

impl CardPreview {
    fn raster(&mut self, input: CardPreviewInput) -> Arc<Raster> {
        if self.input.as_ref() != Some(&input) {
            let CardPreviewInput {
                size,
                caption,
                everywhere,
                slices,
            } = &input;
            let shown: Vec<_> = xhape_render::pattern::layout(slices, *size, caption)
                .into_iter()
                .zip(slices)
                .filter_map(|(card, slice)| (*everywhere || slice.card.show).then_some(card))
                .collect();
            self.raster = Arc::new(xhape_render::pattern::preview(&shown, *size, CARD_WIDTH));
            self.input = Some(input);
        }
        Arc::clone(&self.raster)
    }
}

/// `frame` (a packed picture) enlarged to the size of `cards` with them over it; black below them when `alone`.
fn with_cards(frame: &[u8], cards: &Raster, alone: bool) -> Vec<u8> {
    let (width, height, cards) = cards;
    let below = frame
        .split_first_chunk::<4>()
        .map(|([w0, w1, h0, h1], rgba)| {
            let side = |low, high| usize::from(u16::from_le_bytes([low, high]));
            (side(*w0, *w1), side(*h0, *h1), rgba)
        })
        .filter(|(w, h, rgba)| !alone && *w > 0 && *h > 0 && rgba.len() >= w * h * 4);
    let mut out = Vec::with_capacity(cards.len());
    for (at, card) in cards.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (at % *width as usize, at / *width as usize);
        let under = || {
            let (w, h, rgba) = below?;
            let at = (y * h / *height as usize * w + x * w / *width as usize) * 4;
            rgba[at..].first_chunk::<4>()
        };
        out.extend_from_slice(if card[3] > 0 {
            card
        } else {
            under().unwrap_or(&[0, 0, 0, 255])
        });
    }
    monitor_gpu::pack_picture((*width, *height), &out)
}

/// Makes the quads whose slice shows its card cut the composition, where the cards are, whatever they cut otherwise.
pub(super) fn cut_cards(quads: &mut [Quad], carded: impl Fn(usize) -> bool) {
    for (at, quad) in quads.iter_mut().enumerate() {
        if carded(at) {
            quad.source = None;
        }
    }
}

impl VideoOutputs {
    /// Every slice shows its card: the output shows it, or the pattern is on and nothing plays.
    pub(super) fn cards_everywhere(&self) -> bool {
        self.controls.card.load(Ordering::Relaxed)
            || (self.pattern.load(Ordering::Relaxed)
                && !self
                    .monitor
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .playing)
    }

    /// `frame`, the composition as a monitor draws it, with the test cards the output lays over it for `screen`: every
    /// slice's, and nothing else, while the output shows its card; every slice's while the pattern is on and nothing
    /// plays; and always those of the slices that ask for theirs.
    pub(super) fn carded(
        &self,
        app: &App,
        screen: &xhape_project::mapping::VideoScreen,
        frame: Vec<u8>,
    ) -> Vec<u8> {
        let alone = self.controls.card.load(Ordering::Relaxed);
        let everywhere = self.cards_everywhere();
        let mut slices: Vec<CardSlice> = screen
            .slices
            .iter()
            .filter(|slice| !slice.hidden)
            .map(card_slice)
            .collect();
        if slices.is_empty() {
            slices.push(whole_card(&screen.name));
        }
        if !everywhere && !slices.iter().any(|slice| slice.card.show) {
            return frame;
        }
        with_logos(&mut slices, app.session(), app.video_probes().cache());
        let cards = self
            .card_previews
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(screen.id.clone())
            .or_default()
            .raster(CardPreviewInput {
                size: composition_size(app.session(), app.video_probes()),
                caption: screen.name.clone(),
                everywhere,
                slices,
            });
        with_cards(&frame, &cards, alone)
    }

    /// The composition with the test cards of the screen `id` over it, as its output has them before its slices are
    /// cut: what they are lined up on. Empty when there is nothing to draw.
    pub(crate) fn input_frame(&self, app: &App, id: &str) -> Result<Vec<u8>, String> {
        let frame = self.composition(app)?.unwrap_or_default();
        let found = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .video_screens()
            .into_iter()
            .find(|screen| screen.id == id);
        Ok(match found {
            Some(screen) => self.carded(app, &screen, frame),
            None => frame,
        })
    }
}

/// The colour (`#rrggbb`) the test card of the slice at `index` takes when it names none.
pub fn video_card_base(index: usize) -> String {
    let [r, g, b] = xhape_render::palette::default_base(index);
    format!("#{r:02x}{g:02x}{b:02x}")
}

impl VideoOutputs {
    /// Shows or hides the test pattern where there is no picture.
    pub fn set_pattern(&self, on: bool) {
        self.pattern.store(on, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> CardPreviewInput {
        CardPreviewInput {
            size: (32, 2048),
            caption: "Screen".into(),
            everywhere: true,
            slices: vec![whole_card("Slice")],
        }
    }

    #[test]
    fn an_unchanged_card_should_keep_its_raster() {
        let mut preview = CardPreview::default();
        let first = preview.raster(input());
        assert_eq!((first.0, first.1, first.2.len()), (32, 2048, 32 * 2048 * 4));
        assert!(Arc::ptr_eq(&first, &preview.raster(input())));
        let changed = CardPreviewInput {
            caption: "Renamed".into(),
            ..input()
        };
        assert!(!Arc::ptr_eq(&first, &preview.raster(changed)));
    }

    #[test]
    fn a_slice_with_its_card_should_cut_the_composition() {
        let mut quads = [0, 1].map(|_| Quad {
            source: Some(2),
            ..xhape_render::fitted_quad((16, 9), (16, 9))
        });
        cut_cards(&mut quads, |at| at == 1);
        assert_eq!([quads[0].source, quads[1].source], [Some(2), None]);
    }

    #[test]
    fn the_cards_should_lie_over_the_picture_or_over_black() {
        // One grey pixel below two: a red card and nothing.
        let frame = [1, 0, 1, 0, 9, 9, 9, 255];
        let cards = (2, 1, vec![255, 0, 0, 255, 0, 0, 0, 0]);
        let head = [2, 0, 1, 0];
        let red = [255, 0, 0, 255];
        let over = [&head[..], &red, &[9, 9, 9, 255]].concat();
        assert_eq!(with_cards(&frame, &cards, false), over);
        let black = [&head[..], &red, &[0, 0, 0, 255]].concat();
        assert_eq!(with_cards(&frame, &cards, true), black);
        assert_eq!(with_cards(&[], &cards, false), black);
    }
}
