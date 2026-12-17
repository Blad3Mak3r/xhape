# VJ Credits generator

Design for a generator that rolls end credits (or a lineup, sponsor list, track list) over a transparent background.
Researched on 2026-12-17 from the current code; nothing is implemented yet. Follow
[vj-improvements.md](vj-improvements.md) rules: backend owns the logic, every string through `@tr`, the generator is
documented in `docs/vj-generators.md` under a heading ending in `` `credits` ``.

## What it is for

A VJ needs credits for: closing a show (cast, crew, thanks), a rolling sponsor list, a festival lineup, a track
list ("now playing"), and a lower-third of names that change on the beat. The Text Block cannot do it well: one
free-form string, no structure, no motion, no import.

## What Xhape already gives us

- `Generator` enum in `crates/xhape-project/src/generator.rs` (serde `kind`), validated there, drawn on the CPU in
  `crates/xhape-video/src/generate.rs` (`index` picks the picture id, `picture` draws it). The `Text` variant is the
  model: fonts, style, size, colour, opacity, align, position, rotation, tracking, leading, `MAX_TEXT = 4000`.
- `xhape-text` already shapes and rasterises a `Block` (lines, tracking, leading, emoji, font fallback) to RGBA over a
  clear background. Credits are many `Block`s (or one tall block) drawn at an offset: no new text engine.
- `Moment` gives `elapsed` (since launch) and `beats` (grid clock), so motion can follow seconds or the beat.
- The clip has a **Duration** (generators have no file length), with loop / once / tempo already working.
- Inspectors are built in the backend (`xhape-app/src/vj_view/inspector/`) and drawn by Slint; modulation and
  presets exist for numbers.
- No CSV code exists besides the cue-sheet export; the CSV reader is new (use the `csv` crate, or a 40-line RFC 4180
  parser to avoid a dependency; recommend the crate, it handles quotes and BOM).

## Data model

Credits are structured, not one string:

```
Generator::Credits {
  entries: Vec<CreditEntry>,      // ordered
  layout: CreditsLayout,          // see below
  motion: CreditsMotion,          // Roll | Crawl | Pages | Static
  speed: f32,                     // Roll/Crawl: screens per 10 s? see Open questions
  sync: CreditsSync,              // Seconds | Beats (speed follows the grid clock)
  page_beats: f32,                // Pages: beats each page stays
  fade: f32,                      // Pages / edges fade in/out, share of the step or of the height
  // look: font, style, size (heading + body), colours (heading / role / name), opacity, align,
  // column_gap, spacing between entries / sections, position_x/y, tracking, leading
}
CreditEntry { kind: Heading | Role | Spacer | Image?, role: String, names: Vec<String> }
```

An entry is one of: a **heading** ("Cast"), a **role + names** line ("Director — Ana Ruiz"), a **names-only** line, or a
**spacer**. A role with several names lists them one per line under the role (the classic film layout) or on one
line separated by a bullet, by a layout option.

Layouts: `twoColumn` (role right-aligned | name left-aligned around a centre gutter, the classic look), `stacked`
(role small above the name, centred), `plain` (one centred column). Limits: at most 2000 entries, 200 chars per cell
(validation in the project crate, as `MAX_TEXT`).

Format: a new serde variant is additive, so older files still open; bump the project format version only if the
project-format doc requires it for new `kind`s (check `docs/project-format.md` versioning rule).

## Motion

All motion is a pure function of `Moment` (as Outline/Chaser), so the picture id is the integer scroll pixel (a
static or slow roll costs little; the picture is redrawn only when the pixel moves).

- **Roll**: the whole list scrolls bottom to top. Speed in *screens per second* or, with sync Beats, *beats per
  screen*. Starts below the frame and ends fully above it; with the clip set to loop it restarts. A "fit to clip
  Duration" toggle sets the speed so the roll takes exactly the clip's Duration (the most useful for a show: set
  3:00, the credits end when the clip does).
