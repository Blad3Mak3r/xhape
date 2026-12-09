# Slint UI migration plan

Decision of the owner on 2026-12-07: Xhape drops Tauri and the React/TypeScript UI. The desktop app becomes a native
Rust program whose whole interface is written in Slint (`.slint` files), and the backend is a plain Rust API that the
UI calls directly. The new UI must reproduce at least **95 %** of the current look and behaviour (see
[Parity](#parity)). This plan supersedes the "keep Tauri v2 + React" note in
[vj-improvements.md](vj-improvements.md); the items of that plan still apply to the backend.

Every agent (Claude Code, Codex) and every contributor follows this file. Work in the order of the phases; name the
item ids (`S1`, `U4`…) in the branch description, the commits' body and the PR.

## Rules for working from this plan

- All migration work goes to the `native-ui` branch: every PR of this plan targets `native-ui` (stacked PRs target the branch below them), and `native-ui` merges into `main` only at the switch-over ([S9](#phase-s9-switch-over-and-removal)). Keep `native-ui` up to date by merging `main` into it.
- Re-check the evidence first: file and line references are from 2026-12-07 and will move.
- When an item lands, set its **Status** to `done (#PR)`; when the owner drops it, `dropped` with one line of why.
- Until [S9](#phase-s9-switch-over-and-removal) the Tauri app stays the shipped app and keeps working after every PR.
  The Slint app grows next to it as a second binary. Nothing is deleted before the switch-over.
- **The backend owns the logic, more than ever.** Slint is only the view: everything the React code computes today
  (undo history, selection rules, snapping, layout maths, key handling, formatting of numbers that is not plain
  display) moves into Rust, into `xhape-app` or the logic crates, never into `.slint` code.
- `.slint` files hold the components, the design tokens and the layout. Rust glue (models, callbacks, globals) lives
  in the `xhape-ui` crate and only converts between `xhape-app` types and Slint types.
- Skills: `slint` for every `.slint` file and its Rust glue, plus `ponytail`, `rust-best-practices` and `impeccable`
  (UI polish and parity reviews) as AGENTS.md says. Name the skills used in every PR.
- i18n: every user-facing string goes through `@tr()`; English stays the source language and Spanish the second (see
  [U2](#phase-s2-slint-shell-and-design-system)).
- Describe features by what Xhape does or lacks, never by comparison with another product.

## Target architecture

```
src-tauri/                      (renamed to app/ at S9)
  crates/
    xhape-core, -project, -audio, -engine, -video, -render, ...   unchanged logic crates
    xhape-app     NEW  the application API: owns all runtime state, one method per former command,
                       an event bus instead of emit/Channel, platform paths, dialogs, opener, updater
    xhape-ui      NEW  the Slint UI: ui/**/*.slint, the Rust glue, windows, monitors as wgpu textures
  src/            the Tauri app crate: a thin adapter over xhape-app until S9, then removed
```

- **`xhape-app`** has no UI toolkit dependency. `App` holds what Tauri's `.manage(...)` holds today
  (`SharedSession`, `SharedOutput`, `SharedGrid`, `SharedVideoOutput`, preferences, analysis, control, …) and
  exposes plain methods returning `Result<T, AppError>`. Long work runs on its own threads or a small worker pool,
  not on `tauri::async_runtime`.
- **Events.** One `enum AppEvent` (project changed, timeline advanced, media progress, control learned, startup
  step, …) and the streamed states that are `Channel`s today (position, peaks, live state, grid state, monitors,
  hardware, recording…) are published through `xhape_app::Events`: subscribers register a callback or a
  `crossbeam` receiver. The Tauri adapter forwards them to `emit`/`Channel`; the Slint UI forwards them to the event
  loop with `slint::invoke_from_event_loop` and coalesces high-rate streams to one update per frame.
- **Paths.** `xhape_app::paths` resolves the data and log folders with `dirs` under the same identifier
  (`app.xhape.desktop`), so preferences, recents, recovery, layouts, libraries and logs of existing users are found
  unchanged.
- **Undo/redo** moves from `src/state/doc.ts` (whole-project snapshots, limit 200) into `xhape-app`, with the same
  limit and the same rule of what enters the history (`apply`), and a separate history for the video output setup.
- **Windows.** Slint with the winit backend (`backend-winit`, `unstable-winit-030`). Launcher, welcome, editor,
  Graph Editor and advanced output are Slint windows. Output/projector windows stay plain wgpu surfaces made by
  `xhape-render` from the window handle (`WinitWindowAccessor`), as today from the Tauri window.
- **GPU sharing.** Slint `renderer-femtovg-wgpu` with `unstable-wgpu-30` (Slint ≥ 1.19, wgpu 30 like
  `xhape-render`): the UI and the compositor share one wgpu `Device`, and the VJ monitors, the output preview, the
  Graph Editor thumbnails and the preview are `slint::Image`s made from `wgpu::Texture`s, with no copy to the CPU and
  no IPC. The CPU monitor path stays as a fallback where the GPU path fails (Intel Gen7 GL, see `graphics.rs`).
- **Custom drawing.** Waveforms are rasterised in Rust from the peaks into image tiles (as `wave.worker.ts` does
  now); the ruler, fades, envelopes and Graph Editor wires use Slint `Path`; the dot-matrix font and icons become
  SVG/`Path` assets.
- **Dialogs, opener, updater.** `rfd` for file dialogs, `open` for opening folders and links,
  `cargo-packager` for the installers and `cargo-packager-updater` for updates, reading the same `latest.json` and
  the same minisign public key, so installed copies update across the switch.
- **OS file drops** come from winit (`DroppedFile` / `HoveredFile`) through the window's event hook and reach the
  existing `drop_commands` logic.
- **Licence.** Xhape is GPL-3.0-or-later and uses Slint under its GPLv3 option; no extra attribution is required.
  Add `AboutSlint` to the About dialog anyway.

## Phase S0: plan and tooling

| Id | Item | Status |
| --- | --- | --- |
| S0.1 | This plan. | done (this PR) |
| S0.2 | Install the official Slint skill (`slint-ui/ai-plugins`, `skills/slint`) in the project: `.agents/skills/slint`, linked into `.claude/skills/`, locked in `skills-lock.json`; list it in AGENTS.md. | done (this PR) |

## Phase S1: decouple the backend from Tauri

Each item moves a group of command modules out of `src-tauri/src` into `xhape-app`, leaving the Tauri command a
one-line call. The Tauri app keeps working and its tests pass after every item. Order: foundations first, then from
the least to the most coupled; the video output and monitor items go last because the VJ performance work (R10/R11
of the VJ plan) is changing them now: coordinate with it before starting S1.9.
`xhape-app` methods are blocking; the caller (the Tauri adapter now, the Slint glue later) chooses the thread.
Streams that are a `tauri::ipc::Channel` today become a callback argument of the `App` method.

| Id | Item | Evidence (2026-12-07) | Status |
| --- | --- | --- | --- |
| S1.1 | `xhape-app` crate: `App` state container, `AppError`, `Events` bus, `paths` (replaces the 15 `app.path()` calls); Tauri adapter that forwards events. Pilot: move `preferences`, `recents`, `startup`. | `lib.rs:67-90`, `preferences/`, `recents.rs`, `startup.rs` | done (this PR) |
| S1.2 | Project session and editing: `commands.rs` (38 commands), `drop_commands`, `media_commands`, `media_progress`, `recovery`, `watch`. `Watches` (the `Channel` streaming of `watch.rs`) stayed in the app crate and moved in S1.4; only `Changes` moved here. | `commands.rs`, `recovery.rs` | done (this PR) |
| S1.3 | Undo/redo history ported to Rust (`xhape-app`), with the semantics and tests of `src/state/doc.ts` and `outputHistory.ts`: project history (limit 200), gestures, video output history, dirty state. The React UI keeps its own history until X1; the Slint UI uses this one. | `src/state/doc.ts`, `src/state/outputHistory.ts` | done (this PR) |
| S1.4 | Transport, devices, audio routing, export, analysis, modulation, timecode in. | `transport_commands/`, `device_commands.rs`, `audio_commands.rs`, `export_commands.rs`, `analysis.rs`, `modulation.rs`, `timecode_in.rs` | done (this PR) |
| S1.5 | Show, Live, control (MIDI/OSC learn and dispatch), OSC API, DMX. | `show_commands.rs`, `live_commands.rs`, `control/`, `osc_api.rs`. The Tauri commands stay in `show_commands.rs`, `live_commands.rs` and `control_commands.rs`; the mappings runner (`VjInput`) and the VJ pads were hooks until S1.7 (done), and the voice gate on transport commands until S1.6 (done). | done (this PR) |
| S1.6 | Voice. `VoiceState` is an `App` field (`xhape_app::voice`, `voice_jobs.rs`); the Tauri commands stay in `voice_commands.rs`. The voice gate on the transport and show commands is direct, and `project_new`, `project_open` and `project_close` take the voice transition and stop the output themselves. The preflight asks the display check of the video output directly. | `voice_commands/`, `voice_jobs.rs`, `assets/operator-test.*` | done (this PR) |
| S1.7 | VJ grid, launch, beat clock, Link, layouts, library, presets, media tempos (`vj_media_tempos` already moved in S1.2), audio, OSC feedback, hardware. | `vj_commands/`, `vj_*.rs`. `xhape_app::vj` holds the grid (`SharedGrid` is an `App` field), the beat clock, Link, the mappings runner (`VjRunner`, folded into the control dispatcher; the `VjInput` trait is gone), the sound, the OSC feedback, layouts, library, presets and the hardware watch. The Tauri commands stay in `vj_commands.rs`, `vj_layout_commands.rs`, `vj_library_commands.rs` and `vj_presets_commands.rs`; `vj_commands/frames.rs` moved in S1.9. The video probes, the video file and the open output windows reach it directly. | done (this PR) |
| S1.8 | Graph Editor commands and preview/thumbnail renderers. | `graph_commands.rs`, `graph_commands/`. `xhape_app::graph` holds the commands and the preview and thumbnail renderers (`Preview` and `Thumbnails` are `App` fields; the pictures are `Vec<u8>`, which the Tauri commands wrap in `tauri::ipc::Response`). The Tauri commands stay in `graph_commands.rs`. What the preview takes from the show (the frame of the show feed, the pictures of media nodes, the composition size) comes from `xhape_app::video` directly. | done (this PR) |
| S1.9 | Video: probes, cache, conversion, output windows, cards, monitors, recording. The output window code takes a raw window handle (`HasWindowHandle + HasDisplayHandle`) instead of a Tauri `Window`. | `video_commands.rs`, `video_output/`, `vj_record.rs`, `vj_commands/frames.rs`. `xhape_app::video` holds the probes and cache (`SharedProbes`, which also knows the video cache folder, `paths.cache/video`), the output windows and their render threads (`SharedVideoOutput`), the monitors' frame streams (`FrameStreams`), recording (`SharedRecording`) and snapshots; all are `App` fields. The platform gives the windows through the `Windowing` trait (displays, opening a window, the main thread, the surface frame latency) and tells the app of a window resized or closed with `App::output_window_resized` and `App::output_window_gone`; the Tauri crate implements it in `video_windows.rs`. The Tauri commands stay in `video_commands.rs` (the pictures and frames wrapped in `tauri::ipc::Response`). `Hooks` is gone: every hook was replaced by a direct call. | done (this PR) |
| S1.10 | Diagnostics, graphics detection, updater behind a trait (Tauri plugin now, `cargo-packager-updater` later), windows bookkeeping. | `diagnostics/`, `graphics.rs`, `update_commands.rs`, `windows.rs` (and the `commands.rs` timeline guard, `preferences_resolve`). `xhape_app::diagnostics` holds the log setup and rotation, the report and the zip export (the log folder is `App::paths().logs`; opening it stays in the Tauri wrapper, the one platform call). `xhape_app::graphics` holds the preferences, the GPU detection, the state and `output_frame_latency` (which `Windowing` no longer carries); `apply_early` stays in the Tauri crate and applies the variables `graphics::startup` answers. `xhape_app::update` holds `Updater` (check, install with a progress callback), `UpdateInfo` and the refusal while playing; `TauriUpdater` implements it in `update_commands.rs`. `xhape_app::windows` holds `PendingOpen` and which window and route come next (launcher, editor open and close, recovery restore and original); the Tauri crate only builds and closes the webview windows. | done (this PR) |

Done when `src-tauri/src` only holds `#[tauri::command]` wrappers, the event forwarding and the window/plugin setup,
and `cargo test -p xhape-app` covers what moved.

## Phase S2: Slint shell and design system

| Id | Item | Status |
| --- | --- | --- |
| U1 | `xhape-ui` crate and `xhape-slint` binary (Slint 1.19+, winit backend, femtovg-wgpu renderer); window management (launcher, welcome, editor, graph, advanced output); single event-loop bridge from `xhape_app::Events`. The wgpu device comes from the rendering notifier (`gpu::gpu()`); `Windowing` is a stub until V6. | done (this PR) |
| U2 | i18n: a script converts `src/i18n/{en,es}/*.ts` (2,644 keys) into a gettext catalogue (msgctxt = key, msgid = English, msgstr = Spanish), bundled with `slint-build`'s bundled translations; language picked from preferences at start. A test checks every key has both languages and that the committed catalogue is current (`npm run i18n:po` regenerates `crates/xhape-ui/translations/es/LC_MESSAGES/xhape-ui.po`). In `.slint`, write `@tr("key" => "English text")` with the key and text of the tables; `{name}` becomes `{0}`, `{1}` by first appearance in English. | done (this PR) |
| U3 | Design tokens from `DESIGN.md` and `src/styles/base.css` (oklch → sRGB) as a Slint `global Theme`: panel/screen/ink, phosphor green for selected/active, vermilion for live/show, amber, signal; spacing, radii, the `(height <= 820px)` density step; the UI and measure font families chosen at start-up from the CSS stacks (no font bundled); `npm run theme:slint` regenerates the colours from the CSS and a test keeps them equal. | done (this PR) |
| U4 | Base widget kit in `.slint` (`ui/widgets/`, re-exported by `ui/widgets.slint`): buttons, segmented EDIT/LIVE switch, fields (number, timecode, text), select, checkbox, fader, level meter, knob, tabs, dialogs, tooltips, context menus, the menu bar, icons (`npm run icons:slint` turns `src/components/icons.tsx` into `ui/icons/*.svg` and `Icon`). The menus are drawn (`PopupWindow` over our own `MenuPanel`), not the native `MenuBar`/`ContextMenuArea`, which cannot take the look of the bar; the glue answers `MenuNav` (`xhape_ui::apply_widgets!`). `WidgetGallery` (`ui/gallery.slint`) shows every widget in every state; `cargo test -p xhape-ui --test gallery` renders it headless with the software renderer to `XHAPE_GALLERY_DIR` (`u4-gallery*.png`). | done (this PR) |
| U5 | Launcher (`ui/launcher.slint`: scope, dot-matrix readout, startup checks), welcome screen (`ui/welcome.slint`: start cards, templates, recents with filter, recovery copies, delete and discard confirmations), About with `AboutSlint` and the update panel (`ui/about.slint`; the shell's `StubUpdater` finds no release until K2), `ConfirmDialog` and `UnsavedDialog` (`ui/dialogs.slint`; the editor asks before leaving a show with unsaved changes). Links open with `open`, shows are picked and saved with `rfd`. `cargo test -p xhape-ui --test screens` renders them to `XHAPE_GALLERY_DIR` (`u5-*.png`). | done (this PR) |
| U6 | Field behaviours on a real window (the spike checked them headless): select all on focus (`changed has-focus`), Enter accepts, Escape reverts, IME composition (winit forwards it; check CJK and dead keys on each OS), tooltips and the macOS per-window menus, which the spike did not cover. Fix the widgets of U4 where one fails. | open |
| U7 | Xhape Display as the app typeface (owner's decision, 2026-12-08). The fonts are in `branding/fonts/xhape-display/` (nine static TTFs, family `Xhape Display`, regenerated by its `build.py`; see its README). Bundle the weights the theme uses, Regular, SemiBold and Bold (Medium too if a screen asks for 500), with `import "…/XhapeDisplay-Regular.ttf";` in the `.slint` that defines the windows, so every window and the headless tests have them without an installed font; no copy of the files outside `branding/`. `Theme.font-ui` and `Theme.font-measure` become `"Xhape Display"`: its ten figures share one advance and `:`, `;` and `.` share another in every weight, so readouts do not jitter. `theme::fonts()` keeps picking the system family of `--font-ui` but only for the new `Theme.font-brand`. **The logo does not change:** `BrandMark` (`ui/brand.slint`) sets `font-family: Theme.font-brand` explicitly and so keeps the lettering it has today; the SVG wordmark and lockups in `branding/logo/` (Inter Bold, outlined) and `build-brand.py` are not touched; the dot-matrix display stays drawn. A test checks that `BrandMark` does not use `Xhape Display`. Re-check sizes against the U4 gallery and the U5 screens (its widths differ from Segoe UI and Roboto at the 10–13px of `text-key` … `text-body`; fix truncations and widths rather than shrinking the type) and regenerate the `u4-*`/`u5-*`/`c*-*` renders. Update `DESIGN.md` (Typography) for the Slint app; the Tauri app keeps the system stacks until X1. Every screen of Q1 is compared with this typeface, not the system one. | dropped (owner, 2026-12-08: the app keeps the system stacks of `--font-ui` and `--font-measure`; Xhape Display stays in `branding/` only) |

## Phase S3: CUE editor

| Id | Item | Status |
| --- | --- | --- |
| C1 | Faceplate and transport (timecode readout, rate, play/stop/locate, meters, follow). The editor window (`ui/editor.slint`, `src/cue_editor.rs`: frameless, menu bar with the cue show's menus, view switch, faceplate with readout, transport keys and output lamps; `src/editor.rs`: keymap lookup, menus, lamps), opening and saving a show through `xhape_app` with `history::Document` for undo and the unsaved mark, and the transport fed by the position sink (one UI update per frame). The Faceplate of the React app has no meters and no follow toggle (they are in the track headers and the timeline: C2, C3), so neither is here. Menu rows whose screens come later are present and disabled. | done (this PR) |
| C2 | Timeline: tracks header, ruler (time and bars), playhead, zoom/scroll/fit, snap, marquee and multi-selection, drag/move/trim/split with ripple modes, markers, regions, tempo changes. Hit-testing and drag maths in Rust. Part 1 (read only) is done: `ui/timeline.slint` (toolbar, zoom corner, marker and loop rails, track headers with level meters, ruler with time or bar ticks, lanes, playhead with follow, scroll bars, the SELECTION shell and the status bar), `src/timeline.rs` (the glue: models, tile cache, wheel, zoom and fit) and `xhape_app::timeline_view` (`scale`, `lanes`, `tiles`, `marks`, `follow`, `meter`, with unit tests), wired in `cue_editor.rs`. `cargo test -p xhape-ui --test timeline` with `XHAPE_SHOW=<a .xhape>` renders it to `XHAPE_GALLERY_DIR` (`c2-*.png`). Part 2 (editing) is done for the items: `xhape_app::timeline_view::edit` (hit-testing of a press with the trim edges of a clip, picking by box, range and toggle, the magnet with its sources and the grid of the time ruler, `Request` and `App::timeline_edit` over `items_edit`, `clip_edit`, `video_clip_edit`, `item_edit` and `marks_edit`, with unit tests), `TimelineView` gestures (`press`, `pointer`, `release`: click, Shift range, Ctrl toggle, marquee, move by drag with ghosts and the snap guide, trim the edges, Delete with ripple, split at the playhead, Ctrl+A, Esc), the toolbar (Snap, Ripple cycle, Click, BPM field, beats and unit, +Change, add a timeline, tab switch), the track headers (mute, gain fader), the Edit and View menu rows (split, delete, select all, deselect, ripple modes, snap and its sources, zoom, follow) and a SELECTION panel summary. Every edit enters the undo history (`Document::apply`); the ones that read audio run off the UI thread. The detected tempo of a song is shown on its clip. The arrow keys nudge the selection (a frame, 25 with Shift; with nothing selected they move the playhead), the Snap grid steps (automatic, beat, bar, frame, second; `edit::Grid`, `GridStep`) work in the bars view too, and the chevrons of Snap and Ripple open drawn menus (`OptionsButton`, the rows of `editor::snap_rows` and `ripple_rows`, shared with the menu bar; the label of Ripple still cycles the mode, as in React). The rails are editable too: `xhape_app::timeline_view::rails` (hit-testing of a press on the marker lane and the loops and waits rail, with the edges of a region or a loop, the drag maths with the magnet, the region drawn in the empty lane, the popovers of a tempo change and of a wait or loop, and the rows of the context menus, with unit tests; `Request::Marks`, `PutControl`, `RemoveControl`, `AddControl` over `marks_edit`, `control_edit` and `control_add`), `TimelineView` (`rail_press`, `rail_moved`, `rail_released`, Escape to cancel, double click to rename in place, Delete on the picked mark) and `ui/timeline.slint` (`RailPointer`, the rename field, `RailPopover`, the drawn right-click menu: Rename, Colour, Delete, Add marker or tempo change here, Add wait or loop here). Every edit enters the undo history. The menus of the rest are done too: `xhape_app::timeline_view::context` (the rows of the right-click menus of a clip, a lane, a track header, the empty track list and a timeline tab, reusing the generic rows of the rails, `Action` and `editor::rail_rows`, with unit tests; the add-track rows and the events added by double click go through `Request::AddTrack`, `AddEvent`, `AddOrder`, `AddNote` over `cue_edit` and `operator_edit`, and `RemoveTrack`, `MoveTrack`, `RenameTrack`, `RenameClip`, `RenameTimeline`, `RemoveTimeline`, `MoveTimeline`, `DuplicateOrder`, `RemoveOrder`), the timeline tabs (`TimelineTabs` in `ui/timeline.slint`: fixed width, rename in place on a double click, a right-click menu, drag to reorder with `context::drop_index`, a confirmation before a timeline is removed), double click on a notes, MIDI, OSC, DMX or voice lane to add its event, double click on a header name or a clip label to rename in place, and the SELECTION panel summary of a picked mark. The label of a marker or tempo change on the markers rail has its own ground, so a region under it is cut and not drawn through. Pending: the Track and Timeline menus of the bar still have disabled rows, and Add song and Import audio wait for the import dialogs. | done: part 2 for items, nudge, grid steps and option menus; rails; clip, lane, header and tab menus, timeline rename, remove and reorder, events by double click (this PR). The routing picker of the headers is C4's and is done there |
| C3 | Clip blocks: audio (waveform tiles, fades, envelope), video, notes, MIDI, OSC, DMX events; offline media. The blocks of C2 gain what the React ones draw: `xhape_app::timeline_view::blocks` (the fade curves from the mixer's `fade_shape`, the envelope line and its squares with the curve shapes of `gain_at`, the handles and their hit-testing, the drag maths of a fade and of a point, the bands of an offline clip, with unit tests), the lanes carry each clip's fades, curves and envelope, `Slot` the lines in the pixels of the box. Audio and video clips show the fade squares and edge notches when selected or under the pointer (none below 30 px, C6); the fade handles drag with the magnet (`Request::Fade` over `clip_edit` / `video_clip_edit`), the points of the selected audio clip drag in time and level (`EnvelopeMove`), a double click adds one on the clip or removes the one under it, Escape puts a drag back, and a right click on a point lists the curves to the next point and Remove (`context::Spot::Point`, `EnvelopeCurve`, `EnvelopeRemove`, over `item_edit`). An offline clip keeps its name over diagonal bands with the Offline label and no picture. A DMX scene shows the bar of its fade and a dotted tag, a voice order is a box as long as its audio (or a tag with a dashed border before it has any) with its text and status, from `operator_views` (`Media::voice`). Pending: the waveform inside a voice order, the fine drag with Shift, the keyboard on a point, the hover of a handle outside the clip box. `cargo test -p xhape-ui --test timeline` renders `c3-*.png`. | done (this PR) |
| C4 | Inspector and cue/event panels; track routing. The SELECTION panel lists the rows of what is selected: `xhape_app::timeline_view::inspector` (`Panel::of` builds the rows of an audio clip, a video clip, a note, a MIDI event with every message type and MSC, an OSC event with its arguments and destination, a track, and several items; `commit`, `pick` and `press` say what a typed or picked value means, with its validation (timecode with the start offset, numbers, tempo range, bytes, SysEx), and the `Request` it asks for, with unit tests), `ui/inspector.slint` (`InspectorBody`, scrolled, drawing the rows with the widget kit) and `TimelineView::show_inspector`, wired in `cue_editor.rs` (`inspect`). `Request::Item`, `Cue`, `Assign` and `VideoClip` carry the edits over `item_edit`, `cue_edit`, `audio_routing_edit` and `video_clip_edit`, so every one enters the undo history. Track routing: a click on a header selects its track, the output button of a header (named from the project: Programme, Operator, a bus, Silent) selects it and opens the panel, where the output is picked (inherit, silent, programme, operator, the buses). The chevron collapses the panel; 264 px wide up to 1440 px. `cargo test -p xhape-ui --test timeline` renders `c4-*.png`. Part 2 is done: the panels of a DMX scene (destination, position, name, fade, release, the channels as lines of three fields with a remove button) and of a voice order (status, dialogue, type, pronunciation, position, alignment, output, the voice in force, the trims, generate or import, listen, duplicate, add, delete), the MIDI port picker of a MIDI event, the media file line (path, offline, Relink… through a file dialog), Convert to HAP with its progress and Cancel and Detect tempo, the live state of the routing (an output that is not ready, the changes that wait, the audition note), the colour names as tooltips and accessible names, the envelope point pressed on a clip (its curve picker in the panel) and a new empty note opening with the cursor in its text. The logic is `inspector::more` (`Live`, the state the window reads from the application, and `Job`, the work a button asks for) with `Request::Dmx` and `Request::Operator`; `CueEditor` runs the jobs off the UI thread and shows their state (`Jobs`, the conversion progress event). `cargo test -p xhape-ui --test timeline` renders `c4-dmx.png`, `c4-voice.png`, `c4-midi-port.png`, `c4-media-offline.png` (and `-tall` ones of the whole panel). Pending: the voice picker of a voice track and of an order (it needs the provider's list of voices), the microphone recording panel of a manual order, the generated dialogue and the trim as collapsible sections (they are plain rows), the labels of the cells of a DMX channel for a screen reader, and the card of the point (index and gain) over the curve picker. | done (this PR), with the pending above |
| C5 | Live view: cue list, countdowns, go to cue, lock, hold, panic, search, show tools. The Live screen behind the EDIT \| LIVE switch: `xhape_app::live_view` (the rows of the cue list with the state word, progress and colour of each, the standby, playing and notes panels, the row the list follows, `cue_name`, and `Search` over `xhape_engine::cue_search` with its keys, with unit tests), `ui/live.slint` (`LiveScreen`: screen bar with the timeline tabs, Check show, Lock and the hold buttons of the lock and the MIDI panic, the setlist card, standby with its countdown, playing with a bar per clip, notes, the search with its results list, the table with state lamps, kind swatches and the amber outline of the standby cue; `LiveData` is what the glue fills), `src/live.rs` (`LiveView`: the models, written only where a row or a panel changed, one update per frame from the live sink through `Feed`) and `cue_editor.rs` (go to a cue by double click or Enter, the search, the lock through `App::show_lock_set` that blocks the view switch and the edits, the panic through `App::midi_panic` after Stop, also on its shortcut, the cues asked off the UI thread and the state asked for the parked playhead when no output runs). The Edit screen stays instantiated and hidden. `cargo test -p xhape-ui --test live` renders `c5-*.png`. What the prepared show, its dialogs, the cue menu, the voice state and the lock icon needed is C5b. | done (this PR) |
| C5b | Live view, prepared show and the rest of C5. `xhape_app::show_view` (the head with GO and its words, the running order with the state of each entry, the notes, `Voices` and `voice_note` for the state after the name of a voice order, `entry_lines`, `EntryPatch`, `Call`, `plan` and `after` that turn what the Manage setlists dialog did into a `ShowEdit`, `check_lines` for the report of Check show, with unit tests), `ui/show.slint` (`ShowData`; the head, entry notes, running order and Show options of the prepared show, the Manage setlists and Check show dialogs), `ui/live.slint` (the prepared layout: operation on the left and the cue sidebar of three-line rows on the right; the right-click menu of a cue; the voice state under the name; the lock icon, shared with the React icon set), `src/show_screen.rs` (`ShowView`: the models, the selection of the dialog by id) and `cue_editor.rs` (the show watch, Prepare this show off the UI thread on the setlist's own output, GO and Enter, prepare an entry, leave the setlist, the check run off the UI thread and its way to the issue). `Theme.compact` follows the window height (`<= 820px`) for the whole editor. `cargo test -p xhape-ui --test live` renders `c5b-*.png`. Pending: the audio routing strip of the prepared show, the Preferences page an issue of the outputs points to (Check show has no button for it until the window has one), the setlist editor's own controls and loops (Edit). | done (this PR), with the pending above |
| C6 | Timeline view model (before C2 draws a clip): Rust keeps the clips of each track sorted and answers the ones in the viewport into a fixed pool of rows in Slint, a clip always in the slot `index % pool size`, so a scroll writes only the clips that enter and leave; positions are in content pixels and the scroll is one property of the view. Blocks narrower than about 30 px draw a plain colour with no label or waveform tile. Zoom rewrites every visible row, so measure it with the pool bound to the zoom too and keep the visible count bounded (for example hide waveform tiles below a width). Budget: scroll under 16 ms at 16 tracks x 2,000 clips. See the spike results. | done (this PR): `timeline_view::lanes` keeps each track's clips sorted and fills a fixed pool of slots with only the visible ones (merged into one block per 30 px when dense, no label or tile below that), `src/timeline.rs` writes only the slots that changed |

## Phase S4: VJ

| Id | Item | Status |
| --- | --- | --- |
| V1 | Composition bar (BPM, tap, Link, timecode/clock source), decks, layers (bypass/solo/fold), crossfader. | done: the screen, bar, decks, layers, crossfader and menus (`xhape_app::vj_view`: `grid` with the group header rows, the transition select and the group faders and keys, `bar`, `status` with the load readout and the REC indicator; `vj.slint`, `vj.rs`, `vj_editor.rs`, `tests/vj.rs`). Bypassed layers are dimmed; the bar goes to two rows when the tempo and the clock do not both fit one (a recording widens it). The status bar shows the load of the computer and the bar the REC indicator with its stop key. File > New cue show and Open of a cue file hand the window to the cue editor (`Shell::switch_editor`); File > New from template lists the templates. Left to later items: the group's own inspector, effects and drag-and-drop (V4), starting a recording from the menu (V6) |
| V2 | Clip grid: thumbnails, launch states, preload, name-strip drag, insert-between drops, multi-clip drag, context menu with cut/copy/paste/duplicate and keys. | done in part: the cells (`xhape_app::vj_view::cells`: what a cell shows, the generator sketches and video thumbnails, on air / queued / time left, the selection, the clip clipboard, the drop edits and the media state and loading progress; `GridCell`, `EndZone` and the column heads in `vj.slint`, `vj.rs`, `vj_editor.rs`). Click launches (an empty cell stops its layer, a piano clip stops on release), the strip selects and a double click renames, the right-click menus of a clip, an empty slot and a column, Ctrl+C/X/V and Delete, the Edit and Clip menus, column launch, drags of a clip onto a cell or onto the gap between two (and the zone after the last column), checked in a real window. Videos are read (probe, thumbnails, sound) in a thread each, with the loading bar from `Event::MediaProgress`; this was not run on a show with videos. Left: dragging several clips at once, drops from the media library (V5), "show in media" and "reveal" in the clip menu (V5), the properties row (V4) |
| V3 | Monitors and output preview as wgpu textures shared with the compositor (CPU fallback kept). | done (this PR): `xhape_render::SharedGpu` opens the device and `main.rs` gives it to Slint (`WGPUConfiguration::Manual`) and to `xhape_app::video::share_gpu`; the monitor streams (`App::vj_monitor_watch`) draw into a ring of two `Rgba8Unorm` textures per monitor (`Screen::render_to`, drawn through an sRGB view) and the UI imports each with `Image::try_from` (`monitors.rs`), answering a frame when it is shown, so one frame is in flight. With no shared device, or an import that fails, the frame is packed RGBA pixels. The composition and preview monitors show the picture, the on-air pill and the FPS; layer, group and screen monitors use the same stream (V-later: the layout). The output window itself stays V6, so `SlintWindowing` is unchanged |
| V4 | Clip/layer/composition inspectors: effects, generators, blend modes, parameters, modulation, dashboard. | done in part: `xhape_app::vj_view::inspector` makes the rows (transport, clip, transform, generator and effect parameters from the backend catalogue, blend, effects chain with add/bypass/solo/duplicate/reset/reorder/remove, LFO/beat/audio modulation, layer, group, composition, dashboard) and `xhape-ui` draws them (`ui/vj-inspector.slint`, `vj_inspector.rs`, `vj_editor/insp.rs`); drags preview live and make one undo step. Left: region strip and playhead, cue clear, graph effect/generator/mixer controls, source BPM, font select, slices pick, colour picker, modulation live marker, presets, drag-to-reorder effects, dashboard link creation (V7) and link labels, dashboard dial. |
| V5 | Media library, presets, layouts (dockable panels and maximised editor), media import. | done apart from the gaps named at the end. Part (a): the library panel and the media import. `xhape_app::vj_view::library` makes what the Media (the show's files, searched by name and narrowed to video or image, with their length or kind badge, codec, offline / reading / unreadable state and a dot while a clip plays them), Generators (the standard ones, then the graphs built in and the show's own, drawn with the cell sketches) and Effects (by category, then the graphs that make effects, with the animated and composition-only marks) tabs list, lays them out in the width of the panel, says what a drag carries and the edit a drop comes to, and which stack a double click adds an effect to; `vj-library.slint`, `vj_library.rs` and `vj_editor/browse.rs` draw it and forward the intent. A file or a generator dragged onto a cell (or the gap between two, or the end zone) fills it, an effect dragged onto a clip's cell or onto the inspector adds it to that stack, a double click on an effect adds it to the clip, layer, group or composition of the inspector; File > Import media… (and the panel's key) adds files to the show's media in one step of undo through `App::project_add_vj_media`; the clip menu has "Show in media browser" and "Show in folder". Checked in a real window, including the file dialog. Part (b), presets: `xhape_app::vj_view::presets` (the menu of the preset key, the question for a name, the lists to rename and delete from, and what each asks of `App::vj_preset_*` / `vj_template_*`; the effect and stack heads of the inspector gain the preset key through `Do::Presets`, and the effects of the library list the presets as keys under their effect, as cards for graph effects and stacks, and the "Manage presets…" key at the end), `vj-presets.slint` (`PresetsData`: the name dialog, the list dialog, the confirmation), `vj_editor/presets.rs`; File > Save as template… and Templates (rename, delete, new show). Presets are effect presets and show templates, as in the web UI. Checked in a real window: saved from an effect and from a stack, used from the key's menu and from the library, renamed, deleted after a confirmation, templates saved and listed. Part (c), layouts: the layout is the backend's (`xhape_project::vj_layout`, one `vj-layout.json` per machine, the same file the web UI reads and writes), so both UIs share the current layout, the saved ones and the clip size. `xhape_app::vj_view::layout` turns it into what the screen draws: `Plan::of` puts every leaf (the deck and the tab groups) and splitter in a dock of a given size (each child at least its minimum, the others keeping their shares; minimums that do not fit are scaled down together), `Plan::dragged` clamps a splitter drag, `zone_at` and `drop_on_tab` / `drop_on_body` say what a dropped tab does (reorder in its strip, join a group, or take half of a group or of the deck), `show` brings a panel forward or opens it, `feed` says what a monitor draws (the composition, the selected clip, a layer or group fixed or following the selection, a screen of the output) and `gear` lists the monitor's gear menu; `Op::run` calls the `App::vj_layout_*` method, and `Ask::save_layout` is the name question of Save layout (unit tests, including a round trip through the file). `ui/vj-dock.slint` (`DockData`, tab strip with drag handles and close keys, splitters, the drop mark), `DockLeafView` and `MonitorBox` in `vj.slint` and `vj_editor/dock.rs` replace the fixed panels: every tab of the inspector and the library is a panel of the layout; tabs are dragged between groups, to an edge (a split) or within their strip, splitters drag live and double-click to equalise, the close key hides a panel, and View > Panels, New monitor (composition, preview, layer, group) and Layouts (the built-in ones, the saved ones, Save layout…, Delete layout, Reset layout) work. The monitors are streams named by their panel (`monitors.rs`: one per monitor in sight, started, stopped or changed when the panel is shown, hidden or set to something else, through the same shared textures), with a gear menu to choose what each shows (composition, preview, layer or group, following the selection or fixed, a screen). The inspector writes a model of rows per tab, so several tabs can be on screen at once (the Performance layout shows composition, layer and clip side by side). Checked in a real window: panels closed and opened, a monitor added and set to a layer and a screen, tabs dragged to an edge and into another strip, splitters dragged and equalised, a layout saved, applied and deleted, the factory layouts applied, and the layout still there after a restart; the monitors kept their pictures throughout. Left in V5: there is no maximised editor in the web UI to match (nothing maximises a panel there; only the window's own maximise key exists), so none was added; the library draws in one panel at a time (a second library panel on screen says it is shown in another one); the key of the Composition panel in the View menu; dragging a tab to a given place in another strip (it joins at the end); the scroll of a window smaller than the minimums of its panels (the panels are squeezed instead); the Launch key under the preview monitor; and preset keys that wrap in a row under their effect (they stack one per line), the shared library of linked folders, favourites, picking several files to drag at once, effects dropped on a layer header, a group header or the composition bar, and files dragged in from the operating system |
| V6 | Output setup and advanced output window (screens, mapping quads, slices, test cards); recording. | done in part: (a) the output windows, the Output menu and recording. `SlintWindowing` (`xhape-ui/src/windowing.rs`) makes the output windows as plain winit windows on Slint's event loop (`invoke_from_active_event_loop`), so Slint never draws on them and the compositor owns their wgpu surface; `OutputEvents` (a winit custom application handler given to the backend selector) tells the backend of a resize or a close, and the display list comes from the loop (the main display is the primary one). `xhape_app::vj_view::output` makes what the menus read (ticks, the Full screen rows from the displays, the record row, off where FFmpeg cannot write HAP); `vj_editor/outputs.rs` forwards Disable output, Show test card, Snapshot (added to the media when the preferences say so), Full screen > Windowed / Display N (with the keys), Import and Export video output… (`.xhapeoutput`, with the confirmation) and Composition > Start / Stop recording (the REC indicator was V1). Checked in a real window under Xvfb: the test card on a full-screen output and on a window, snapshot, disable, a recording written and added to the media, a preset exported and applied. (b) the Advanced output window (`xhape_app::vj_view::advanced`: state, selection, tools, gestures, canvas hit testing, property rows; `xhape-ui/ui/advanced-output.slint`, `vj_editor/advanced.rs`, `tests/vj_advanced.rs`): screens, Input Selection / Output Transformation stages, slices and masks with move/scale/rotate handles and corner points, snap, grid and guides, test card fields, Esc, undo/redo, the preview fed by the monitor stream; the Output > Advanced output… row is on. Left of V6b: tool settings are not persisted, the Alt toggle of snap applies at release only, hint tooltips for cabinet, guide and copy, the denser number/slider layout, a colour picker, dashed mask edges, the test card overlay poll on the input stage, the headless screenshot test. Left of V6: the video page of Setup (display, size, snapshot folder: R1), recording options (the folder is the preferences'), the output window's own key handling |
| V7 | VJ keyboard and MIDI/OSC mapping UI. | open |
| V8 | Drag and drop inside the grid (clips between cells, layers, the name strip, insert-between): `DragArea` and `DropArea` with explicit `x`, `y`, `width` and `height` (without `x` and `y` they took no pointer events in the spike), the payload an index or id as plain text in a `DataTransfer` and the move done by the backend; check in a real window on Windows, macOS and Linux that the cursor, the drag image and Escape to cancel behave as the React grid does. | in part: clips between cells and into the gap between two, and the end zone, work in a real Linux window (V2); layers, the name strip of the headers, a drag image, Escape to cancel and Windows and macOS are open |

## Phase S5: Graph Editor

| Id | Item | Status |
| --- | --- | --- |
| G1 | Node canvas: pan/zoom, nodes, ports, wires (`Path`), selection, drag, connect; layout maths in Rust. | open |
| G2 | Node thumbnails and preview as GPU textures; parameter controls; ISF import. | open |
| G3 | Subgraphs and macros (group, enter, back, macro library, search, insert). | open |

## Phase S6: Preferences, setup and the rest

| Id | Item | Status |
| --- | --- | --- |
| R1 | Preferences/setup pages: audio, outputs, routing, MIDI/OSC control, DMX, timecode, video, graphics, shortcuts (rebind, conflicts, reset). | open |
| R2 | Media dialog (list, relink, search, collect, progress), LTC export, cue sheet export, snapshots, recordings. | open |
| R3 | Voice panels. | open |
| R4 | Help menu: logs folder, diagnostics export; drag and drop of files from the OS; file associations and opening a project passed on the command line or by the OS. | open |
| R5 | OS file drop hook (the mechanism of R4's drops): a `CustomApplicationHandler` on the winit backend turns `DroppedFile` (and `HoveredFile` / `HoveredFileCancelled`, to light the drop target while the file is over) into the same backend call as `drop_commands`; Slint's winit backend does not hand OS files to a `DropArea`. Sketch compiled in `examples/spike_dnd.rs`. | open |

## Phase S7: parity review

| Id | Item | Status |
| --- | --- | --- |
| Q1 | Side-by-side screenshots of every screen in the [Parity](#parity) list at 1920×1080 and 1366×768, in English and Spanish, Tauri vs Slint, reviewed with `impeccable`; fixes until each screen passes. | open |
| Q2 | Behaviour checklist run in the real Slint app on Windows and Linux (and macOS when available). | open |
| Q3 | Performance check against the R8 baseline (output fps, monitor latency, UI frame time). | open |

## Phase S8: packaging and updates

| Id | Item | Status |
| --- | --- | --- |
| K1 | `cargo-packager` config: NSIS installer with the current banner/header images, deb, rpm, AppImage, file association for `.xhape`, icons; MSIX path of the Microsoft Store plan. | open |
| K2 | `cargo-packager-updater` with the existing `latest.json` endpoint and minisign key; the release workflow produces the same asset names the website links to. | open |
| K3 | CI: drop the npm frontend jobs of the app (the docs site keeps its own), add Slint UI tests (testing backend, no display) and the screenshot tests. | open |

## Phase S9: switch-over and removal

| Id | Item | Status |
| --- | --- | --- |
| X1 | The Slint binary becomes `xhape`; the Tauri app crate, `tauri.conf.json`, capabilities, `src/`, Vite, React and their npm dependencies are removed; `src-tauri/` is renamed. | open |
| X2 | AGENTS.md, README, docs and the other plans updated to the new stack (commands, testing the app, crate table). | open |

## Parity

"95 %" is counted on this list: each screen or behaviour is one item, and the switch-over (X1) needs at least 95 % of
them marked **same** in Q1/Q2, with the rest listed and accepted by the owner. Items: launcher; welcome; menu bar and
every menu; CUE edit (empty, with tracks, with selection, during drag); faceplate; inspector; cue/event panel;
markers and tempo editor; Live view (idle, running, locked, holding); VJ screen (grid, layers, monitors, inspectors,
library, presets, composition bar, folded layers, maximised editor); Graph Editor (canvas, subgraph, macro search);
advanced output; output preview; each preferences/setup page; shortcuts page; media dialog; LTC and cue-sheet export;
voice panels; About; update prompt; recovery and unsaved dialogs; drag and drop; keyboard shortcuts; MIDI/OSC learn;
the small-screen layout (1366×768).

## Risks and open questions

- **Size.** The UI is about 37,500 lines of TS/TSX and 7,500 of CSS in 290 files, with 231 backend commands. Expect
  the phases to take many PRs; S1 alone is about ten.
- **Slint gaps to verify in a spike before C2/V2:** large virtualised lists (timeline with many clips, grid with many
  clips), text input fields with the behaviours of the current ones, drag-and-drop inside the app, tooltips,
  per-window menus on macOS, IME. Each gap found is added here as a new item. The spike ran on 2026-12-08, see
  [Spike results](#spike-results-2026-12-08).
- **wgpu sharing** is behind Slint's `unstable-` feature: pin the Slint version and test the upgrade path.
- **Linux:** the WebKit DMA-BUF workarounds (`graphics.rs`) become unnecessary; the Intel Gen7 GL fallback stays for
  the renderer.
- Parallel work on the React UI between now and X1 must also land in Slint; new UI features should wait for their
  Slint screen when possible.

## Spike results (2026-12-08)

Code: `src-tauri/crates/xhape-ui/examples/spike_*.rs` and `ui/spike/*.slint`; run one with
`cargo run -p xhape-ui --example spike_timeline` (`spike_grid`, `spike_monitors`, `spike_dnd`). `XSPIKE=sw` (default)
draws with the software renderer into a buffer, headless; `XSPIKE=gpu` uses the winit and femtovg-wgpu backend of the
app, here under `xvfb-run` with `SLINT_WGPU_CPU=1` (the adapter is llvmpipe). Measured in a 4-core container with no GPU,
Slint and the example built with `opt-level = 3`, a 1600x800 window. **Absolute numbers on CPU rendering are
pessimistic and noisy (about 20% between runs); what matters is how they scale and whether the technique works.**
`sw` rows: fps and mean are the whole frame (our step, layout, paint). `gpu` rows: fps is whole frames, mean is the
time of the renderer for a frame.

### 1. Timeline, 16 tracks x 2,000 clips (32,000 clips, each a rectangle, a label and a waveform tile)

| Technique | sw fps (mean) | gpu fps (render) | Result |
| --- | --- | --- | --- |
| (a) a `for` over every clip, x from the scroll and zoom, zoom in (~20 visible per track) | 13 (75 ms) | 6 (102 ms) | Works, but every scroll re-evaluates 32,000 positions; the cost follows the total, not the viewport. |
| (a) zoom out (~200 visible per track) | 4 (253 ms) with labels, 16 (62 ms) with level of detail | 5.5 (79 ms) | Drawing 3,200 blocks with labels and tiles is the cost; below 30 px a plain colour fixes it. |
| (a) zoom sweep | 6.5 (155 ms) | 1.8 (314 ms) | Every binding changes. |
| (b1) culled in Rust, `set_vec` on every scroll | 10 (103 ms) / 41 (24 ms) zoom out | 2.9 / 7.4 | Worse than (a) when zoomed in: a reset makes every row again. |
| (b2) culled in Rust, a pool of rows (slot = `index % size`, content pixels, the scroll one property) | **43 (23 ms)** / **70 (14 ms)** zoom out | 11.5 (45 ms) / 9.5 (41 ms) | Works: the frame follows the visible count, about 3x faster than (a) zoomed in. |
| (b2) zoom sweep | 7.4 (134 ms) | 1.8 (275 ms) | Zoom rewrites every visible row; see C6. |

So Slint can hold the timeline, but only with Rust culling into a stable pool plus a level of detail for narrow blocks
(plan item C6). Elements outside the viewport are not free in (a). Memory was not measured.

### 2. Clip grid, 8 layers x 64 columns of cells (a thumbnail, a state colour, a name), in a `Flickable`

| Case | sw fps (mean) | gpu fps (render) | Result |
| --- | --- | --- | --- |
| Scroll | 186 (5.4 ms) | 26 (12 ms) | Works. |
| Scroll + 50 cells change state per frame (`set_row_data`) | 118 (8.5 ms) | 16 (37 ms) | Works; about 3 ms for 50 rows. |
| Scroll + 50 new thumbnails per frame (`Image::from_rgba8` 120x68) | 96 (10.4 ms) | 27 (14 ms) | Works. |
| 8 x 512 = 4,096 cells, scroll + 50 states | 104 (9.6 ms) | 27 (14 ms) | 8 times the cells costs about the same: a plain `for` is enough for the grid, no culling. |

Note: in `Flickable` the `viewport-*` properties are deprecated for `content-*`. No gap found.

### 3. Monitors: 4 pictures of 640x360 replaced every frame

| Technique | sw | gpu (llvmpipe) | Result |
| --- | --- | --- | --- |
| (a) CPU buffer, `Image::from_rgba8` | 256 fps, 3.9 ms of which 2.7 ms is our pixel fill | 57 fps (capped by the 60 Hz present), render 1.4 ms, our step 2.9 ms (2.85 ms fill) | Works; the cost is making the pixels, Slint's part is about 1.2 ms. |
| (b) `wgpu::Texture` made on Slint's device (`Rgba8Unorm`, `RENDER_ATTACHMENT` and `TEXTURE_BINDING`), a render pass per monitor, `Image::try_from(texture)` | not available (needs the wgpu backend) | 59 fps (capped), render 1.15 ms (p95 4.9 ms), our step 0.9 ms for 4 textures: 4 passes, one submit, 4 imports | **Works with the CPU adapter**; a screenshot showed the four distinct colours. |

Details of (b): the device and queue come from the rendering notifier (`gpu.rs` does the same). Two sets of
textures alternate: setting an image equal to the current one does not mark the property as changed, so a frame
imported from the same texture would not be drawn again. No copy to the CPU. This is the path of V3.

### 4. Text input (documentation of 1.19, plus a headless check in `spike_dnd`)

| Behaviour | Support |
| --- | --- |
| Select all on focus | No built-in option; `changed has-focus => { if self.has-focus { self.select-all(); } }` works (typing replaced the text). Also `set-selection-offsets`, `clear-selection`. |
| Enter | `accepted` callback. |
| Escape and other keys | `key-pressed(event) -> EventResult`, `accept` or `reject`; Escape reverts the field in the spike. |
| Other | `edited`, `read-only`, `input-type` (password), `input-method-hints`, undo, redo, cut, copy, paste, `focus()` and `clear-focus()`. |
| IME | The winit backend handles IME events (`preedit-text`); not tried on a real system: item U6. |

### 5. Drag and drop inside the window

`DragArea` (`data`, `allow-copy/move/link`, `drag-image`, `drag-finished`) and `DropArea` (`can-drop`, `dropped`,
`has-drag`) exist in 1.19. The payload is an opaque `data-transfer`, built in Rust (`slint::DataTransfer`: plain text, an
image, file paths, or `set_user_data` for an object of our own that stays in the process). No backend takes native drags
over in the winit backend yet, so the drag is armed inside the window. `spike_dnd` drags cell 0 onto cell 2 of a
repeated `Cell` component and Rust receives `(0, 2)`, driven with synthetic pointer events on the software platform.
**Gap:** the areas took no pointer events until they had an explicit `x`, `y`, `width` and `height`; the drop is not
verified in a real window yet (items V8, U6). Tooltips and macOS per-window menus were not covered.

### 6. OS file drop

Slint's winit backend does not read `DroppedFile`: it does not reach a `DropArea`. A `CustomApplicationHandler`
(`BackendSelector::with_winit_custom_application_handler`, with `slint::winit_030`) sees `WindowEvent::DroppedFile` and
`HoveredFile` before Slint and can return `PreventDefault`. The sketch in `spike_dnd.rs` compiles; it was not run (no
file manager in the container). Item R5.
