//! The properties of what the Advanced Output has picked, as rows of controls: a screen's, a slice's with its test
//! card, a mask's. Each row says what it shows and what a control of it asks of the backend (a [`Request`]); the
//! backend keeps every value in range and answers with the project.

use std::rc::Rc;

use xhape_project::mapping::{
    Axis, CardMode, EdgeField, MAIN_SCREEN, MAX_MESH_CELLS, MappingOp, Mask, MaskOp, MaskShape,
    Numbering, PixelMap, PixelOrder, PixelStart, PixelWiring, RectField, Scheme, ScreenOp, Size,
    Slice, SliceSource, TestCard, VideoScreen, tilt_of,
};
use xhape_project::vj::Vj;
use xhape_project::{DmxProtocol, VideoAsset};

use super::select::{Kind, Selection};
use super::words::{Arg, Word};
use crate::video::{Display, ScreenStatus, VideoOutputStatus};

/// What a control asks of the backend.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Mapping {
        screen: String,
        op: MappingOp,
    },
    Mask {
        screen: String,
        op: MaskOp,
    },
    Screen(ScreenOp),
    /// Picks an image file, adds it to the media and makes it the logo of the slice's card.
    ImportLogo {
        screen: String,
        slice: String,
        card: Box<TestCard>,
    },
}

/// What is added, which the window then picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Screen,
    Slice,
    Mask,
}

/// What the window does with its selection once the edit is made.
#[derive(Debug, Clone, PartialEq)]
pub enum After {
    Nothing,
    /// Picks this screen and nothing in it.
    Screen(String),
    /// Nothing is picked.
    Clear,
    /// These points of what is picked.
    Points(Vec<usize>),
    /// The last of what was added to the current screen.
    Last(Added),
}

/// An answer lives for the length of one click, so the size of an edit does not matter.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Nothing,
    Edit(Request, After),
}

/// What a row holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// A section legend.
    Head,
    /// Words, as the label.
    Note,
    /// A fact stated beside its label.
    Fact(Word),
    Text {
        value: String,
        placeholder: Option<Word>,
    },
    Colour(String),
    Flag(bool),
    Select {
        options: Vec<Word>,
        current: Option<usize>,
    },
    /// A number along a range, and the text it is written as.
    Slider {
        text: String,
        fraction: f32,
    },
    Keys(Vec<Key>),
    /// Switches in one dropdown, which stays open while they are flipped: each key's `on` is its tick, and `summary`
    /// is what the closed dropdown says. A press of a key flips it.
    Multi {
        keys: Vec<Key>,
        summary: Word,
    },
    /// One-shot actions in a dropdown that closes when one is chosen; `None` is a rule between groups (the
    /// destructive ones go last, apart). A key's `on` is a tick. A press is of the entry, rules counting.
    Menu {
        title: Word,
        items: Vec<Option<Key>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub text: Word,
    pub on: bool,
    pub disabled: bool,
}

type Do<T> = Rc<dyn Fn(T) -> Outcome>;
type Typed = Rc<dyn Fn(&str) -> Outcome>;
/// A chip of a row of them: its words, whether it is on and how it flips the card.
type Chip = (&'static str, bool, fn(&mut TestCard));

#[derive(Clone, Default)]
struct Act {
    typed: Option<Typed>,
    pick: Option<Do<usize>>,
    flip: Option<Do<bool>>,
    slide: Option<Do<f32>>,
    keys: Vec<Do<()>>,
}

#[derive(Clone)]
pub struct Row {
    pub label: Word,
    pub hint: Option<Word>,
    pub body: Body,
    act: Act,
}

impl Row {
    fn new(label: Word, body: Body) -> Self {
        Self {
            label,
            hint: None,
            body,
            act: Act::default(),
        }
    }

    fn hint(mut self, hint: Word) -> Self {
        self.hint = Some(hint);
        self
    }

    fn typing(mut self, act: impl Fn(&str) -> Outcome + 'static) -> Self {
        self.act.typed = Some(Rc::new(act));
        self
    }

    fn picking(mut self, act: impl Fn(usize) -> Outcome + 'static) -> Self {
        self.act.pick = Some(Rc::new(act));
        self
    }

    fn flipping(mut self, act: impl Fn(bool) -> Outcome + 'static) -> Self {
        self.act.flip = Some(Rc::new(act));
        self
    }

    fn sliding(mut self, act: impl Fn(f32) -> Outcome + 'static) -> Self {
        self.act.slide = Some(Rc::new(act));
        self
    }

    fn pressing(mut self, acts: Vec<Do<()>>) -> Self {
        self.act.keys = acts;
        self
    }

    /// A text or colour was typed.
    pub fn written(&self, text: &str) -> Outcome {
        self.act
            .typed
            .as_ref()
            .map_or(Outcome::Nothing, |act| act(text))
    }

    pub fn picked(&self, index: usize) -> Outcome {
        self.act
            .pick
            .as_ref()
            .map_or(Outcome::Nothing, |act| act(index))
    }

    pub fn flipped(&self, on: bool) -> Outcome {
        self.act
            .flip
            .as_ref()
            .map_or(Outcome::Nothing, |act| act(on))
    }

    /// A slider was moved to a place along its range, 0 to 1.
    pub fn slid(&self, fraction: f32) -> Outcome {
        self.act
            .slide
            .as_ref()
            .map_or(Outcome::Nothing, |act| act(fraction.clamp(0.0, 1.0)))
    }

    pub fn pressed(&self, key: usize) -> Outcome {
        self.act
            .keys
            .get(key)
            .map_or(Outcome::Nothing, |act| act(()))
    }
}

/// What the rows are made from.
pub struct Context<'a> {
    pub screen: &'a VideoScreen,
    /// Some slices of the output share part of the picture, so their edges can be blended.
    pub overlaps: bool,
    pub status: Option<&'a VideoOutputStatus>,
    /// The composition, and the display the screen is on, in pixels.
    pub picture: Size,
    pub display: Size,
    pub images: Vec<(String, String)>,
    /// The grid, whose layers and groups a slice can cut.
    pub vj: Option<&'a Vj>,
}

