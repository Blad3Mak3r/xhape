//! The rows of the LEDs of a slice, and those of a fixture in the fixtures stage: what both are, a pixel shape, is
//! edited by the same rows.

use std::rc::Rc;

use xhape_project::DmxProtocol;
use xhape_project::mapping::{
    ExtraChannel, Fixture, FixtureOp, MAX_EXTRAS, MappingOp, PixelMap, PixelOrder, PixelShape,
    PixelStart, PixelWiring, SavedFixture, Slice, channel_clashes, fixture_uses,
};

use super::{
    Added, After, Body, Context, Do, Key, LibraryOp, Outcome, Request, Row, head, k, key, mapping,
    menu, percent,
};
use crate::vj_view::advanced::words::Word;

/// The edits of a value sent whole: the value as it is, with the one change.
struct Edit<T> {
    value: T,
    send: Do<T>,
}

impl<T: Clone> Edit<T> {
    fn with(&self, change: impl FnOnce(&mut T)) -> Outcome {
        let mut value = self.value.clone();
        change(&mut value);
        (self.send)(value)
    }
}

type ShapeEdit = Rc<Edit<PixelShape>>;

/// A field with a number of type `V`; what is not one changes nothing.
fn number<T: Clone + 'static, V: std::str::FromStr + ToString>(
    label: Word,
    value: V,
    edit: &Rc<Edit<T>>,
    set: impl Fn(&mut T, V) + 'static,
) -> Row {
    let edit = Rc::clone(edit);
    Row::new(
        label,
        Body::Text {
            value: value.to_string(),
            placeholder: None,
        },
    )
    .typing(move |text| {
        text.trim()
            .replace(',', ".")
            .parse()
            .map_or(Outcome::Nothing, |v| edit.with(|to| set(to, v)))
    })
}

/// A dropdown of one of the choices of the hardware.
fn choice<T: Clone + 'static, V: Copy + PartialEq + 'static>(
    label: &'static str,
    all: &'static [(V, &'static str)],
    current: V,
    edit: &Rc<Edit<T>>,
    set: fn(&mut T, V),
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
            edit.with(|to| set(to, *choice))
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
const ORDERS: [(PixelOrder, &str); 11] = [
    (PixelOrder::Rgb, "RGB"),
    (PixelOrder::Rbg, "RBG"),
    (PixelOrder::Grb, "GRB"),
    (PixelOrder::Gbr, "GBR"),
    (PixelOrder::Brg, "BRG"),
    (PixelOrder::Bgr, "BGR"),
    (PixelOrder::Rgbw, "RGBW"),
    (PixelOrder::Grbw, "GRBW"),
    (PixelOrder::Rgba, "RGBA"),
    (PixelOrder::Rgbwa, "RGBWA"),
    (PixelOrder::White, "vj.pixels.order.white"),
];
const PROTOCOLS: [(DmxProtocol, &str); 2] = [
    (DmxProtocol::Artnet, "Art-Net"),
    (DmxProtocol::Sacn, "sACN"),
];

/// The grid of pixels and what each one is.
fn shape_rows(rows: &mut Vec<Row>, edit: &ShapeEdit) {
    let shape = &edit.value;
    rows.extend([
        number(k("vj.pixels.columns"), shape.columns, edit, |s, v| {
            s.columns = v;
        }),
        number(k("vj.pixels.rows"), shape.rows, edit, |s, v| s.rows = v),
        choice("vj.pixels.wiring", &WIRINGS, shape.wiring, edit, |s, v| {
            s.wiring = v;
        }),
        choice("vj.pixels.start", &STARTS, shape.start, edit, |s, v| {
            s.start = v;
        }),
        choice("vj.pixels.order", &ORDERS, shape.order, edit, |s, v| {
            s.order = v;
        }),
        number(k("vj.pixels.gamma"), shape.gamma, edit, |s, v| s.gamma = v),
    ]);
}

