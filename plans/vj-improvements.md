# VJ mode improvement plan

Audit of the VJ mode on 2026-12-02 (code read only; costs are inferred from the code, not measured). This file is the
working plan for VJ improvements: every agent (Claude Code, Codex) and every contributor follows it.

GPU performance follow-up on 2026-12-05 (static review; no runtime measurements yet). The owner has approved keeping
wgpu and the desktop UI of then. Do not migrate to GPUI, replace wgpu with a Vulkan-only
renderer, or change the project's public format as part of this plan. Native graphics interoperability may be explored
behind the renderer/decoder abstraction when measurements justify it, with portable fallbacks. On 2026-12-07 the owner decided to move the UI to Slint and drop Tauri: see [slint-migration.md](slint-migration.md); the rest of this plan still applies to the backend.

## Rules for working from this plan

- Work in the order of [Order of work](#order-of-work) unless the owner picks other items. Name the item ids (`P1`,
  `F2`…) in the branch description, the commits' body and the PR.
- Re-check the evidence first: file and line references from 2026-12-02 or 2026-12-05 may have moved. Closed items keep
  the paths of their day: `src/…` and `src/commands.rs` were the React and Tauri code, removed on 2026-12-14; what they did
  is now in `crates/xhape-app/src/` (`vj_view/`, `session.rs`) and `crates/xhape-ui/`.
- When an item lands, set its **Status** to `done (#PR)`; when the owner drops it, `dropped` with one line of why.
  Add new findings at the end of their section with the next free id.
- Describe features by what Xhape does or lacks. Never describe or justify them by comparison with another product.
- Everything in AGENTS.md still applies (backend owns the logic, i18n, docs for every effect/generator/blend, git rules).

## Already done (do not propose again)