/// The images among the media of the show, by id and name, which a test card's logo can be.
pub fn images(videos: &[VideoAsset]) -> Vec<(String, String)> {
    const KINDS: [&str; 9] = [
        "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "svg",
    ];
    videos
        .iter()
        .filter(|video| {
            video
                .file
                .rsplit_once('.')
                .is_some_and(|(_, ext)| KINDS.contains(&ext.to_ascii_lowercase().as_str()))
        })
        .map(|video| (video.id.clone(), video.name.clone()))
        .collect()
}

fn mapping(screen: &str, op: MappingOp) -> Outcome {
    Outcome::Edit(
        Request::Mapping {
            screen: screen.into(),
            op,
        },
        After::Nothing,
    )
}

fn mask(screen: &str, op: MaskOp, after: After) -> Outcome {
    Outcome::Edit(
        Request::Mask {
            screen: screen.into(),
            op,
        },
        after,
    )
}

fn screen_op(op: ScreenOp, after: After) -> Outcome {
    Outcome::Edit(Request::Screen(op), after)
}

fn key(text: Word, on: bool, disabled: bool) -> Key {
    Key { text, on, disabled }
}

/// The Actions dropdown of an item: its keys with what each does, and `None` for a rule between groups.
fn menu(items: Vec<Option<(Key, Do<()>)>>) -> Row {
    let (keys, acts) = items
        .into_iter()
        .map(|item| match item {
            Some((key, act)) => (Some(key), act),
            None => (None, Rc::new(|()| Outcome::Nothing) as Do<()>),
        })
        .unzip();
    Row::new(
        Word::raw(""),
        Body::Menu {
            title: k("vj.ao.actions"),
            items: keys,
        },
    )
    .pressing(acts)
}

fn k(key: &'static str) -> Word {
    Word::Key(key)
}

/// A fraction as the whole pixels of `of` shown in a field.
fn px(v: f32, of: f32) -> String {
    format!("{}", (v * of).round())
}

/// The field that shows an angle in degrees, to a tenth, and turns the slice to the one typed.
fn angle_row(degrees: f32, sid: &str, op: impl Fn(String) -> MappingOp + 'static) -> Row {
    let sid = sid.to_owned();
    // Adding zero takes the sign off a zero.
    let shown = (degrees * 10.0).round() / 10.0 + 0.0;
    let body = Body::Text {
        value: format!("{shown}"),
        placeholder: None,
    };
    Row::new(k("setup.video.field.rotation"), body)
        .typing(move |text| mapping(&sid, op(text.into())))
}

/// A fraction as the percentage shown in a field, to a tenth.
fn percent(v: f32) -> String {
    format!("{}", (v * 1000.0).round() / 10.0)
}

/// The rows of what is picked on the current screen.
pub fn rows(selection: &Selection, ctx: &Context<'_>) -> Vec<Row> {
    let screen = ctx.screen;
    let mut rows = Vec::new();
    match selection.single() {
        Some(item) if item.kind == Kind::Slice => {
            if let Some(slice) = screen.slices.iter().find(|s| s.id == item.id) {
                // The colour a card takes when it names none is of the slice's place among the visible ones.
                let index = screen
                    .slices
                    .iter()
                    .filter(|s| !s.hidden)
                    .position(|s| s.id == item.id)
                    .unwrap_or(0);
                slice_rows(&mut rows, &screen.id, slice, ctx);
                card_rows(&mut rows, &screen.id, slice, index, ctx);
            }
        }
        Some(item) => {
            if let Some(found) = screen.masks.iter().find(|m| m.id == item.id) {
                let point = selection.points.last().copied().unwrap_or(0);
                mask_rows(&mut rows, &screen.id, found, point, ctx.display);
            }
        }
        None if selection.surfaces.len() > 1 => {
            rows.push(Row::new(
                Word::with("vj.ao.selectionCount", selection.surfaces.len()),
                Body::Note,
            ));
        }
        None => screen_rows(&mut rows, ctx),
    }
    rows
}

fn head(rows: &mut Vec<Row>, key: &'static str) {
    rows.push(Row::new(k(key), Body::Head));
}

/// What a slice cuts: the composition, or a group or layer of the grid. A layer in a group says so.
fn source_word(vj: &Vj, source: &SliceSource) -> Word {
    let layer_word = |vj: &Vj, at: usize| {
        vj.layers[at]
            .name
            .as_ref()
            .map_or(Word::with("vj.layer.default", at + 1), |n| {
                Word::Raw(n.clone())
            })
    };
    let group_word = |vj: &Vj, at: usize| {
        vj.groups[at]
            .name
            .as_ref()
            .map_or(Word::with("vj.group.default", at + 1), |n| {
                Word::Raw(n.clone())
            })
    };
    match source {
        SliceSource::Composition => k("setup.video.sourceComposition"),
        SliceSource::Group(id) => vj
            .groups
            .iter()
            .position(|g| g.id == *id)
            .map_or(Word::Raw(id.clone()), |at| group_word(vj, at)),
        SliceSource::Layer(id) => {
            let Some(at) = vj.layers.iter().position(|l| l.id == *id) else {
                return Word::Raw(id.clone());
            };
            let layer = layer_word(vj, at);
            match vj.group_of(&vj.layers[at]) {
                Some(group) => {
                    let group = vj.groups.iter().position(|g| g.id == group.id);
                    group.map_or(layer.clone(), |g| {
                        Word::args(
                            "setup.video.sourceInGroup",
                            vec![
                                Arg::Word(Box::new(layer.clone())),
                                Arg::Word(Box::new(group_word(vj, g))),
                            ],
                        )
                    })
                }
                None => layer,
            }
        }
    }
}

/// The dropdown that chooses the picture a slice cuts. A source that is gone shows as missing and
/// counts as the composition until another is chosen.
fn source_row(rows: &mut Vec<Row>, screen: &str, slice: &Slice, vj: &Vj) {
    let choices = SliceSource::choices(vj);
    let mut options: Vec<Word> = choices.iter().map(|c| source_word(vj, c)).collect();
    let mut current = choices.iter().position(|c| *c == slice.source);
    if current.is_none() {
        // Gone: it is shown as it is drawn, the whole composition.
        current = Some(0);
        options[0] = k("setup.video.sourceComposition");
    }
    let (sid, id) = (screen.to_owned(), slice.id.clone());
    rows.push(
        Row::new(k("setup.video.source"), Body::Select { options, current })
            .hint(k("setup.video.sourceHint"))
            .picking(move |at| {
                choices.get(at).map_or(Outcome::Nothing, |source| {
                    mapping(
                        &sid,
                        MappingOp::SetSource {
                            id: id.clone(),
                            source: source.clone(),
                        },
                    )
                })
            }),
    );
}