/// Moves fixed channel `at` of the ones before the pixels, or after them, a place up or down, past the pixels too.
fn shift(shape: &mut PixelShape, after: bool, at: usize, up: bool) {
    let (list, other) = if after {
        (&mut shape.after, &mut shape.before)
    } else {
        (&mut shape.before, &mut shape.after)
    };
    let last = list.len() - 1;
    match (up, after) {
        (true, true) if at == 0 => other.push(list.remove(0)),
        (false, false) if at == last => other.insert(0, list.remove(at)),
        (true, _) if at > 0 => list.swap(at, at - 1),
        (false, _) if at < last => list.swap(at, at + 1),
        _ => {}
    }
}

/// The fixed channels before or after the pixels: the name, the value and what to do with each.
fn extra_rows(rows: &mut Vec<Row>, edit: &ShapeEdit, after: bool) {
    fn list(shape: &mut PixelShape, after: bool) -> &mut Vec<ExtraChannel> {
        if after {
            &mut shape.after
        } else {
            &mut shape.before
        }
    }
    let shape = &edit.value;
    let (extras, from) = if after {
        (&shape.after, shape.channels() - shape.after.len())
    } else {
        (&shape.before, 0)
    };
    for (at, extra) in extras.iter().enumerate() {
        rows.push(
            Row::new(
                Word::with("vj.fixture.extra", from + at + 1),
                Body::Text {
                    value: extra.name.clone(),
                    placeholder: Some(k("vj.fixture.extraName")),
                },
            )
            .typing({
                let edit = Rc::clone(edit);
                move |text| edit.with(|s| list(s, after)[at].name = text.into())
            }),
        );
        rows.push(number(
            k("vj.fixture.extraValue"),
            extra.value,
            edit,
            move |s, v| list(s, after)[at].value = v,
        ));
        let act = |change: fn(&mut PixelShape, bool, usize)| -> Do<()> {
            let edit = Rc::clone(edit);
            Rc::new(move |()| edit.with(|s| change(s, after, at)))
        };
        let (top, bottom) = (!after && at == 0, after && at + 1 == extras.len());
        rows.push(menu(vec![
            Some((
                key(k("vj.fixture.moveUp"), false, top),
                act(|s, after, at| shift(s, after, at, true)),
            )),
            Some((
                key(k("vj.fixture.moveDown"), false, bottom),
                act(|s, after, at| shift(s, after, at, false)),
            )),
            None,
            Some((
                key(k("vj.fixture.removeExtra"), false, false),
                act(|s, after, at| {
                    list(s, after).remove(at);
                }),
            )),
        ]));
    }
}

/// Every channel of a fixture in its order: the fixed ones, and where the pixels are among them.
fn channel_rows(rows: &mut Vec<Row>, edit: &ShapeEdit) {
    let shape = &edit.value;
    head(rows, "vj.fixture.channels");
    rows.push(Row::new(k("vj.fixture.channelsNote"), Body::Note));
    extra_rows(rows, edit, false);
    let first = shape.before.len() + 1;
    let last = shape.channels() - shape.after.len();
    rows.push(Row::new(
        k("vj.fixture.pixels"),
        Body::Fact(Word::raw(if first == last {
            first.to_string()
        } else {
            format!("{first} – {last}")
        })),
    ));
    extra_rows(rows, edit, true);
    let add = |after: bool| -> Do<()> {
        let edit = Rc::clone(edit);
        Rc::new(move |()| {
            edit.with(|s| {
                let extra = ExtraChannel {
                    name: "Dimmer".into(),
                    value: 255,
                };
                if after {
                    s.after.push(extra);
                } else {
                    s.before.push(extra);
                }
            })
        })
    };
    let entry = |name, after, count: usize| -> Option<(Key, Do<()>)> {
        Some((key(k(name), false, count >= MAX_EXTRAS), add(after)))
    };
    let mut row = menu(vec![
        entry("vj.fixture.addBefore", false, shape.before.len()),
        entry("vj.fixture.addAfter", true, shape.after.len()),
    ]);
    if let Body::Menu { title, .. } = &mut row.body {
        *title = k("vj.fixture.addExtra");
    }
    rows.push(row);
}