- **Crawl**: same, left to right / right to left, one line (a lineup ticker).
- **Pages**: one section (heading + its entries) at a time, each held `page_beats`, with fade in/out; steps on the
  grid beats like Text Block's Advance.
- **Static**: all entries at once (a title card).

Rendering: lay out the whole list once to a tall bitmap (cached by hash of content + look + size, like the text
cache), then each frame copies a window of it at the scroll offset. Very long credits (thousands of lines at 4K) must
not become one giant texture: cap at `MAX_SIDE` of `xhape-text` (4096) per chunk and lay out in chunks, or draw only
the visible entries each frame (preferred: compute each entry's y, rasterise only those intersecting the frame).

## The editor ("interfaz dedicada")

A dedicated window, opened from the clip inspector (button **Edit credits…**) and from double-clicking the clip,
like the Graph Editor / Advanced Output windows. Backend-owned model; Slint only draws it and sends intents.

Layout (Bench Instrument look, DESIGN.md):

- **Left: table of entries** (Kind | Role | Names). Add row, delete, drag to reorder (all backend ops that return the
  new state, as `cue_edit`), multi-select, duplicate, move up/down, undo/redo through the project history. Heading
  rows span the width and look different. Inline cell editing; Tab moves to the next cell; Enter adds a row.
- **Right: live preview** of the credits at the composition's shape, with a playhead/scrub slider and play/pause so
  the roll can be checked without launching the clip. The preview calls the same `generate::picture` as the output.
- **Top bar**: Import CSV…, Export CSV…, layout / motion pickers, speed, "fit to clip duration".
- **Bottom**: totals (entries, sections, roll length in seconds at the current speed).

The clip inspector keeps the look controls (font, colours, size, alignment, motion, speed), as Text Block does; the
window holds the content. Keyboard: Ctrl+Enter applies like Text Block's box.

## CSV import / export

Backend op `credits_import_csv(path, mapping, mode) -> new state`, `credits_export_csv(path)`.

- Columns recognised by header, case-insensitive, EN/ES: `section|sección|heading`, `role|cargo|rol`,
  `name|nombre`; extra columns ignored. No header → first column role, second name.
- Rows with the same role and empty role cells group names under the previous role; a row with only a section value
  starts a heading. A blank line is a spacer.
- Delimiter auto-detected (`,` `;` tab, since Spanish Excel writes `;`); UTF-8 with or without BOM; Windows-1252
  fallback; quoted fields with embedded newlines.
- Mode: **replace** or **append**. The import shows a preview dialog (first rows, detected columns, row count,
  warnings: skipped rows over the limit, empty names) before applying, one undo step.
- Later (not v1): paste from clipboard (TSV from a spreadsheet) into the table; link the CSV by path so the credits
  update when the file changes (like linked media; offline never errors); plain `.txt` import.

## Phases (one PR each, in order)

1. **C1 model + draw**: `Generator::Credits`, validation, `generate.rs` drawing for Static and Roll with the two
   layouts, unit tests (layout, scroll index, empty list draws nothing), docs section, modulation of speed, size,
   opacity, position.
2. **C2 motion**: Crawl, Pages, beats sync, fit-to-duration, fades.
3. **C3 editor window**: table + preview + ops (add / move / delete / duplicate), `@tr` strings and `.po`.
4. **C4 CSV**: import with preview dialog, export, delimiter and encoding detection, tests with fixtures.
5. **C5 polish**: paste from clipboard, linked CSV, presets (classic film, festival lineup, sponsor list).

## Open questions for Blade

1. Roll direction and style: is the classic film roll (bottom to top, two columns) the main look, or more a lineup /
   sponsor list? (Affects default layout; both are planned.)
2. Speed unit: screens per second vs "fit to clip duration" as the default. Recommended: fit to duration on by default.
3. Images / logos in the credits (sponsor logos): v1 text only, logos later through linked media? Recommended: later.
4. CSV: is `section, role, name` the right shape for your data, and do you usually have `;` files from Excel?
5. Should the editor be one window per clip, or a docked panel in the VJ screen? Recommended: window, as the Graph Editor.