fn slice_rows(rows: &mut Vec<Row>, screen: &str, slice: &Slice, ctx: &Context<'_>) {
    let (sid, id) = (screen.to_owned(), slice.id.clone());
    rows.push(
        Row::new(
            k("setup.video.sliceName"),
            Body::Text {
                value: slice.name.clone(),
                placeholder: None,
            },
        )
        .typing({
            let (sid, id) = (sid.clone(), id.clone());
            move |text| {
                mapping(
                    &sid,
                    MappingOp::Rename {
                        id: id.clone(),
                        name: text.into(),
                    },
                )
            }
        }),
    );
    let (hide, reset, remove) = (
        {
            let (sid, id, hidden) = (sid.clone(), id.clone(), slice.hidden);
            Rc::new(move |()| {
                mapping(
                    &sid,
                    MappingOp::SetHidden {
                        id: id.clone(),
                        hidden: !hidden,
                    },
                )
            }) as Do<()>
        },
        {
            let (sid, id) = (sid.clone(), id.clone());
            Rc::new(move |()| mapping(&sid, MappingOp::ResetCorners { id: id.clone() })) as Do<()>
        },
        {
            let (sid, id) = (sid.clone(), id.clone());
            Rc::new(move |()| {
                Outcome::Edit(
                    Request::Mapping {
                        screen: sid.clone(),
                        op: MappingOp::Remove { id: id.clone() },
                    },
                    After::Clear,
                )
            }) as Do<()>
        },
    );
    rows.push(menu(vec![
        Some((key(k("setup.video.hide"), slice.hidden, false), hide)),
        Some((key(k("setup.video.resetCorners"), false, false), reset)),
        None,
        Some((key(k("setup.video.removeSlice"), false, false), remove)),
    ]));
    if let Some(vj) = ctx.vj {
        source_row(rows, &sid, slice, vj);
    }
    head(rows, "setup.video.inputValues");
    let input = slice.input;
    let fields = [
        (
            "setup.video.field.x",
            RectField::X,
            input.x,
            ctx.picture.width,
        ),
        (
            "setup.video.field.y",
            RectField::Y,
            input.y,
            ctx.picture.height,
        ),
        (
            "setup.video.field.width",
            RectField::Width,
            input.width,
            ctx.picture.width,
        ),
        (
            "setup.video.field.height",
            RectField::Height,
            input.height,
            ctx.picture.height,
        ),
    ];
    for (label, field, value, of) in fields {
        let (sid, id, size) = (sid.clone(), id.clone(), ctx.picture);
        rows.push(
            Row::new(
                k(label),
                Body::Text {
                    value: px(value, of),
                    placeholder: None,
                },
            )
            .typing(move |text| {
                mapping(
                    &sid,
                    MappingOp::SetInputValue {
                        id: id.clone(),
                        field,
                        text: text.into(),
                        size,
                    },
                )
            }),
        );
    }
    let of = id.clone();
    let turn = angle_row(slice.rotation, &sid, move |text| {
        MappingOp::SetInputRotation {
            id: of.clone(),
            text,
        }
    });
    rows.push(turn);
    head(rows, "setup.video.cornerValues");
    let (of, size) = (id.clone(), ctx.display);
    let tilt = tilt_of(&slice.corners, size.width / size.height.max(1.0));
    let turn = angle_row(tilt, &sid, move |text| MappingOp::SetOutputRotation {
        id: of.clone(),
        text,
        size,
    });
    rows.push(turn);
    let names = [
        "setup.video.cornerName.topLeft",
        "setup.video.cornerName.topRight",
        "setup.video.cornerName.bottomRight",
        "setup.video.cornerName.bottomLeft",
    ];
    for (corner, name) in names.into_iter().enumerate() {
        for (axis, label) in [
            (Axis::X, "setup.video.cornerAxis.x"),
            (Axis::Y, "setup.video.cornerAxis.y"),
        ] {
            let point = slice.corners[corner];
            let (value, of) = match axis {
                Axis::X => (point.x, ctx.display.width),
                Axis::Y => (point.y, ctx.display.height),
            };
            let (sid, id, size) = (sid.clone(), id.clone(), ctx.display);
            rows.push(
                Row::new(
                    Word::args(label, vec![Arg::Key(name)]),
                    Body::Text {
                        value: px(value, of),
                        placeholder: None,
                    },
                )
                .typing(move |text| {
                    mapping(
                        &sid,
                        MappingOp::SetCornerValue {
                            id: id.clone(),
                            corner,
                            axis,
                            text: text.into(),
                            size,
                        },
                    )
                }),
            );
        }
    }
    mesh_rows(rows, &sid, slice);
    head(rows, "setup.video.softEdge");
    let edge = slice.soft_edge;
    let edges = [
        ("setup.video.edge.left", EdgeField::Left, percent(edge.left)),
        (
            "setup.video.edge.right",
            EdgeField::Right,
            percent(edge.right),
        ),
        ("setup.video.edge.top", EdgeField::Top, percent(edge.top)),
        (
            "setup.video.edge.bottom",
            EdgeField::Bottom,
            percent(edge.bottom),
        ),
        (
            "setup.video.edge.gamma",
            EdgeField::Gamma,
            format!("{}", edge.gamma),
        ),
    ];
    for (label, field, value) in edges {
        let (sid, id) = (sid.clone(), id.clone());
        rows.push(
            Row::new(
                k(label),
                Body::Text {
                    value,
                    placeholder: None,
                },
            )
            .typing(move |text| {
                mapping(
                    &sid,
                    MappingOp::SetSoftEdge {
                        id: id.clone(),
                        field,
                        text: text.into(),
                    },
                )
            }),
        );
    }
    rows.push(
        Row::new(
            Word::raw(""),
            Body::Keys(vec![key(
                k("setup.video.blendOverlaps"),
                false,
                !ctx.overlaps,
            )]),
        )
        .pressing(vec![Rc::new(|()| {
            Outcome::Edit(Request::Screen(ScreenOp::BlendOverlaps), After::Nothing)
        })]),
    );
    rows.push(Row::new(k("setup.video.blendOverlapsHint"), Body::Note));
    pixel_rows(rows, &sid, slice);
}