/// The LEDs the slice is sent to over DMX.
pub(super) fn pixel_rows(rows: &mut Vec<Row>, screen: &str, slice: &Slice, ctx: &Context<'_>) {
    head(rows, "vj.pixels.title");
    let set = {
        let (screen, id) = (screen.to_owned(), slice.id.clone());
        Rc::new(move |pixels: Option<PixelMap>| {
            let id = id.clone();
            mapping(&screen, MappingOp::SetPixels { id, pixels })
        })
    };
    let edit = Rc::new(Edit {
        value: slice.pixels.clone().unwrap_or_default(),
        send: {
            let set = Rc::clone(&set);
            Rc::new(move |map| set(Some(map)))
        },
    });
    rows.push(
        Row::new(k("vj.pixels.on"), Body::Flag(slice.pixels.is_some())).flipping({
            let edit = Rc::clone(&edit);
            move |on| set(on.then(|| edit.value.clone()))
        }),
    );
    rows.push(Row::new(k("vj.pixels.note"), Body::Note));
    let Some(map) = &slice.pixels else {
        return;
    };
    let clashes = channel_clashes(ctx.screens, &slice.id);
    if !clashes.is_empty() {
        rows.push(Row::new(
            k("vj.pixels.clash"),
            Body::Fact(Word::raw(clashes.join(", "))),
        ));
    }
    fixture_choice(rows, slice, &edit, ctx);
    rows.extend([
        choice(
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
        number(k("vj.pixels.universe"), map.universe, &edit, |m, v| {
            m.universe = v;
        }),
        number(k("vj.pixels.channel"), map.channel, &edit, |m, v| {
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
    ]);
    let (universe, channel) = map.end();
    rows.push(Row::new(
        k("vj.pixels.end"),
        Body::Fact(Word::raw(format!("{universe}:{channel}"))),
    ));
}

/// The fixture a slice uses, or the rows of a shape of its own.
fn fixture_choice(
    rows: &mut Vec<Row>,
    slice: &Slice,
    edit: &Rc<Edit<PixelMap>>,
    ctx: &Context<'_>,
) {
    let map = &edit.value;
    let ids: Vec<String> = ctx.fixtures.iter().map(|f| f.id.clone()).collect();
    let at = ids.iter().position(|id| map.fixture.as_ref() == Some(id));
    let mut options = vec![k("vj.fixture.own")];
    options.extend(ctx.fixtures.iter().map(|f| Word::raw(&f.name)));
    rows.push(
        Row::new(
            k("vj.fixture.title"),
            Body::Select {
                options,
                current: Some(at.map_or(0, |at| at + 1)),
            },
        )
        .picking({
            let edit = Rc::clone(edit);
            move |at| {
                edit.with(|map| map.fixture = at.checked_sub(1).and_then(|at| ids.get(at)).cloned())
            }
        }),
    );
    if let Some(fixture) = at.map(|at| &ctx.fixtures[at]) {
        rows.push(Row::new(
            k("vj.fixture.size"),
            Body::Fact(Word::raw(format!(
                "{} × {}",
                map.shape.columns, map.shape.rows
            ))),
        ));
        let id = fixture.id.clone();
        rows.push(one_key("vj.fixture.edit", move |()| {
            Outcome::ShowFixture(id.clone())
        }));
        return;
    }
    let shape: ShapeEdit = Rc::new(Edit {
        value: map.shape.clone(),
        send: {
            let edit = Rc::clone(edit);
            Rc::new(move |shape| edit.with(|map| map.shape = shape))
        },
    });
    shape_rows(rows, &shape);
    // Left by a fixture that is gone; they are added in the fixture's own editor.
    if !(map.shape.before.is_empty() && map.shape.after.is_empty()) {
        channel_rows(rows, &shape);
    }
    let slice = slice.id.clone();
    rows.push(one_key("vj.fixture.fromSlice", move |()| {
        let slice = slice.clone();
        Outcome::Edit(
            Request::Fixture(FixtureOp::FromSlice { slice }),
            After::Nothing,
        )
    }));
}

fn one_key(name: &'static str, act: impl Fn(()) -> Outcome + 'static) -> Row {
    Row::new(Word::raw(""), Body::Keys(vec![key(k(name), false, false)]))
        .pressing(vec![Rc::new(act)])
}

/// The rows of the fixtures stage: the fixture shown, then those kept on this computer.
pub(in super::super) fn fixture_rows(fixture: Option<&Fixture>, ctx: &Context<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(fixture) = fixture {
        one_fixture(&mut rows, fixture, ctx);
    }
    head(&mut rows, "vj.fixture.library");
    rows.push(Row::new(k("vj.fixture.libraryNote"), Body::Note));
    for saved in ctx.library {
        let (name, add) = (saved.name.clone(), saved.clone());
        rows.push(
            Row::new(
                Word::raw(&saved.name),
                Body::Keys(vec![
                    key(k("vj.fixture.use"), false, false),
                    key(k("vj.fixture.forget"), false, false),
                ]),
            )
            .pressing(vec![
                Rc::new(move |()| {
                    let op = FixtureOp::Add {
                        name: Some(add.name.clone()),
                        shape: add.shape.clone(),
                    };
                    Outcome::Edit(Request::Fixture(op), After::Last(Added::Fixture))
                }),
                Rc::new(move |()| Outcome::Library(LibraryOp::Remove(name.clone()))),
            ]),
        );
    }
    rows
}

fn one_fixture(rows: &mut Vec<Row>, fixture: &Fixture, ctx: &Context<'_>) {
    let id = fixture.id.clone();
    let op = |op: FixtureOp, after: After| Outcome::Edit(Request::Fixture(op), after);
    rows.push(
        Row::new(
            k("vj.fixture.name"),
            Body::Text {
                value: fixture.name.clone(),
                placeholder: None,
            },
        )
        .typing({
            let id = id.clone();
            move |text| {
                let (id, name) = (id.clone(), text.into());
                op(FixtureOp::Rename { id, name }, After::Nothing)
            }
        }),
    );
    let act = |what: FixtureOp, after: After| -> Do<()> {
        Rc::new(move |()| op(what.clone(), after.clone()))
    };
    let saved = SavedFixture {
        name: fixture.name.clone(),
        shape: fixture.shape.clone(),
    };
    rows.push(menu(vec![
        Some((
            key(k("vj.fixture.duplicate"), false, false),
            act(
                FixtureOp::Duplicate { id: id.clone() },
                After::Last(Added::Fixture),
            ),
        )),
        Some((
            key(k("vj.fixture.save"), false, false),
            Rc::new(move |()| Outcome::Library(LibraryOp::Save(saved.clone()))),
        )),
        None,
        Some((
            key(k("vj.fixture.remove"), false, false),
            act(FixtureOp::Remove { id: id.clone() }, After::Nothing),
        )),
    ]));
    let edit: ShapeEdit = Rc::new(Edit {
        value: fixture.shape.clone(),
        send: Rc::new(move |shape| {
            let id = id.clone();
            op(FixtureOp::SetShape { id, shape }, After::Nothing)
        }),
    });
    shape_rows(rows, &edit);
    channel_rows(rows, &edit);
    rows.push(Row::new(
        k("vj.fixture.total"),
        Body::Fact(Word::raw(fixture.shape.channels().to_string())),
    ));
    rows.push(Row::new(
        k("vj.fixture.uses"),
        Body::Fact(Word::raw(
            fixture_uses(ctx.screens, &fixture.id).to_string(),
        )),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(name: &str) -> ExtraChannel {
        ExtraChannel {
            name: name.into(),
            value: 1,
        }
    }

    #[test]
    fn a_fixed_channel_should_move_past_the_pixels_and_stop_at_the_ends() {
        let mut shape = PixelShape {
            before: vec![extra("a"), extra("b")],
            ..PixelShape::default()
        };
        let names = |shape: &PixelShape| {
            let of =
                |list: &[ExtraChannel]| list.iter().map(|e| e.name.as_str()).collect::<String>();
            format!("{}|{}", of(&shape.before), of(&shape.after))
        };
        let mut go = |after, at, up| {
            shift(&mut shape, after, at, up);
            names(&shape)
        };
        assert_eq!(go(false, 0, true), "ab|");
        assert_eq!(go(false, 1, true), "ba|");
        assert_eq!(go(false, 1, false), "b|a");
        assert_eq!(go(true, 0, false), "b|a");
        assert_eq!(go(false, 0, false), "|ba");
        assert_eq!(go(true, 1, true), "|ab");
        assert_eq!(go(true, 0, true), "a|b");
    }
}