Graph Editor phases A–G (with subgraphs and macros, F17), the grid clip loader (PR #214), streamed clip
sound, clip context menu, SVG media, Outline and Chaser generators, NV12/P010 textures on d3d11va (zero-copy D3D12
was postponed and is now tracked as R10). Workers/OffscreenCanvas for monitors were studied and rejected; R11 does
not reopen that approach.

## 1. Stability on stage

| Id | Issue | Evidence | Proposal | Status |
| --- | --- | --- | --- | --- |
| P1 | Launching a grid clip opens its decoder cold, inside the deck mutex, on the render thread; stopped clips are closed (thread join) under the same lock; the first frame arrives one or two ticks late. No grid preload. | `xhape-video/src/deck.rs:676-720`, `player.rs:96`, `player.rs:163-170`, `decode.rs:812`, `deck.rs:400-403` | Open and close players on a worker outside the lock; keep the visible deck's clips (or the N most recent, with a memory budget) open; hold the previous frame until the new one is decoded. | done (this PR) |
| P2 | One deck mutex shared by every output window, monitors, preview, recorder and the status call; each window evaluates the whole grid every frame; heavy work (opens, joins, Text Block rasterising) runs inside it. | `xhape-app/src/video/output/render.rs`, `video/output/grid.rs`, `outputs.rs`, `deck.rs:608` | Evaluate the grid once per tick and share the result; no heavy work under the lock. | done (this PR) |
| P3 | A lost wgpu surface is never recovered: the output stays black, nothing is logged. | `xhape-render/src/lib.rs:490`, `video/output/render.rs:198-201` | Reconfigure or recreate the surface; count the event for the log lane. Check the wgpu version's semantics. | done (this PR) |
| P4 | Streamed clip sound keeps each voice's reading in 8 slots indexed `key % 8`; two voices in one slot overwrite each other and one plays silence. | `xhape-engine/src/streamed.rs:23`, `:222` | One slot per voice, assigned when the voice is created (at most 32). | done (this PR): `GridAudio::set` gives each voice of a sound its own slot, 32 per sound. |
| P5 | Grid sound resyncs to the wall clock with an unramped jump when drift reaches 30 ms: periodic clicks with a drifting device clock. | `xhape-engine/src/grid_audio.rs:28-30`, `:349-353` | Correct drift gradually (tiny rate change) or with a short crossfade. | done (this PR): the clock bends its pace by at most 0.2 % toward the wall clock; only a gap of 250 ms jumps. |
| P6 | The GPU monitor path falls back to the CPU for the whole session after one readback over 1 s (e.g. first shader compile). | `video/output/monitor_gpu.rs:86-103` | Retry after a while; do not count the first draw. | done (this PR) |
| P7 | A MIDI input is not reopened after the controller is unplugged and plugged back (the LED output is). | `xhape-app/src/control/open.rs`, `src/control_commands.rs`, `xhape-app/src/control/lights.rs` | Let the 1 s port watch reopen the input. | done (`control/midi.rs`; not yet tried with a real controller) |
| P8 | Performance controls are project edits: deck select, layer bypass/solo, BPM, tap, Link, clock source enter undo and mark the project unsaved; a MIDI BPM sweep adds one undo step per batch (history limit 200). | `src/vj/DeckPanel.tsx:45`, `LayerHeader.tsx:70,72`, `CompositionBar.tsx:75,80,136,183`, `xhape-project/src/vj_mapping/react.rs:173-175`, `vj/op.rs:516-537` | Done: deck, layer and group bypass/solo, tempo and Link are live state. They mark the show unsaved but are no undo step, and undo leaves them alone (`VjOp::is_live`, `Document::apply_live`). The clock source is still an edit. | done |
| P9 | During a MIDI gesture the backend emits the whole project to the window every 33 ms and the window sends it back through `project_sync`; a window edit during the gesture overwrites the controller's value with the window's older copy. | `src/vj_control.rs:45,68-84`, `src/state/persist.ts:49-51`, `commands.rs:577` | Done: the window is told only the last edit of each target, and a move it has not taken yet is made again over the project it sends (`vj/control.rs`, `Moves`). | done |
| P10 | Live commands are synchronous Tauri commands (main thread) waiting on the session lock: `vj_launch`, `vj_preview`, crossfader, and `timecode_in_status` (polled every 30 ms, opens devices on retry). | `src/vj_commands/launch.rs`, `commands.rs:667`, `timecode_in.rs:62-111` | Done: the commands are `async` and run on the blocking pool; the window already sends them one after another, so their order holds. | done |
| P11 | On Linux the process keeps the memory it frees: 3 GB after nine minutes of launching, editing, recording and opening monitors, with some 300 MB in use. | `xhape-app/src/memory.rs`; a soak test with a software GPU | Done: glibc is limited to two heaps, and the same test stays around 1.5 GB at the same frame rate. Not measured with a real GPU on Linux. | done (#504) |
| P12 | On Linux an audio stream that goes on playing (it moved to another device, or got no real-time priority) is treated as lost and opened again. | `xhape-engine/src/output/clock.rs` (`stream_failed`) | Done: those two notices are ignored. | done (#504) |
| P13 | A device that is present but stops as soon as it opens is opened again every two seconds for ever, which fills the log. | `xhape-app/src/transport/lanes.rs` (`DeviceLane`) | Done: the wait doubles from 1 s to 8 s until the device lasts 10 s. | done (#504) |
| P14 | The FPS of the status bar falls to 49 when a screen is sent through NDI or Spout, though the window goes on as before, and the log says that the sent screen presents nothing. | `xhape-app/src/vj/hardware.rs`, `video/output/frame_stats.rs` | Done: the reading takes the windows, and the screens sent only when there is none; the log counts the pictures sent. | done (#504) |
| P15 | Each session leaves an empty `.lock` file in the recovery folder. | `xhape-project/src/recovery.rs` (`sweep`) | Done: those of ended sessions are deleted at startup. | done (#504) |
| P16 | The memory of a long show rises to 3.8 GB on Windows and is not given back when every layer is emptied. | `xhape-render/src/memory.rs`, `xhape-video/src/deck.rs` (`close_cold`), `xhape-app/src/vj/hardware.rs` | Every device kept the textures of the most layers it ever drew, up to eight stopped videos stayed open with no end, and wgpu took blocks of 128 to 256 MiB per device. Now the textures go after 10 s, a stopped video closes after 60 s and the blocks are a quarter as big; the `VJ memory` log line says what each part holds. The grid of the editor was drawn whole on every frame of a playing clip, a texture and a render pass for each cell, and wgpu keeps the command lists of it for ever: now only what changes is (`xhape-ui/ui/vj.slint`, `VjRow`), and the editor's device takes blocks of 16 MiB. Measured on Windows with eight layers for ten minutes: an emptied show went from 3.4 to 2.4 GB with the first three changes, the grid took another 0.7 off it and 0.6 off the peak, and the 16 MiB blocks some 0.3 more; it no longer grows as the clips are repeated, and the editor went from 47 to 121 frames per second. Left: wgpu's lists, some 200 MB, which need a change in wgpu. | done (#505) |
| P17 | The colours of a video depend on what decodes it: the CPU's pictures are read as BT.601 whatever the file says, and those copied from the GPU lose what it says. | `xhape-video/src/decode.rs` (`keep_colours`, `read_colours`) | Done: both are read with the matrix and range of the file, or by its height when it says none, as the D3D12 path already did. | done (#511) |
| P18 | A video that the GPU refuses (HEVC on a GPU without it, for example) is decoded by one thread until the next seek, and falls behind. | `xhape-video/src/decode.rs` (`convert`, `fall_back`) | Done: the decoder is opened again on the CPU, with all its threads, at the first picture. | done (#511) |
| P19 | The header of a layer shows a black picture when the clip on air is on another deck. | `xhape-ui/src/vj.rs` (`picture_away`) | Done: its picture is made from the clip and not taken from the grid. | done (#511) |
| P20 | A fader that moves without pause by OSC, MIDI, DMX or the web remote freezes the window for seconds, more so with a clip selected; the clips launched meanwhile show late. | `xhape-ui/src/vj_editor/map.rs` (`controlled`), `xhape-ui/src/vj.rs` (`rebuild`), `xhape-ui/src/vj_editor.rs` (`say`) | Done: every move drew the whole grid again, a texture for each cell, and said every word of the inspector again (12 ms); moves that came faster than that queued up ahead of the frames. Now the moves are taken at once and drawn together by the next tick, only the cells that changed are written, and the words are kept. With a software GPU, a clip selected and a move every 16 ms, the window went from 2 to 13 frames per second, its rate at rest. Not measured on Windows. | done (this PR) |
| P21 | A decoder that panics closes the whole app in the published builds: `panic = "abort"` ended the process before S8 could open the file again. | `Cargo.toml`, `xhape-video/src/player.rs`, `xhape-app/src/vj/stream.rs`, `xhape-app/src/video/output/`, `xhape-ui/src/main.rs` | Done: the release profile unwinds, and a build that aborts does not compile. The thread that reads the sound of every clip survives a broken file, an output whose drawing panics says so instead of looking open, and a panic of the UI thread still ends the app at once. A crash inside FFmpeg or a graphics driver still ends it: that takes decoding in a process of its own (P22 tells of it). | done (this PR) |
| P22 | After Xhape closes by itself nothing says so, a crash inside FFmpeg or a graphics driver leaves no trace, and the user has no easy way to report it. | `xhape-app/src/diagnostics/crash.rs`, `xhape-ui/ui/welcome.slint` (`CrashNotice`), `.github/ISSUE_TEMPLATE/problem.yml` | Done: the next start says what failed, saves the report and opens a form on GitHub with the cause filled in. Not seen: the cause when Windows ends the process without calling the handler. | done (this PR) |
| P23 | An output whose drawing panics stays stopped until its display is chosen again (P21 only reports it). | `xhape-app/src/video/output/` (`VideoOutputs::revive`), `xhape-render/src/compositor.rs` | Done: it opens again by itself, at once the first time and at most every 8 s while it goes on failing. A new window replaces the old one, a screen sent through NDI or Spout keeps its source, and a composition that broke halfway is not shared again. Not covered: a drawing that hangs instead of failing. | done (this PR) |
| P24 | Opening a show with many videos freezes the window, and on a large one the computer: every video was read at once on a thread of its own, each with a decoder that decodes ahead on every core. | `xhape-ui/src/vj_editor/media.rs` (`read_waiting`), `xhape-video/src/decode.rs` (`open_light`) | Done: three are read at a time, and the first picture of each is decoded by a single thread. With 128 videos in 4K on 4 cores the process peaks at 0.7 GB instead of 9.9 GB, and takes as long. Seen on Windows with 22.9 GB and a window frozen for 49 s; not measured there since. | done (this PR) |

## 2. Missing features

| Id | Feature | Today | Note | Status |
| --- | --- | --- | --- | --- |
| F1 | Quantized launch: start a clip or column on the next beat, bar or N bars. | Every launch starts immediately (`xhape-video/src/grid.rs:148-155`). | Uses the existing BPM clock and Link. | done (#238); a Sync clip waits for the next beat even with immediate launches, and the cell counts its beats |
| F2 | Full transform: rotation, anchor point and crop on clips; a transform on layers. | Clips had fit, scale and position only. | The clip and layer inspectors edit position, proportional and per-axis scale, rotation and anchor. Clips also crop each edge. The renderer applies the layer transform after the clip transform. | done ([#240](https://github.com/Blad3Mak3r/xhape/pull/240)) |
| F3 | Toggle trigger and "ignore column launch" per clip. | Triggers are Normal and Piano (`vj/layer.rs:294`). | A Toggle trigger, and an **Ignore columns** switch per clip. | done |
| F4 | Fade or transition per clip. | Transitions are per layer only. | A clip can have a transition time of its own; empty uses the layer's. | done |
| F5 | Parameter envelopes: one-shot and timeline curves with keyframes. | LFO and audio modulation only. | **Envelope** source: 2 to 8 points, straight or smooth, once or looped from the launch of the clip in seconds or beats, or along the clip. The points are typed, or dragged, added and removed on the curve drawn in the inspector. | done |
| F6 | More audio analysis bands (FFT). | Low, mid, high and level. | Six narrower bands beside low, mid, high and level. | done |
| F7 | Effect solo and a dry/wet amount for a stack. | Previously, effects only had individual bypass. | Solo restricts playback to the soloed effects in that stack. Clip, layer, group and composition stacks each have a dry/wet control. | done (this PR) |
| F8 | Mask layer, and a layer used as the source of another (router). | Previously, masking was available through blend modes only. | A layer can use another as its visual source or luminance mask. Route-only layers remain available as inputs, and the project rejects circular references. | done (this PR) |
| F9 | Mesh/bezier warping and edge blending with an overlap zone and gamma. | Four-corner keystone and a soft edge to black. | A slice has a mesh of up to 8 by 8 cells, straight or curved (`xhape-project/src/mapping/mesh.rs`), and **Blend overlaps** fades every slice over the part it shares with its neighbours, with the curve of its soft edge. Raising the black outside the overlap is left out. | done |
| F10 | DMX output and pixel mapping (Art-Net out). | Art-Net is an input for mapping only. | A slice is also sent to LEDs as a grid of pixels over Art-Net or sACN (`xhape-project/src/mapping/pixels.rs`, `xhape-app/src/video/pixels.rs`). The Advanced Output shows each LED in the colour it is sent. LED fixtures (`xhape-project/src/mapping/fixture.rs`) keep the grid, wiring, colours and fixed channels by name, for many slices and other shows. The network interface it leaves by is chosen in the preferences (`xhape-engine/src/network.rs`). DMX faders and scenes in a VJ show are left out. | done |
| F11 | Clip triggering from timecode (LTC/MTC). | Timecode in is display only; `vj.clock` is stored and never read. | A clip has a launch timecode, followed from the internal clock, LTC or MTC (`xhape-app/src/vj/timecode.rs`). A jump does not launch the clips it skipped. | done |
| F12 | Media browser search, favourites and preview on hover. | Filter All/Video/Image only (`src/vj/BrowserPanels.tsx`). | Search by name and filter by type and favorites together. Favorites are saved with the project. Hover or Tab focus previews media silently in the browser. | done (#251) |
| F13 | Image sequences as clips. | Not supported. | **File > Import image sequence** writes the numbered pictures as a HAP video beside them, at the show's frame rate, and adds it to the media. | done |
| F14 | Nested groups, moving a group, modulating a group. | Groups did not nest, and the Group menus and Ctrl+G did nothing. | A group moves as a block, its Master, Video and effects are modulated, and it can be inside another, up to four deep: each group is mixed on its own and then drawn in the one it is in (`docs/vj-mode.md`, Groups). Groups are made and moved from the Layer menu, the right-click menus and Ctrl+G. | done |
| F15 | Random play direction for a clip. | Forward, reverse, pause. | **Random slices**: the region in eight slices, each once a pass, in an order that repeats at every launch. | done |
| F16 | Controller preset library. | APC40 / APC mini colours only. | Six controllers mapped in one step (`xhape-project/src/vj_mapfile/controllers.rs`), by position and on the deck shown. A layout of your own is a mapping file. | done |
| F17 | Graph Editor macros and subgraphs. | Nodes can be grouped into subgraphs, and a subgraph saved as a macro that is inserted as linked copies and updated everywhere. | Subgraphs group nodes of a flat patch; macros are linked copies kept in the project library. | done ([#249](https://github.com/Blad3Mak3r/xhape/pull/249)) |
| F18 | Shared media library across VJ projects. | Link or drop folders into the library and browse by folder, name, type, or favorites. | Keep favorites across projects and add assets to a project when dropped onto the grid. Show scan and import status, and mark offline folders and files. | done ([#252](https://github.com/Blad3Mak3r/xhape/pull/252)) |
| F19 | Project video output and portable presets. | Display assignments were shared by every show and could open a video window from the launcher. | Save routes and window modes in the project. Export and import the composition and screen setup independently. | done (this PR) |
| F20 | Generators that draw the sound. | Sound only moved numbers of a picture, through the modulation. | Spectrum, Waveform and Particles draw the sound of Analysis source themselves (on the GPU since R17; `xhape-video/src/generate/sound.rs`). | done (this PR) |
| F21 | Countdown generator. | A countdown on screen needed a video made for it. | A clock drawn like a Text Block whose clip lasts the time typed as HH:MM:SS, with a transport of its own: no speed, tempo or region, and it holds at zero. | done (this PR) |
| F22 | Clock generator. | The time of day, the time gone by and the show's timecode could not be put in the picture. | A clock drawn like the Countdown that shows one of the three, with no length of its own. | done (this PR) |
| F23 | Animated text generator. | The text of a Text Block could only move whole, through the modulation. | A text whose letters, words or lines come in, move with the beats and leave one by one (`xhape-video/src/generate/animated.rs`), its entrance and exit at the ends of the clip. | done (this PR) |
| F24 | QR code generator. | A QR code had to be made elsewhere and imported as a picture. | A code made from a typed text, with its colours, margin and correction (`xhape-video/src/generate/qr.rs`). | done (this PR) |
| F25 | Chroma key, luma key and LUT effects. | The keys were only nodes of the Graph editor, and there was no way to use a `.cube` look. | Three effects like any other: the keys are colour steps of the effects program that take cover away, and a LUT is a pass of its own whose table the show keeps (`xhape-project/src/lut.rs`), loaded from any file or picked from the library, the `LUTs` folder of the app's data (`xhape-app/src/luts.rs`). | done (this PR) |
| F26 | Effects for a silhouette. | The people cut out of a live input could only be shown over the layers below. | Neon Outline and Silhouette Trail, effects of any picture with transparent parts, run in passes of their own (`xhape-render/src/silhouette.rs`); a layer mask by the shape of the other layer, whatever its colours; and a blurred background for People only, made on the CPU from the picture the model sees (`xhape-cutout`), and put behind the people on the GPU since R18. | done (this PR) |
| F27 | Rain of logos. | A graph could show an image, but only one, the same in every clip, and nothing could rain it. | A Rain filter node, whose copies can turn in space with a thickness and a light, and the Logo Rain graph generator; each clip picks its own image for the Media nodes of its graph, in the inspector. Clips made of particles (Rain, Particles) have no loop, strip, region or cues, only a direction and a speed, and their duration is for the autopilot. | done (#522) |
| F28 | Brush stroke mixer. | The built-in mixers only cut the arriving picture by a wipe, noise or a circle. | A fourth built-in mixer, Brush Strokes: a Shader graph that paints the arriving picture in two coats of strokes with ragged bristle ends, dry streaks and lit ridges (`xhape-project/src/graph/brush_strokes.wgsl`). | done (#523) |
| F29 | Rain of text. | Only an image could rain; the letters or words of a text could not. | A Rain motion of Animated Text: its different parts, as Animate by cuts them, are drawn once in a sheet and rained by the graph of Logo Rain, whose Rain node now picks one picture of a sheet for each copy. It flows as the clips made of particles do. | done (#524) |
| F30 | Pulse effect on the beat. | A hit of zoom, flash and blur on every beat took three effects, each with an LFO. | Pulse: one Strength for the three, synced to the tempo from the start. It is made of the steps the effects program already had. | done (this PR) |
| F31 | More transition mixers. | Four built-in mixers, all of which only uncover the arriving picture: nothing happened to the leaving one. | Ink Spread, Burning Paper, Shattered Glass and Digital Glitch (`xhape-project/src/graph/*.wgsl`). The last three draw both pictures with the same Shader code. | done (#527) |
| F32 | Settings of a transition's mixer. | A transition always ran its graph with the default values, so changing one meant copying the graph. | Each layer keeps its own values (`transitionValues`), set in the Layer inspector, mapped and linked like those of the layer's mixer. No modulation. | done (#527) |
| F33 | A logo in 3D. | A logo could rain in 3D, but not stand alone as one big piece that follows the music. | An Extrude filter node, which draws its image as one thick piece lit by a coloured lamp on each side, and the 3D Logo graph generator, whose piece and lamps are hit by the bass. The sound is now analysed while a graph that reads it is in the grid. 3D model files are out of scope. | done (this PR) |
| F34 | Slices with free-form shapes. | A slice was four corners, bent by a mesh at most; a triangle or a star needed an inverted mask, and Outline and Chaser only drew rectangles. | A slice can be a triangle, a pentagon, a circle and other shapes, or any outline of up to 64 points, each a corner or on a curve, moved on the picture and on the screen apart (`xhape-project/src/mapping/shape.rs`). Outline and Chaser follow it (`xhape-core/src/strokes.rs`), drawn by the GPU at the size of the composition (`xhape-render/src/strokes.rs`), and the SVG import keeps it. Slanted edges are smoothed on the outputs (`xhape-render/src/smooth.rs`). | done (this PR) |

## 3. Performance

| Id | Issue | Evidence | Status |
| --- | --- | --- | --- |
| R1 | Full-frame copies per decoded frame (software path: pack + `last` clone; DXV: three copies of each packet). | `xhape-video/src/decode.rs:358,378,458,474,657-663`, `dxv.rs:131` | done (this PR): `Frame.rgba` is an `Arc<[u8]>` written once (pack straight into it), so the `last` clones are refcount bumps; a raw DXV packet is copied once into the shared slice and the opcode schemes decode in place, so a packet is copied twice (the demuxer copy remains). |
| R2 | Each output `Screen` and offscreen renderer owns a device, queue and upload cache; the same source frame can be uploaded repeatedly. | `xhape-render/src/lib.rs` (`Screen`, `target`, `new`, `offscreen`, `start`, `upload`), `video/output/window.rs`, `monitor_gpu.rs`, `xhape-app/src/video/record.rs` | in progress (this PR): the output windows on DX12 share one device, uploads and pipelines per adapter, and so do NDI, Spout and the recording on every backend but OpenGL (`xhape-render/src/compositor.rs`). Windows on Vulkan and OpenGL keep one each, since a present may wait for the display holding the queue; the editor monitors stay on the device of the interface. Hardware measurement pending. |
| R3 | BC/YUV decoded on the CPU, with a new allocation per frame, when the GPU lacks BC textures. | `xhape-render/src/lib.rs:803-843` | done (this PR): the CPU BC/YUV decode writes into a scratch buffer kept by the `Screen` (`*_to_rgba_into`). |
| R4 | Every VJ edit sends the whole project three times over IPC and clones and validates it; the play watcher clones the whole grid every 33 ms; each fader preview rebuilds the audio mix. | `src/vj/store.ts:105`, `commands.rs:568-582,667-678`, `session/mod.rs:123-130`, `vj_commands/beat.rs:49`, `play.rs:19-25` | done (this PR): edits skip the project when the backend holds it and the answer is not synced back; readers share one grid per revision; look-only previews skip the audio mix. Per-edit clone + validate kept (a refused edit must leave the document). |
| R5 | UI polls: timecode in every 30 ms, modulated values at 30 Hz, meters at 15 Hz. Use push channels like play state. | `src/vj/timecodeIn.ts:18`, `store.ts:330-356`, `CompositionBar.tsx:278-300` | done (this PR) |
| R6 | React re-renders: the clip transport strip redraws ~20×/s (subscribes to a changing object); every cell subscribes to the whole thumbnails map and no cell is memoised. | `src/vj/Transport.tsx:65`, `Cell.tsx:34` | done (this PR) |
| R7 | Legacy embedded media (format < 16) is copied whole to disk under the session lock on first use, from the render path. | `xhape-project/src/session/assets.rs:51-59` | done (this PR): a background thread unpacks embedded videos on open; render and player paths get "not ready" instead of copying under the lock |
| R8 | No end-to-end frame budget or GPU pass timing baseline to identify the actual bottleneck. | `video/output/trace.rs`, `video/output/render.rs`, `xhape-render/src/lib.rs`, `capture.rs` | in progress: instrumentation in #270 (per-output frame times, stages, uploads, submits, optional GPU timestamps); Windows baseline recorded 2026-12-16 (release 0.8.4, D3D12 zero-copy): output ~285 fps, p99 5.2 ms, GPU 0.8 ms, one submit per frame, 4K H.264 decode 5.4 ms; the only dent is ~125 missed frames in the 10 s window of a clip launch, with ~6.7 GB of textures uploaded. Linux pending |
| R9 | Each output draws its own GPU composition even when the CPU-side grid snapshot is shared. Offscreen monitors and recording can also recompose. | `video/output/grid.rs` (`SharedFrame`, `grid_frame`), `video/output/render.rs` (`Render::step`), `xhape-render/src/lib.rs` (`Screen::draw`), `capture.rs` | in progress (this PR): the screens that share a device draw one composition per tick and each its own mapping (`Screen::show_frame`, `video/output/stage.rs`), equal to the byte to drawing one each. On a software adapter, 1080p with three blended layers, feedback and bloom: 230, 453, 675 and 897 ms a frame for 1 to 4 screens before, 242, 275, 271 and 293 ms after, and 33 MB uploaded a frame instead of 33 per screen. Left: measure on Windows (`composition_costs`, and the R8 log line with two displays), and the editor monitors, which still draw their own. |
| R10 | Hardware-decoded frames are transferred back to CPU-accessible memory before texture upload. NV12/P010 reduces traffic but does not remove this round trip. | `xhape-video/src/decode.rs` (`av_hwframe_transfer_data`), `xhape-render/src/lib.rs` (`upload`), `yuv.rs` | in progress: Windows D3D12VA shared-texture import, on by default (Preferences > Video, `XHAPE_D3D12_DECODE=0` forces it off) (zero-copy decode → wgpu DX12; DXC shipped beside the exe). Measured with 3x 4K H.264 on an RTX 4080: decode avg ~10 → 0.5 ms/frame, transfer ~6 → 0 ms, re-upload ~1.1 GB/s → 0, output p99 5–6 → 4.35 ms at 250 Hz. Linux (VA-API/DMA-BUF) and macOS (IOSurface) pending. |
| R11 | Live monitors render offscreen, read RGBA back to CPU, package it for Tauri IPC and draw it in the webview. This can compete with the stage output and UI. | `video/output/monitor_gpu.rs`, `xhape-render/src/capture.rs`, `src/vj/store.ts` (`bindFrames`) | done by the move to Slint and R10: on Windows (release 0.8.4, 2026-12-16) the monitors hold 58 fps with render 0.5-1.3 ms on average, pictures drawn in place from the decoder (`copied 0`) and spikes of at most ~50 ms at clip launch (one 430 ms outlier in a session), against 400-970 ms before. What remains is the burst of texture uploads when a clip is launched (see R8). |
| R12 | YUV conversion submits a separate command buffer per newly uploaded YUV frame, before the final composition submit. | `xhape-render/src/yuv.rs` (`Converter::convert`), `xhape-render/src/lib.rs` (`upload`, `stage`, `draw`), `capture.rs` | done (#273): conversions are recorded in the frame encoder, each with its own parameter buffer, and submitted once; submit timing to be compared with R8 metrics on hardware. |
| R13 | FIFO with desired maximum frame latency 1 may constrain CPU/GPU overlap on some drivers. | `xhape-render/src/lib.rs` (`Screen::start`, `SurfaceConfiguration`) | in progress: Preferences > Graphics > Output frame latency (1 default, 2) in this PR for the A/B test; default stays 1. Windows baseline (240 Hz, latency 1): acquire 0.05 ms, p99 ~6 ms, so no gain expected there; Linux pending |
| R14 | Texture/resource churn, redundant passes and pipeline compilation can increase CPU time, VRAM and first-use stalls. | `xhape-render/src/lib.rs` (`upload`, `stage`), `compose.rs`, `compose/targets.rs`, `graph_passes.rs` | open: profile allocations, binds and passes before changing; reuse compatible resources, bound caches and prewarm known pipelines off the live path. The last filter of a graph now draws its picture straight into the layer, and a picture that rains is kept no larger than it is (this PR): 127 MiB less for a rain of text at 4K, on each screen. |
| R15 | Texts drawn on the CPU and uploaded whole on each change, at most 1920 wide: a turning or growing text took 20 to 47 ms a picture on the output's thread, and was soft on a 4K composition. | `xhape-text/src/lettering.rs`, `xhape-render/src/letters.rs` | done (this PR): Text Block, Animated Text, Countdown, Clock and the Text node of graphs say where each letter goes and the GPU draws them at the composition's size from a sheet of glyphs it keeps. On a cloud Xeon at 2.3 GHz, 3840 x 2160, median of 60 pictures of four lines: 0.07 ms while the size changes and under 0.01 ms turning or waving, plus 2 to 12 ms once to draw new glyphs. On an RTX 4080 with a 250 Hz screen, four animated texts: 19 fps before and 250 now, at 1080p and 4K. |
| R16 | Large colour emoji stopped the output while they were drawn: up to 4.5 s for six at full size on Windows. | `xhape-text/src/colour.rs`, `xhape-text/src/background.rs` | done (this PR): each layer of an emoji only touches its own box (3 to 14 times faster on a cloud Xeon), and those over 128 pixels are drawn on threads of their own while a stretched picture shows. The output's thread spends under 0.2 ms on them, plus the upload. |
| R17 | Spectrum, Waveform and Particles drawn on the CPU and uploaded whole on each frame, at most 1920 wide: 1 to 15 ms a picture on the output's thread with the deck locked, and soft on a 4K composition; many big particles were drawn as small as 240 wide. | `xhape-core/src/shapes.rs`, `xhape-render/src/shapes.rs`, `xhape-video/src/generate/sound.rs` | done (this PR): the three say what to draw and the GPU draws it at the composition's size, with the same look. Deciding what to draw takes under 0.1 ms on a cloud Xeon at 2.3 GHz. On an RTX 4080 with a 250 Hz screen, four layers: 62 to 179 fps before and 250 now, at 1080p and 4K; four waves 200 pixels wide, 5 to 13 fps before and 250 now, at up to 68% of the card. |
| R18 | Live inputs turned into RGBA on the CPU: 1.3 to 6 ms a picture at 1080p and up to 33 at 4K, too long for 60 fps, plus a copy of 0.6 to 9 ms on the output's thread with the deck locked. People only cut and blurred the picture there at its own size: 9 to 22 ms at 1080p, and 41 more for a phone. | `xhape-capture/src/packets.rs`, `xhape-ndi`, `xhape-cutout`, `xhape-core/src/people.rs`, `xhape-render/src/people.rs` | done (this PR): cameras, capture cards and NDI go to the GPU as luma and chroma, and it puts the people over their background. On a cloud Xeon at 2.3 GHz: 0.5 ms a picture at 1080p and under 2 at 4K, and no copy on the output's thread; NDI receives a 4K picture with 10 ms of processor in place of 28; People only takes 3 to 8 ms at 1080p, whatever the source. On an RTX 4080 with a 250 Hz screen and simulated 60 fps cards: four 4K inputs, 10 fps before and 225 now; one at 4K, 163 and 243; People only at 4K over a very blurred background, 205 and 249, with 133% of a core in place of 291%, and flat memory over 8 minutes. A source larger than the composition is still shrunk on the CPU, and one that gives RGB goes as RGBA. |

### GPU performance implementation notes

- **R8 — baseline and diagnostics.** Measure decode/transfer, upload, grid/lock wait, CPU encoding/submission,
  GPU YUV conversion, layer/group/composition effects, mapping, readback, IPC/preview delivery and presentation.
  Use optional wgpu timestamp queries where supported, asynchronous result collection and CPU timers otherwise.
  Report median/P95/P99 frame times, missed refreshes, achieved FPS, launch-to-visible latency, CPU/GPU load,
  peak RAM/VRAM, uploads/bytes, submits and compositions per tick. No blocking GPU waits or logging on the
  real-time paths; publish bounded counters to the existing log lane under AGENTS.md.
- **R2 + R9 — shared GPU resources and compositor.** Split device/queue ownership, source textures, composition
  and surface-specific presentation. Keep a context per compatible adapter/backend (not a global device across
  unrelated GPUs), key uploads by source/frame/format and preserve texture lifetime until consumers finish.
  A tick owns a canonical composition texture and the required intermediate layer/group textures. Present each
  surface with its own slices, masks, transforms, output colour and test cards. A composition monitor can sample
  the same result; layer/group monitors must sample the matching scope, and an independent clip preview or
  recorder with a different clock, size, colour or history must retain a separate path. Advance feedback/history
  once per logical composition tick, not once per output. Never let a slow, hidden, disconnected or differently
  refreshed surface block other outputs; use bounded buffering, latest completed frames and independent
  presentation scheduling. Recover device loss and surface loss independently where possible; preserve the
  multi-adapter and existing GL fallback paths.
- **R10 — hardware interop.** Start with a measured Windows D3D11VA-to-D3D12 feasibility spike (the postponed
  route), including adapter identity, shared handles, plane sampling, synchronisation and decoder surface
  lifetimes. Evaluate VA-API/DMA-BUF-to-Vulkan on Linux and VideoToolbox/IOSurface-to-Metal on macOS only where
  the APIs and drivers support it. Use wgpu HAL/native APIs only at a small audited boundary; keep wgpu as the
  compositor and preserve the portable NV12/P010/RGBA upload path. A GPU-to-GPU copy that avoids CPU readback
  is a useful intermediate result but must not be labelled zero-copy. Verify colour range, matrix, bit depth,
  alpha, seeking, transitions, decoder fallback and device recovery. Do not introduce a Vulkan-only engine
  or Vulkan Video dependency without a separate owner decision.
  - *R10 spike, Windows (on by default; Preferences > Video or `XHAPE_D3D12_DECODE=0` turns it off).* H.264/HEVC clips of the output decode with
    D3D12VA into shared-heap textures; each DX12 screen on the same adapter opens them with `OpenSharedHandle` and
    the YUV pass reads the NV12/P010 planes, so `av_hwframe_transfer_data` is gone. Anything else keeps today's
    path: a clip D3D12VA cannot decode falls back to D3D11VA and then the CPU, and a frame that cannot be shared, or
    a screen that cannot open it (not DX12, another adapter), copies it once (`SharedPicture::planes`). Facts:
    - FFmpeg honours `AVD3D12VADeviceContext.heap_flags` on the device context, so Xhape creates the device
      (`av_hwdevice_ctx_alloc` + `D3D12CreateDevice` on DXGI's high performance adapter) with
      `D3D12_HEAP_FLAG_SHARED` before `av_hwdevice_ctx_init`.
    - An RTX 4080 gives one texture per frame (not an array) of exactly the picture's size; the shader clamps chroma
      to the picture's area for drivers that align the texture.
    - The decoder thread waits on the frame's fence before handing the picture out (the decode log's `transfer`). A
      picture holds an `av_frame_ref`, and a screen keeps it 4 draws after reading it; the pool has 16 extra frames
      (`EXTRA_D3D12_FRAMES`), and if more are in flight the decoder errors and the clip falls back.
    - Resource state: FFmpeg leaves the texture in `COMMON`; the wgpu texture is created per picture as
      uninitialised, so wgpu's first barrier is `COMMON` to shader resource and no state is cached across pictures.
      Not checked against the D3D12 debug layer.
    - wgpu picks Vulkan before DX12 on Windows and only DX12 can open the textures, so the flag makes the windows ask
      for DX12 (`WGPU_BACKEND` still wins). Shader compilation took 4.9 s per screen with FXC and 0.45 s with DXC, so
      DXC is shipped beside the exe (`scripts/fetch-dxc.ps1`). Offscreen monitors stay on Vulkan and read the copy.
      A window presents one black frame as soon as its device is up.
    - The output matches the CPU conversion within 1 of 255 on all three clips.
    Not covered: Vulkan/Linux/macOS interop, a screen on another adapter (it copies), graph media nodes (they copy).
- **R11 — editor monitors.** Retain Tauri and React, existing binary channels, acknowledgement/backpressure,
  hidden-window suspension and CPU fallback. Reuse matching completed textures and scale on GPU before
  readback; use panel physical size and a bounded preview refresh budget, avoid needless readbacks when
  nothing changes (including time-dependent generators and modulation), coalesce stale frames and avoid
  extra CPU allocations/copies. Profile Canvas presentation and UI interactions with monitors on/off.
  Investigate a native child surface or platform texture bridge only as an optional feasibility spike with
  DPI, clipping, focus, docking, visibility and cross-platform tests; keep the existing monitor path until
  equivalent behaviour is demonstrated. Do not revive the rejected Workers/OffscreenCanvas approach.
- **R12 — YUV submission batching.** Encode uploads/conversions and composition in dependency order, with
  per-conversion uniform offsets or buffers (the current converter shares a parameter buffer).
  Test mixed colour matrices, NV12/P010, multiple clips, graphs, transitions and recording; measure submits
  and timing rather than assuming one submission is universally fastest.
- **R13 + R14 — frame pacing and resources.** Compare FIFO settings on the same display and workload,
  retaining tear-free output and measuring launch-to-photon/clock synchronisation where possible.
  Reuse textures/bind groups/staging buffers only with correct lifetimes; keep high-precision composition
  and colour behaviour unless visual equivalence is validated. Bound cache memory, avoid compiling pipelines
  or allocating large resources during live launch where practicable, and do not trade stage reliability
  for peak throughput. Coordinate with R1/R3 rather than duplicating their CPU-copy/fallback work.

### GPU performance acceptance gates

Use reproducible release-build runs on the real desktop application, with the same project, media, effects,
resolution, refresh rate, driver and adapter for before/after comparisons. Record OS, GPU, backend, driver,
codec, decode path and commit. Establish the baseline before optimising; report actual results, not estimates.

| Scenario | Coverage |
| --- | --- |
| Playback | 1, 4 and 8 simultaneous clips at 1080p and 4K, 30/60 FPS media where supported; H.264, HEVC and HAP/HAP Alpha; software and hardware decode paths. |
| Outputs | One and multiple mapped outputs, same and mixed refresh rates, monitors on/off, recording on/off; include a distinct layer/group/clip preview and a feedback effect. |
| Interaction | Launch/eject, seek, faders, transitions, MIDI gestures, deck changes, scrolling, docking and resizing while output plays; verify undo and no stale project echo (P9). |
| Resilience | Resize, hotplug, slow/minimised output, unsupported texture format, device/surface recovery, decoder fallback; run a sustained representative show (at least 30 minutes). |
| Platforms | Windows and Linux first, discrete and integrated GPUs; preserve macOS/Metal build and test paths where available. Include DX12/Vulkan and the existing GL fallback where supported. |

For a declared 60 Hz reference workload, target a 16.67 ms frame budget and report P95/P99 frame time and missed
refreshes, not only average FPS. For other refresh rates use their actual budget. Set a reference workload and
acceptable launch/presentation latency from R8 before judging subsequent changes; a throughput improvement must
not introduce material latency, visual/audio regressions, unbounded memory or loss of output reliability.
Compare output pixels (with suitable tolerance), mapping, alpha, colour and feedback against the existing renderer.
Run applicable workspace checks and real-app tests under AGENTS.md. Hardware-only measurements are manual,
not mandatory GPU/device requirements for CI. Mark items done only with evidence and the implementing PR.

## 4. UX, accessibility and language

| Id | Issue | Evidence | Status |
| --- | --- | --- | --- |
| U1 | Mapping labels built in English in the UI (keys, notes, controllers, channels, modifiers) and the name of the crossfader. | `xhape-app/src/vj_view/map.rs`, `xhape-ui/ui/words.slint` | done |
| U2 | Keyboard: the cells, the library, the bars between panels and the hand-drawn buttons could not be reached or used without a mouse. Not reached yet: the star of a file, the preset chips under an effect and the context menu of a cell. | `xhape-ui/ui/widgets/base.slint` (`KeyPress`), `vj.slint`, `vj-library.slint`, `vj-dock.slint` | done |
| U3 | Logic in the UI that belongs in the backend: video state derived from four stores, on-air clips joined by spaces and split again, duplicated limits. | `xhape-app/src/vj_view/` derives what the windows draw | done by the move to Slint |
| U4 | Small hit targets (9–16 px): fold arrows, crossfader sides, switches, check boxes, colour chips, clip lamp and scroll bars. | `xhape-ui/ui/vj.slint`, `scroll.slint`, `widgets/` | done |

Deleting clips, layers, columns and decks without confirmation is kept as is: every delete enters undo.

## 5. Robustness against files and network

| Id | Issue | Evidence | Status |
| --- | --- | --- | --- |
| S1 | `Session::update` stores the window's project without validation; `preview_vj` does not validate either. | `xhape-project/src/session/lifecycle.rs:235-258`, `edits.rs:340-358` | done (this PR) |
| S2 | `project.json`, preview entries, `.xhapemap` files, presets and drawings were read with no size cap. | `xhape-project/src/limits.rs`, `xhape-svg/src/lib.rs` | done |
| S3 | No rate limit on OSC and Art-Net input; one OSC datagram could carry thousands of messages; Art-Net kept every universe it saw. MIDI is bounded by its cable and stays as it was. | `xhape-engine/src/control_in.rs` (`Allowance`), `control/osc.rs`, `artnet.rs`, `xhape-app/src/control/dispatch.rs` | done |
| S4 | OSC subscriptions reply to the sender's IP on a port the sender picks (reflection on an open network). OSC is off by default and, on, listens to this computer only. | `xhape-app/src/osc_api.rs`: at most 4 UDP leases per address and ports from 1024 | done; UDP senders can still be forged, so it is bounded, not closed |
| S5 | The DXV LZF decoder did not bound its output. | `xhape-video/src/dxv.rs` (`lzf`) | done |
| S6 | The recorder's audio queue had no bound. | `xhape-video/src/record.rs`: 10 s, then silence of the same length | done |
| S7 | A surface with no formats or alpha modes ended an output thread with a panic. | `xhape-render/src/lib.rs` (`RenderError::NoFormat`) | done |
| S8 | A panic on a decode thread froze the clip with no report. | `xhape-video/src/player.rs` reopens the file up to 3 times; `deck.rs` (`take_failures`) and `Event::MediaFailed` tell the user | done |

## 6. Tests and docs

| Id | Issue | Status |
| --- | --- | --- |
| T1 | Few or no tests for what enters undo in `xhape-app/src/history.rs` when the VJ window edits, `vj/control.rs` (`VjRunner`) beyond gestures, `vj/link.rs`, `timecode_in.rs`, `vj/audio.rs` and the requests of `osc_api.rs`. | done, but for real devices: `xhape-ui/tests/vj_editor.rs` opens the real VJ editor with no display and drives it (launching, quantized and synced clips, faders, groups, decks, shortcuts, undo, saving, leaving), and `vj/audio.rs`, `vj/link.rs`, `vj/control.rs` and `osc_api.rs` have tests of their own. What enters undo is tested in `history.rs`. Opening an LTC or MTC input needs hardware and is not tested |
| T2 | `docs/video.md:210-211` says clip sound is not played yet; stale. | done (this PR) |
| T3 | Graph shared-parameter edits cannot be undone but do mark the project unsaved (`Document::set_graphs` in `xhape-app/src/history.rs`); undocumented. The controls a graph exposes were also missing from the inspector since the move to Slint. | done: the inspector shows them again (`vj_view/inspector/graph.rs`), and the main window's history undoes the shared ones |

## Order of work

1. Stability: P1 + P2, P3, P4, P5, P7.
2. Live: P8 (owner decision first), P9, P10, R4, R5.
3. Features: F1, F2, F3 + F4.
4. UI: U1, R6, U2.
5. GPU performance (owner-approved follow-up): R8 first to establish the baseline, then R13 and R12 as bounded experiments; R1/R3 and R14 where profiling supports them. R2 before R9, then R11; investigate R10 independently after R8 and integrate against the shared context. Keep R1–R3, R7 and P9 coordinated with this work; do not redo completed P2/R4/R5/R6. Break the work into independently measurable PRs and retain fallbacks.
6. Then S1–S8, T1–T3 and the large features (F5, F9, F10, F11, F12).