/// The cells of the mesh that bends the slice: 1 by 1 is none.
fn mesh_rows(rows: &mut Vec<Row>, screen: &str, slice: &Slice) {
    head(rows, "setup.video.mesh");
    let (columns, down) = slice.mesh.as_ref().map_or((1, 1), |m| (m.columns, m.rows));
    let cells = || Body::Select {
        options: (1..=MAX_MESH_CELLS)
            .map(|n| Word::raw(n.to_string()))
            .collect(),
        current: None,
    };
    for (label, across) in [
        ("setup.video.meshColumns", true),
        ("setup.video.meshRows", false),
    ] {
        let mut body = cells();
        if let Body::Select { current, .. } = &mut body {
            *current = Some(usize::from(if across { columns } else { down }) - 1);
        }
        let (sid, id) = (screen.to_owned(), slice.id.clone());
        rows.push(Row::new(k(label), body).picking(move |at| {
            let picked = at as u8 + 1;
            let (columns, rows) = if across {
                (picked, down)
            } else {
                (columns, picked)
            };
            Outcome::Edit(
                Request::Mapping {
                    screen: sid.clone(),
                    op: MappingOp::SetMesh {
                        id: id.clone(),
                        columns,
                        rows,
                    },
                },
                // The points picked are others in the new grid.
                After::Points(Vec::new()),
            )
        }));
    }
    rows.push(Row::new(k("setup.video.meshHint"), Body::Note));
    if let Some(mesh) = &slice.mesh {
        let (sid, id) = (screen.to_owned(), slice.id.clone());
        rows.push(
            Row::new(k("setup.video.meshSmooth"), Body::Flag(mesh.smooth)).flipping(
                move |smooth| {
                    mapping(
                        &sid,
                        MappingOp::SetMeshSmooth {
                            id: id.clone(),
                            smooth,
                        },
                    )
                },
            ),
        );
    }
}

/// The edits of a slice's pixel mapping: the map as it is, with the one change.
struct PixelEdit {
    screen: String,
    slice: String,
    map: PixelMap,
}

impl PixelEdit {
    fn with(&self, change: impl FnOnce(&mut PixelMap)) -> Outcome {
        let mut map = self.map.clone();
        change(&mut map);
        self.set(Some(map))
    }

    fn set(&self, pixels: Option<PixelMap>) -> Outcome {
        mapping(
            &self.screen,
            MappingOp::SetPixels {
                id: self.slice.clone(),
                pixels,
            },
        )
    }
}

/// A typed number of the pixel mapping.
fn pixel_number(
    label: &'static str,
    value: u16,
    edit: &Rc<PixelEdit>,
    set: fn(&mut PixelMap, u16),
) -> Row {
    let edit = Rc::clone(edit);
    Row::new(
        k(label),
        Body::Text {
            value: value.to_string(),
            placeholder: None,
        },
    )
    .typing(move |text| {
        text.trim()
            .parse()
            .map_or(Outcome::Nothing, |v| edit.with(|map| set(map, v)))
    })
}

/// A dropdown of one of the choices of the pixel mapping.
fn pixel_choice<T: Copy + PartialEq + 'static>(
    label: &'static str,
    all: &'static [(T, &'static str)],
    current: T,
    edit: &Rc<PixelEdit>,
    set: fn(&mut PixelMap, T),
) -> Row {
    let edit = Rc::clone(edit);
    // A name with a dot is a key to translate; the others are the names of the hardware.
    let word = |name: &'static str| {
        if name.contains('.') {
            k(name)
        } else {
            Word::raw(name)
        }
    };
    Row::new(
        k(label),
        Body::Select {
            options: all.iter().map(|(_, name)| word(name)).collect(),
            current: all.iter().position(|(choice, _)| *choice == current),
        },
    )
    .picking(move |at| {
        all.get(at).map_or(Outcome::Nothing, |(choice, _)| {
            edit.with(|map| set(map, *choice))
        })
    })
}

const WIRINGS: [(PixelWiring, &str); 4] = [
    (PixelWiring::Rows, "vj.pixels.wiring.rows"),
    (PixelWiring::RowsZigzag, "vj.pixels.wiring.rowsZigzag"),
    (PixelWiring::Columns, "vj.pixels.wiring.columns"),
    (PixelWiring::ColumnsZigzag, "vj.pixels.wiring.columnsZigzag"),
];
const STARTS: [(PixelStart, &str); 4] = [
    (PixelStart::TopLeft, "setup.video.cornerName.topLeft"),
    (PixelStart::TopRight, "setup.video.cornerName.topRight"),
    (
        PixelStart::BottomRight,
        "setup.video.cornerName.bottomRight",
    ),
    (PixelStart::BottomLeft, "setup.video.cornerName.bottomLeft"),
];
const ORDERS: [(PixelOrder, &str); 8] = [
    (PixelOrder::Rgb, "RGB"),
    (PixelOrder::Rbg, "RBG"),
    (PixelOrder::Grb, "GRB"),
    (PixelOrder::Gbr, "GBR"),
    (PixelOrder::Brg, "BRG"),
    (PixelOrder::Bgr, "BGR"),
    (PixelOrder::Rgbw, "RGBW"),
    (PixelOrder::Grbw, "GRBW"),
];
const PROTOCOLS: [(DmxProtocol, &str); 2] = [
    (DmxProtocol::Artnet, "Art-Net"),
    (DmxProtocol::Sacn, "sACN"),
];

