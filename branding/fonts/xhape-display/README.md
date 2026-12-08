# Xhape Display

The typeface of the Xhape interface: a squared, rounded display face drawn for Xhape, born from the timecode figures.
Nine static weights, Thin (100) to Black (900), 381 characters: ASCII, Latin-1 and Latin Extended-A, figures,
currency, arrows, fractions, superiors and inferiors, with basic kerning.

![Specimen](specimen.png)

**It is not the logo's typeface.** The wordmark and lockups in [`../../logo/`](../../logo/) keep their own lettering
(converted to paths), and the app's `BrandMark` keeps its current font. See [Fonts](../../README.md#fonts).

## Metrics

| | |
| --- | --- |
| Units per em | 1000 |
| Cap height and ascenders | 700 |
| x-height | 510 |
| Descender | 190 below the baseline |
| Ascent / descent (hhea, typo, win) | 940 / 250, the same in every weight |

- **Tabular figures** in every weight: all ten figures share one advance, so a running timecode never shifts.
  `:`, `;` and `.` share one advance too.
- Advances and side bearings grow with the weight, so heavy weights do not collide and light ones do not drift apart.

## Files

| File | Weight |
| --- | --- |
| `XhapeDisplay-Thin.ttf` | 100 |
| `XhapeDisplay-ExtraLight.ttf` | 200 |
| `XhapeDisplay-Light.ttf` | 300 |
| `XhapeDisplay-Regular.ttf` | 400 |
| `XhapeDisplay-Medium.ttf` | 500 |
| `XhapeDisplay-SemiBold.ttf` | 600 |
| `XhapeDisplay-Bold.ttf` | 700 (RIBBI Bold) |
| `XhapeDisplay-ExtraBold.ttf` | 800 |
| `XhapeDisplay-Black.ttf` | 900 |

Family name `Xhape Display` (typographic family), one subfamily per weight.

## Regenerating

The TTFs are build output of [`build.py`](build.py) and are committed so nothing else needs Python:

```sh
python3 -m pip install fonttools shapely
python3 branding/fonts/xhape-display/build.py branding/fonts/xhape-display
```

Every glyph is a centre-line skeleton stroked at each weight's stem width, so edit a glyph once in `build.py` and
rebuild: all nine weights follow. The script checks coverage, tabular figures and the vertical metrics before it
writes a file. Regenerate `specimen.png` whenever the glyphs change.