/// The LEDs the slice is sent to over DMX.
fn pixel_rows(rows: &mut Vec<Row>, screen: &str, slice: &Slice) {
    head(rows, "vj.pixels.title");
    let edit = Rc::new(PixelEdit {
        screen: screen.into(),
        slice: slice.id.clone(),
        map: slice.pixels.clone().unwrap_or_default(),
    });
    rows.push(
        Row::new(k("vj.pixels.on"), Body::Flag(slice.pixels.is_some())).flipping({
            let edit = Rc::clone(&edit);
            move |on| edit.set(on.then(|| edit.map.clone()))
        }),
    );
    rows.push(Row::new(k("vj.pixels.note"), Body::Note));
    let Some(map) = &slice.pixels else {
        return;
    };
    let (universe, channel) = map.end();
    rows.extend([
        pixel_number("vj.pixels.columns", map.columns, &edit, |m, v| {
            m.columns = v;
        }),
        pixel_number("vj.pixels.rows", map.rows, &edit, |m, v| m.rows = v),
        pixel_choice("vj.pixels.wiring", &WIRINGS, map.wiring, &edit, |m, v| {
            m.wiring = v;
        }),
        pixel_choice("vj.pixels.start", &STARTS, map.start, &edit, |m, v| {
            m.start = v;
        }),
        pixel_choice("vj.pixels.order", &ORDERS, map.order, &edit, |m, v| {
            m.order = v;
        }),
        pixel_choice(
            "vj.pixels.protocol",
            &PROTOCOLS,
            map.protocol,
            &edit,
            |m, v| m.protocol = v,
        ),
        Row::new(
            k("vj.pixels.host"),
            Body::Text {
                value: map.host.clone(),
                placeholder: Some(Word::raw("192.168.1.50")),
            },
        )
        .typing({
            let edit = Rc::clone(&edit);
            move |text| edit.with(|map| map.host = text.into())
        }),
        pixel_number("vj.pixels.universe", map.universe, &edit, |m, v| {
            m.universe = v;
        }),
        pixel_number("vj.pixels.channel", map.channel, &edit, |m, v| {
            m.channel = v;
        }),
        Row::new(
            k("vj.pixels.level"),
            Body::Slider {
                text: percent(map.level),
                fraction: map.level,
            },
        )
        .sliding({
            let edit = Rc::clone(&edit);
            move |level| edit.with(|map| map.level = level)
        })
        .typing({
            let edit = Rc::clone(&edit);
            move |text| {
                text.trim()
                    .trim_end_matches('%')
                    .trim()
                    .parse::<f32>()
                    .map_or(Outcome::Nothing, |v| edit.with(|m| m.level = v / 100.0))
            }
        }),
        Row::new(
            k("vj.pixels.gamma"),
            Body::Text {
                value: map.gamma.to_string(),
                placeholder: None,
            },
        )
        .typing({
            let edit = Rc::clone(&edit);
            move |text| {
                text.trim()
                    .replace(',', ".")
                    .parse()
                    .map_or(Outcome::Nothing, |v| edit.with(|m| m.gamma = v))
            }
        }),
        Row::new(
            k("vj.pixels.end"),
            Body::Fact(Word::raw(format!("{universe}:{channel}"))),
        ),
    ]);
}

/// The ready-made shapes of a mask, with the key of the word for each.
const MASK_SHAPES: [(MaskShape, &str); 9] = [
    (MaskShape::Rectangle, "setup.video.shape.rectangle"),
    (MaskShape::Circle, "setup.video.shape.circle"),
    (MaskShape::Ellipse, "setup.video.shape.ellipse"),
    (MaskShape::Triangle, "setup.video.shape.triangle"),
    (MaskShape::Diamond, "setup.video.shape.diamond"),
    (MaskShape::Pentagon, "setup.video.shape.pentagon"),
    (MaskShape::Hexagon, "setup.video.shape.hexagon"),
    (MaskShape::Octagon, "setup.video.shape.octagon"),
    (MaskShape::Star, "setup.video.shape.star"),
];

fn mask_rows(rows: &mut Vec<Row>, screen: &str, mask_: &Mask, point: usize, display: Size) {
    let (sid, id) = (screen.to_owned(), mask_.id.clone());
    let last = mask_.points.len().saturating_sub(1);
    let at = point.min(last);
    rows.push(
        Row::new(
            k("setup.video.maskName"),
            Body::Text {
                value: mask_.name.clone(),
                placeholder: None,
            },
        )
        .typing({
            let (sid, id) = (sid.clone(), id.clone());
            move |text| {
                mask(
                    &sid,
                    MaskOp::Rename {
                        id: id.clone(),
                        name: text.into(),
                    },
                    After::Nothing,
                )
            }
        }),
    );
    let op = |op: MaskOp, after: After| -> Do<()> {
        let sid = sid.clone();
        Rc::new(move |()| mask(&sid, op.clone(), after.clone()))
    };
    rows.push(
        Row::new(k("setup.video.invertMask"), Body::Flag(mask_.invert)).flipping({
            let (sid, id) = (sid.clone(), id.clone());
            move |invert| {
                mask(
                    &sid,
                    MaskOp::SetInvert {
                        id: id.clone(),
                        invert,
                    },
                    After::Nothing,
                )
            }
        }),
    );
    rows.push(
        Row::new(k("setup.video.smoothMask"), Body::Flag(mask_.smooth))
            .hint(k("setup.video.smoothMaskHint"))
            .flipping({
                let (sid, id) = (sid.clone(), id.clone());
                move |smooth| {
                    mask(
                        &sid,
                        MaskOp::SetSmooth {
                            id: id.clone(),
                            smooth,
                        },
                        After::Nothing,
                    )
                }
            }),
    );
    let shapes = MASK_SHAPES;
    rows.push(
        Row::new(
            k("setup.video.maskShape"),
            Body::Select {
                options: shapes.iter().map(|(_, name)| k(name)).collect(),
                current: None,
            },
        )
        .hint(k("setup.video.maskShapeHint"))
        .picking({
            let (sid, id) = (sid.clone(), id.clone());
            move |at| {
                shapes.get(at).map_or(Outcome::Nothing, |(shape, _)| {
                    mask(
                        &sid,
                        MaskOp::SetShape {
                            id: id.clone(),
                            shape: *shape,
                            size: display,
                        },
                        After::Nothing,
                    )
                })
            }
        }),
    );
    rows.push(menu(vec![
        Some((
            key(k("setup.video.hide"), mask_.hidden, false),
            op(
                MaskOp::SetHidden {
                    id: id.clone(),
                    hidden: !mask_.hidden,
                },
                After::Nothing,
            ),
        )),
        Some((
            key(k("setup.video.addPoint"), false, false),
            op(
                MaskOp::AddPoint {
                    id: id.clone(),
                    after: at,
                },
                After::Points(vec![point + 1]),
            ),
        )),
        Some((
            key(k("setup.video.removePoint"), false, mask_.points.len() <= 3),
            op(
                MaskOp::RemovePoint {
                    id: id.clone(),
                    index: at,
                },
                After::Points(vec![point.saturating_sub(1)]),
            ),
        )),
        Some((
            key(k("setup.video.fillMask"), false, false),
            op(MaskOp::Fill { id: id.clone() }, After::Nothing),
        )),
        None,
        Some((
            key(k("setup.video.removeMask"), false, false),
            op(MaskOp::Remove { id }, After::Clear),
        )),
    ]));
    rows.push(Row::new(k("setup.video.maskNote"), Body::Note));
}

fn screen_note(status: &ScreenStatus) -> Word {
    if let Some(error) = &status.error {
        Word::with("setup.video.error", error)
    } else if status.missing {
        k("setup.video.missing")
    } else if status.open {
        k("setup.video.open")
    } else if status.chosen.is_some() {
        k("setup.video.closed")
    } else {
        k("setup.video.offNote")
    }
}

/// How a display is named in its select.
fn display_label(display: &Display, index: usize) -> Word {
    let choice = Word::args(
        "setup.video.choice",
        vec![
            Arg::Text((index + 1).to_string()),
            Arg::Text(display.width.to_string()),
            Arg::Text(display.height.to_string()),
        ],
    );
    if display.main {
        Word::args("setup.video.thisScreen", vec![Arg::Word(Box::new(choice))])
    } else {
        choice
    }
}

fn screen_rows(rows: &mut Vec<Row>, ctx: &Context<'_>) {
    let screen = ctx.screen;
    let sid = screen.id.clone();
    rows.push(
        Row::new(
            k("setup.video.screenName"),
            Body::Text {
                value: screen.name.clone(),
                placeholder: None,
            },
        )
        .typing({
            let sid = sid.clone();
            move |text| {
                screen_op(
                    ScreenOp::Rename {
                        id: sid.clone(),
                        name: text.into(),
                    },
                    After::Nothing,
                )
            }
        }),
    );
    rows.push(
        Row::new(k("vj.ao.screenOutput"), Body::Flag(screen.enabled)).flipping({
            let sid = sid.clone();
            move |enabled| {
                screen_op(
                    ScreenOp::Enable {
                        id: sid.clone(),
                        enabled,
                    },
                    After::Nothing,
                )
            }
        }),
    );
    let status = ctx
        .status
        .and_then(|status| status.screens.iter().find(|s| s.id == screen.id));
    if let Some(status) = status {
        let displays = ctx.status.map_or(&[][..], |s| &s.displays[..]);
        let chosen = status.chosen.clone();
        let mut options = vec![k("setup.video.off")];
        options.extend(
            displays
                .iter()
                .enumerate()
                .map(|(i, d)| display_label(d, i)),
        );
        let mut current = Some(0);
        if let Some(id) = &chosen {
            current = displays.iter().position(|d| d.id == *id).map(|at| at + 1);
            if current.is_none() {
                options.push(Word::with("setup.video.disconnected", id));
                current = Some(options.len() - 1);
            }
        }
        let ids: Vec<String> = displays.iter().map(|d| d.id.clone()).collect();
        rows.push(
            Row::new(k("setup.video.display"), Body::Select { options, current }).picking({
                let sid = sid.clone();
                move |at| match at {
                    0 => screen_op(
                        ScreenOp::Display {
                            id: sid.clone(),
                            display: None,
                        },
                        After::Nothing,
                    ),
                    at => ids.get(at - 1).map_or(Outcome::Nothing, |id| {
                        screen_op(
                            ScreenOp::Display {
                                id: sid.clone(),
                                display: Some(id.clone()),
                            },
                            After::Nothing,
                        )
                    }),
                }
            }),
        );
        let mode = match status.fullscreen {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        };
        let windowed = Row::new(
            k("setup.video.windowMode"),
            Body::Select {
                options: vec![
                    k("setup.video.automatic"),
                    k("setup.video.fullscreen"),
                    k("vj.menu.windowed"),
                ],
                current: Some(mode),
            },
        )
        .picking({
            let sid = sid.clone();
            move |at| {
                screen_op(
                    ScreenOp::Fullscreen {
                        id: sid.clone(),
                        fullscreen: match at {
                            0 => None,
                            1 => Some(true),
                            _ => Some(false),
                        },
                    },
                    After::Nothing,
                )
            }
        });
        rows.push(windowed);
        if mode == 0 {
            rows.push(Row::new(k("setup.video.mainNote"), Body::Note));
        }
        rows.push(Row::new(screen_note(status), Body::Note));
    }
    rows.push(Row::new(
        k("vj.ao.slices"),
        Body::Fact(Word::raw(screen.slices.len().to_string())),
    ));
    rows.push(Row::new(
        k("vj.ao.masks"),
        Body::Fact(Word::raw(screen.masks.len().to_string())),
    ));
    if let Some(decoding) = ctx.status.and_then(|s| s.decoding.as_ref()) {
        rows.push(Row::new(
            if decoding == "cpu" {
                k("setup.video.decodingCpu")
            } else {
                Word::with("setup.video.decodingGpu", decoding)
            },
            Body::Note,
        ));
    }
    if screen.id != MAIN_SCREEN {
        rows.push(
            Row::new(
                Word::raw(""),
                Body::Keys(vec![key(k("setup.video.removeScreen"), false, false)]),
            )
            .pressing(vec![Rc::new(move |()| {
                screen_op(
                    ScreenOp::Remove { id: sid.clone() },
                    After::Screen(MAIN_SCREEN.into()),
                )
            })]),
        );
    }
}

/// The edits of one slice's test card: the card as it is, with the one change.
struct CardEdit {
    screen: String,
    slice: String,
    card: TestCard,
}

impl CardEdit {
    fn with(&self, change: impl FnOnce(&mut TestCard)) -> Outcome {
        let mut card = self.card.clone();
        change(&mut card);
        mapping(
            &self.screen,
            MappingOp::SetTestCard {
                id: self.slice.clone(),
                card,
            },
        )
    }
}

const MODES: [(CardMode, &str); 7] = [
    (CardMode::Pattern, "vj.card.mode.pattern"),
    (CardMode::Red, "vj.card.mode.red"),
    (CardMode::Green, "vj.card.mode.green"),
    (CardMode::Blue, "vj.card.mode.blue"),
    (CardMode::White, "vj.card.mode.white"),
    (CardMode::Black, "vj.card.mode.black"),
    (CardMode::Custom, "vj.card.mode.custom"),
];
const SCHEMES: [(Scheme, &str); 4] = [
    (Scheme::Vivid, "vj.card.scheme.vivid"),
    (Scheme::Dark, "vj.card.scheme.dark"),
    (Scheme::Light, "vj.card.scheme.light"),
    (Scheme::Contrast, "vj.card.scheme.contrast"),
];
const NUMBERINGS: [(Numbering, &str); 3] = [
    (Numbering::Alpha, "vj.card.numbering.alpha"),
    (Numbering::Dotted, "vj.card.numbering.dotted"),
    (Numbering::Sequence, "vj.card.numbering.sequence"),
];
const PRESETS: [u32; 3] = [64, 104, 128];
const WIDTHS: [u32; 5] = [1, 2, 3, 4, 6];
const LABEL_Y: (u32, u32) = (0, 100);
const LOGO_SIZE: (u32, u32) = (10, 60);

fn along(fraction: f32, (min, max): (u32, u32)) -> u32 {
    (min as f32 + (max - min) as f32 * fraction).round() as u32
}

fn slider(
    label: &'static str,
    value: u32,
    range: (u32, u32),
    edit: &Rc<CardEdit>,
    set: fn(&mut TestCard, u32),
) -> Row {
    let fraction = (value.saturating_sub(range.0)) as f32 / (range.1 - range.0) as f32;
    Row::new(
        k(label),
        Body::Slider {
            text: value.to_string(),
            fraction: fraction.clamp(0.0, 1.0),
        },
    )
    .sliding({
        let edit = Rc::clone(edit);
        move |f| edit.with(|card| set(card, along(f, range)))
    })
    .typing({
        let edit = Rc::clone(edit);
        move |text| {
            text.trim().parse::<u32>().map_or(Outcome::Nothing, |v| {
                edit.with(|card| set(card, v.clamp(range.0, range.1)))
            })
        }
    })
}

/// A dropdown of switches of the card, with a tick on each that is on.
fn chips(label: Word, list: Vec<Chip>, edit: &Rc<CardEdit>) -> Row {
    let keys: Vec<Key> = list
        .iter()
        .map(|(text, on, _)| key(k(text), *on, false))
        .collect();
    let summary = Word::summary(
        keys.iter()
            .filter(|key| key.on)
            .map(|key| key.text.clone())
            .collect(),
        k("setup.video.off"),
    );
    let acts = list
        .into_iter()
        .map(|(_, _, flip)| {
            let edit = Rc::clone(edit);
            Rc::new(move |()| edit.with(flip)) as Do<()>
        })
        .collect();
    Row::new(label, Body::Multi { keys, summary }).pressing(acts)
}

/// A switch of the card on its own row.
fn flag(label: &'static str, on: bool, edit: &Rc<CardEdit>, set: fn(&mut TestCard, bool)) -> Row {
    Row::new(k(label), Body::Flag(on)).flipping({
        let edit = Rc::clone(edit);
        move |on| edit.with(|c| set(c, on))
    })
}

fn card_rows(rows: &mut Vec<Row>, screen: &str, slice: &Slice, index: usize, ctx: &Context<'_>) {
    let card = &slice.test_card;
    let edit = Rc::new(CardEdit {
        screen: screen.into(),
        slice: slice.id.clone(),
        card: card.clone(),
    });
    head(rows, "vj.card.title");
    rows.push(flag("vj.card.show", card.show, &edit, |c, on| c.show = on));
    rows.push(Row::new(k("vj.card.showNote"), Body::Note));
    rows.push(
        Row::new(
            k("vj.card.mode"),
            Body::Select {
                options: MODES.iter().map(|(_, key)| k(key)).collect(),
                current: MODES.iter().position(|(m, _)| *m == card.mode),
            },
        )
        .picking({
            let edit = Rc::clone(&edit);
            move |at| {
                MODES
                    .get(at)
                    .map_or(Outcome::Nothing, |(m, _)| edit.with(|c| c.mode = *m))
            }
        }),
    );
    let colour = |label: &'static str, value: String, set: fn(&mut TestCard, String)| {
        let edit = Rc::clone(&edit);
        Row::new(k(label), Body::Colour(value)).typing(move |text| {
            let text = text.trim().to_owned();
            edit.with(|c| set(c, text))
        })
    };
    if card.mode == CardMode::Custom {
        rows.push(colour("vj.card.custom", card.custom.clone(), |c, v| {
            c.custom = v
        }));
    }
    if card.mode == CardMode::Pattern {
        let preset = if card.cabinet_width == card.cabinet_height {
            PRESETS
                .iter()
                .position(|p| *p == card.cabinet_width)
                .map(|at| at + 1)
        } else {
            None
        };
        let mut options = vec![k("vj.card.presetCustom")];
        options.extend(PRESETS.iter().map(|p| Word::raw(p.to_string())));
        rows.push(
            Row::new(
                k("vj.card.cabinet"),
                Body::Select {
                    options,
                    current: Some(preset.unwrap_or(0)),
                },
            )
            .hint(k("vj.card.cabinetHint"))
            .picking({
                let edit = Rc::clone(&edit);
                move |at| match at.checked_sub(1).and_then(|i| PRESETS.get(i)) {
                    Some(&side) => edit.with(|c| {
                        c.cabinet_width = side;
                        c.cabinet_height = side;
                    }),
                    None => Outcome::Nothing,
                }
            }),
        );
        for (label, value, set) in [
            (
                "setup.video.field.width",
                card.cabinet_width,
                (|c: &mut TestCard, v| c.cabinet_width = v) as fn(&mut TestCard, u32),
            ),
            ("setup.video.field.height", card.cabinet_height, |c, v| {
                c.cabinet_height = v
            }),
        ] {
            let edit = Rc::clone(&edit);
            rows.push(
                Row::new(
                    k(label),
                    Body::Text {
                        value: value.to_string(),
                        placeholder: None,
                    },
                )
                .typing(move |text| {
                    text.trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|v| *v > 0)
                        .map_or(Outcome::Nothing, |v| edit.with(|c| set(c, v)))
                }),
            );
        }
        let base = if card.base.is_empty() {
            crate::video::video_card_base(index)
        } else {
            card.base.clone()
        };
        let base_now = base.clone();
        rows.push(colour("vj.card.base", base, |c, v| c.base = v));
        // Off keeps the colour it has now, which is then its own.
        rows.push(
            Row::new(k("vj.card.auto"), Body::Flag(card.base.is_empty())).flipping({
                let (edit, base) = (Rc::clone(&edit), base_now);
                move |on| edit.with(|c| c.base = if on { String::new() } else { base.clone() })
            }),
        );
        rows.push(
            Row::new(
                k("vj.card.scheme"),
                Body::Select {
                    options: SCHEMES.iter().map(|(_, key)| k(key)).collect(),
                    current: SCHEMES.iter().position(|(s, _)| *s == card.scheme),
                },
            )
            .picking({
                let edit = Rc::clone(&edit);
                move |at| {
                    SCHEMES
                        .get(at)
                        .map_or(Outcome::Nothing, |(s, _)| edit.with(|c| c.scheme = *s))
                }
            }),
        );
        rows.push(
            Row::new(
                k("vj.card.numbering"),
                Body::Select {
                    options: NUMBERINGS.iter().map(|(_, key)| k(key)).collect(),
                    current: Some(
                        NUMBERINGS
                            .iter()
                            .position(|(n, _)| *n == card.numbering)
                            .unwrap_or(0),
                    ),
                },
            )
            .picking({
                let edit = Rc::clone(&edit);
                move |at| {
                    NUMBERINGS
                        .get(at)
                        .map_or(Outcome::Nothing, |(n, _)| edit.with(|c| c.numbering = *n))
                }
            }),
        );
        let l = card.layers;
        rows.push(chips(
            k("vj.card.layers"),
            vec![
                ("vj.card.layer.grid", l.grid, |c| {
                    c.layers.grid = !c.layers.grid
                }),
                ("vj.card.layer.numbers", l.numbers, |c| {
                    c.layers.numbers = !c.layers.numbers
                }),
                ("vj.card.layer.circle", l.circle, |c| {
                    c.layers.circle = !c.layers.circle
                }),
                ("vj.card.layer.diagonals", l.diagonals, |c| {
                    c.layers.diagonals = !c.layers.diagonals
                }),
                ("vj.card.layer.crosshair", l.crosshair, |c| {
                    c.layers.crosshair = !c.layers.crosshair
                }),
                ("vj.card.layer.label", l.label, |c| {
                    c.layers.label = !c.layers.label
                }),
                ("vj.card.layer.bars", l.bars, |c| {
                    c.layers.bars = !c.layers.bars
                }),
                ("vj.card.layer.motion", l.motion, |c| {
                    c.layers.motion = !c.layers.motion
                }),
            ],
            &edit,
        ));
        rows.push(
            Row::new(
                k("vj.card.guide"),
                Body::Select {
                    options: WIDTHS.iter().map(|w| Word::raw(w.to_string())).collect(),
                    current: Some(
                        WIDTHS
                            .iter()
                            .position(|w| *w == card.guide_width)
                            .unwrap_or(1),
                    ),
                },
            )
            .hint(k("vj.card.guideHint"))
            .picking({
                let edit = Rc::clone(&edit);
                move |at| {
                    WIDTHS
                        .get(at)
                        .map_or(Outcome::Nothing, |w| edit.with(|c| c.guide_width = *w))
                }
            }),
        );
        if l.label {
            rows.push(chips(
                k("vj.card.label"),
                vec![
                    ("vj.card.showName", card.show_name, |c| {
                        c.show_name = !c.show_name
                    }),
                    ("vj.card.showResolution", card.show_resolution, |c| {
                        c.show_resolution = !c.show_resolution
                    }),
                    ("vj.card.plate", card.label_plate, |c| {
                        c.label_plate = !c.label_plate
                    }),
                ],
                &edit,
            ));
            rows.push(slider(
                "vj.card.labelY",
                card.label_y,
                LABEL_Y,
                &edit,
                |c, v| c.label_y = v,
            ));
        }
        rows.push(flag("vj.card.logo", card.show_logo, &edit, |c, on| {
            c.show_logo = on
        }));
        if card.show_logo {
            let mut options = vec![k("vj.card.logoNone")];
            options.extend(ctx.images.iter().map(|(_, name)| Word::raw(name.clone())));
            let current = ctx
                .images
                .iter()
                .position(|(id, _)| *id == card.logo)
                .map_or(0, |at| at + 1);
            let ids: Vec<String> = ctx.images.iter().map(|(id, _)| id.clone()).collect();
            rows.push(
                Row::new(
                    k("vj.card.logoImage"),
                    Body::Select {
                        options,
                        current: Some(current),
                    },
                )
                .picking({
                    let edit = Rc::clone(&edit);
                    move |at| {
                        let logo = at
                            .checked_sub(1)
                            .and_then(|i| ids.get(i))
                            .cloned()
                            .unwrap_or_default();
                        edit.with(|c| c.logo = logo)
                    }
                }),
            );
            rows.push(
                Row::new(
                    Word::raw(""),
                    Body::Keys(vec![key(k("vj.card.logoImport"), false, false)]),
                )
                .pressing(vec![{
                    let (screen, slice, card) =
                        (screen.to_owned(), slice.id.clone(), Box::new(card.clone()));
                    Rc::new(move |()| {
                        Outcome::Edit(
                            Request::ImportLogo {
                                screen: screen.clone(),
                                slice: slice.clone(),
                                card: card.clone(),
                            },
                            After::Nothing,
                        )
                    })
                }]),
            );
            rows.push(colour(
                "vj.card.logoBack",
                card.logo_back.clone(),
                |c, v| c.logo_back = v,
            ));
            rows.push(slider(
                "vj.card.logoSize",
                card.logo_size,
                LOGO_SIZE,
                &edit,
                |c, v| c.logo_size = v,
            ));
        }
    }
    rows.push(
        Row::new(
            Word::raw(""),
            Body::Keys(vec![key(k("vj.card.copy"), false, false)]),
        )
        .hint(k("vj.card.copyHint"))
        .pressing(vec![{
            let (screen, id) = (screen.to_owned(), slice.id.clone());
            Rc::new(move |()| mapping(&screen, MappingOp::CopyTestCard { id: id.clone() }))
        }]),
    );
}

#[cfg(test)]
mod tests;
