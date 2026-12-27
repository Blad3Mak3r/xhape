<div align="center">

<img src="branding/app-icon.png" alt="Xhape app icon: a green X projected onto a skewed quad with a square handle on each corner, on a dark rounded square" width="132">

# Xhape

**Professional live visuals and show control for the stage.**

A native desktop application for live entertainment, built with Rust and Slint: perform video live in VJ mode, or run a timecoded show in CUE mode.

<p>
  <img alt="Status: early development" src="https://img.shields.io/badge/status-early%20development-83F300?style=flat-square&labelColor=101820">
  <img alt="Version 0.13.0" src="https://img.shields.io/badge/version-0.13.0-BAFF42?style=flat-square&labelColor=101820">
  <img alt="Slint 1.19" src="https://img.shields.io/badge/Slint-1.19-2379F4?style=flat-square&labelColor=101820&logo=slint&logoColor=white">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-DEA584?style=flat-square&labelColor=101820&logo=rust&logoColor=white">
  <img alt="Windows, Linux" src="https://img.shields.io/badge/Windows%20%C2%B7%20Linux-8A9BA8?style=flat-square&labelColor=101820">
</p>

[VJ mode](#vj-mode) ·
[CUE mode](#cue-mode) ·
[Download](#download) ·
[Documentation](#documentation) ·
[Building from source](#building-from-source) ·
[Status](#status)

<br>

<img src="site/public/img/vj-workspace.webp" alt="Xhape VJ mode playing the Club night sample show: the clip grid with its layers, decks and crossfader, the composition bar with the tempo, and the monitors" width="860">

<sub>VJ mode playing a sample show in a published build.</sub>

</div>

<br>

## What is Xhape

Xhape is a desktop application for people who run the visuals and the technical side of live shows. It has two modes:
VJ mode, a clip launcher for performing video live on one or many screens, and CUE mode, a timeline that generates
timecode and fires cues for the show's lights, video, sound and operators. Both are controlled from the keyboard, MIDI
controllers and OSC, and both treat a missing device as a normal state to explain and fix, never as a reason to
refuse to open a project.

It is made for:

- **VJs and video designers** performing live or building projection-mapped shows.
- **Lighting, video and sound technicians** who run a show from timecode, often in a dark booth under pressure.
- **Musical directors and musicians** playing with backing tracks that must stay locked to the show's cues.
- **Production companies and touring shows** that move the same show between venues and computers.

## Two modes, one app

VJ and CUE are two independent applications in one. The mode is chosen when a project is created (**New VJ show** or
**New cue show** in the File menu) and cannot be changed afterwards. The two share no show content: a VJ show has
none of the timeline's tracks or transport, and a cue show has no clip grid.

| | VJ mode | CUE mode |
| --- | --- | --- |
| **For** | Performing video live | Running a timecoded show |
| **Core** | A grid of clips, layers and decks mixed into one composition | A timeline of tracks, cues and timecode |
| **Driven by** | Your hands, a controller, OSC, the BPM clock | The timeline's clock, a setlist, GO |
| **Sends** | Picture to one or many screens, optionally a recording | LTC, MTC, MIDI, OSC, DMX, audio and video |

## VJ mode

Launch clips by hand, mix layers into one composition and send it to your screens. Full guide:
[VJ mode](docs/vj-mode.md).

### Performance

- **Clip grid.** Up to 16 layers and 64 columns per deck, with up to 32 decks switched by tabs. Global layers keep
  their clips across decks. Launch a clip or a whole column, and quantize launches to the beat, bar or N bars.
- **Clips.** Videos, still images (SVG is drawn as vectors), sounds, generators and live inputs, with a per-clip transport,
  transform (position, scale, rotation, anchor) and crop.
- **Groups, crossfader and master controls.** Layer groups, an A/B crossfader, eject, blackout and a composition master.
- **Autopilot.** A layer plays its clips one after the other by itself: next, previous or random, each
  fading into the next before it ends.
- **Layer routing and masks.** Use a layer as the picture source or the mask of another, by its brightness or its shape.

### Visuals

- **44 built-in effects** in nine categories (colour, key, silhouette, distort, blur and edges, glitch, stylise, time and feedback),
  on a clip, a layer, a group or the whole composition, with solo, dry/wet and saved presets.
  See [VJ effects](docs/vj-effects.md).
- **17 generators**: solid colour, strobe, gradient, colour bars, noise, text block, animated text, countdown, clock,
  QR code, outline, chaser, live input (camera or capture card), graph, and three that follow the music: spectrum, waveform and particles. See [VJ generators](docs/vj-generators.md).
- **29 blend modes**, plus transitions between clips. See [VJ blend modes](docs/vj-blend-modes.md).
- **Graph editor.** A node editor to build your own generators, effects and mixers, with subgraphs and macros, shader
  nodes and ISF import. See [Graph editor](docs/vj-graph-editor.md).
- **Modulation.** Move effect and generator numbers with LFOs and audio analysis.
- **HAP.** Convert large videos to HAP for instant seeking, with HAP Alpha keeping transparency.

### Tempo and sync

- **BPM bar.** Tempo from 20 to 400 BPM with tap, halve and double, nudge, resync and pause. Beat-based clips, effects
  and modulation follow it.
- **Ableton Link.** Share tempo and beat phase with other applications on the network.
- **MIDI clock out.** Send the show's tempo to other gear.
- **Timecode clock.** Run on Xhape's own clock, or show the LTC or MTC another machine sends.

### Control

- **Map mode.** Learn a control by moving it: MIDI notes and controllers, OSC, DMX (Art-Net) and keyboard keys,
  with pad LED feedback and OSC feedback.
- **Dashboards.** Eight knobs on the composition, plus dashboards for a layer or a clip.

### Output

- **Advanced Output.** Screens with slices, corner pinning, soft edges and masks, laid out over a picture of the
  composition. Several screens, each on its own display.
- **Test card.** A per-slice card to line up projectors and LED walls.
- **Recording.** Record the composition to a HAP file, with the grid's sound.
- **Snapshot.** Save a PNG of the composition at full size.
- **Monitors.** Up to 8 monitors of the composition, a clip, a layer, a group or a screen.

### Workflow

- **Panels and layouts.** Dock panels as you like and save the layout per computer.
- **Presets and templates.** Save effect presets and whole show structures, and start a new show from a template.
- **Media browser.** Search, favourites, preview on hover and a media library shared by all VJ projects.

## CUE mode

Build a show on a timeline and run it from a clock that generates timecode. The Edit view is the editor; the Live view
runs the show.

<div align="center">

<img src="docs/screenshots/edit-1440.jpg" alt="Xhape Edit view while playing: the timecode readout and transport on top, then an audio track, a video track with thumbnails, operator notes, MIDI Show Control cues and OSC cues under the playhead" width="860">

<sub>The Edit view playing a sample show in a published build, at twice the pixel density.</sub>

</div>

### Timeline and tracks

- **Timelines.** Several timelines per project, each with its own tracks, frame rate and start offset.
- **Tracks.** Audio, notes, MIDI, OSC, DMX, video and spoken operator tracks.
- **Audio.** Import wav, aiff, flac, mp3 and ogg, with tempo detection and a metronome click.
- **Editing.** Multiple selection, ripple, markers, regions and a tempo map, zoom to fit and keyboard shortcuts.
  See [Editing the timeline](docs/timeline-editing.md).
- **Spoken operator tracks.** Write dialogue and attach generated speech (ElevenLabs, with your own API key) or
  imported and microphone-recorded audio. Generated speech is archived in the project, so it plays offline.

### Timecode and cues

- **LTC** through an audio interface and **MTC** through a MIDI port, at 24, 25, 29.97 drop-frame and 30 fps.
- **MIDI cues.** Notes, control and program change, MIDI Show Control and SysEx.
- **OSC cues** over UDP.
- **DMX lighting.** Scenes over Art-Net and sACN that fade the lights in step with the timeline.
- **Video.** Clips on one or many screens, with slices, soft edges and masks.
- **Seeking never replays** the events it jumped over.
- **Cue sheet.** Export the cue list for the active timeline or all of them as a CSV or a print-ready HTML page.

### Run the show

- **Live view.** A read-only operating screen: a timecode readable at a glance, the running cue with its countdown,
  what is on standby, the operator notes and the whole cue list.
- **Setlists.** Order timelines into a show with repeated or omitted entries, manual or automatic transitions, waits
  and loops with devamp, driven by a GO action.
- **Remote control.** Start, stop, move between cues and timelines, and switch views from a MIDI controller (pads
  learned by touching them) or from OSC over UDP and TCP, for example a Stream Deck. Xhape stays the master clock.
- **Web remote.** Follow and run the show from the browser of phones, tablets and other computers of the network, each
  let in with its own role. In VJ a phone can also be a camera.
- **Per-track audio routing.** Send each track to a named destination or to Silent, and let each computer map
  destinations to its own interfaces and channels.

## Built for the stage

- **Linked media.** Audio, video and images are linked by path (a video can be several GB). Missing files show as
  offline and can be relinked or searched for, and **Collect media** gathers everything beside the project to move it.
- **Portable projects.** A `.xhape` file is a zip with `project.json`.
- **Hardware is a normal state.** A missing audio, MIDI or display device is explained and fixable, and never blocks
  opening a project.
- **Diagnostics.** A rotating log and a one-click zip of logs plus a system and device report, from the Help menu.
- **English and Spanish.** The language is saved per computer.
- **Automatic updates.** Published Windows and Linux AppImage builds update themselves and refuse to update while the
  transport is playing. The native build’s updater is still being integrated.
- **Platforms.** Windows and Linux are the supported desktop platforms. macOS support, CI and releases are out of scope for now.

## Download

Get the latest release from [GitHub Releases](https://github.com/Blad3Mak3r/xhape/releases/latest): a setup `.exe` for
Windows x64, and `.deb`, `.rpm` and `.AppImage` packages for Linux. More at [xhape.app](https://xhape.app).

These are the published builds. Native Slint development builds can be run from source using the instructions below;
native installers and automatic updates are tracked in the [migration plan](plans/slint-migration.md).

## Documentation

The guides are published at [xhape.app/docs](https://xhape.app/docs/), built from the files below.

| Guide | Covers |
| --- | --- |
| [VJ mode](docs/vj-mode.md) | The clip grid, layers, tempo, mapping, output and recording. |
| [VJ effects](docs/vj-effects.md) | Every effect and the effect stacks. |
| [VJ generators](docs/vj-generators.md) | The clips Xhape draws itself. |
| [VJ blend modes](docs/vj-blend-modes.md) | How layers mix. |
| [Graph editor](docs/vj-graph-editor.md) | Building generators, effects and mixers from nodes. |
| [Video and projection mapping](docs/video-output.md) | Video clips, output screens, slices, soft edges and masks. |
| [Video decoding](docs/video.md) | Why FFmpeg, frame-exact decoding and what building needs. |
| [Project format](docs/project-format.md) | The `.xhape` archive: layout, fields and versioning. |
| [Editing the timeline](docs/timeline-editing.md) | Selection, ripple, markers, regions and the tempo map. |
| [Timecode signals](docs/timecode-signals.md) | How LTC and MTC are encoded and sent. |
| [DMX lighting](docs/dmx-lighting.md) | DMX tracks and scenes over Art-Net and sACN. |
| [Setlists and show operation](docs/setlists.md) | Preparing and running a setlist, GO and transitions. |
| [Remote control](docs/remote-control.md) | MIDI controllers and OSC as a remote. |
| [Web remote](docs/web-remote.md) | Phones, tablets and computers as a remote, with roles. |
| [OSC API](docs/osc-api.md) | The `/xhape/...` addresses, queries and feedback. |
| [Audio routing](docs/audio-routing.md) | Per-track destinations and per-computer interfaces. |
| [Voice operator](docs/voice-operator.md) | Spoken operator tracks. |
| [Diagnostics](docs/diagnostics.md) | Logs and the diagnostics export. |
| [Privacy policy](docs/privacy.md) | Local data and network connections. |
| [Releasing](docs/releasing.md) | Publishing a version and how the app updates itself. |

Product intent and visual language live in [PRODUCT.md](PRODUCT.md) and [DESIGN.md](DESIGN.md).

## Building from source

The native application is built with Cargo. [Slint](https://slint.dev/) 1.19 provides the desktop UI, compiled from
declarative `.slint` components by `slint-build`, with Rust bindings and a winit / FemtoVG renderer backed by wgpu.

**Prerequisites**

- The [Rust toolchain](https://rustup.rs/) (edition 2024) and Cargo.
- A native C/C++ toolchain, CMake and libclang (for FFmpeg, Ableton Link and platform audio bindings).
- FFmpeg 9.1, which a script downloads on Windows and Linux (see [Video decoding](docs/video.md#building)).
- On Windows: MSVC and the Windows SDK, LLVM/libclang and PowerShell 7 (`pwsh`).
- On Linux: `pkg-config`, GTK 3 development files for native dialogs, and the ALSA, JACK, PipeWire and D-Bus
  development libraries. The [Linux setup script](scripts/setup-linux.sh) is shared with CI.
- For real output: an audio interface, a MIDI interface and/or displays, depending on the mode.

On Windows, the native development launcher detects Visual Studio 2022 or newer, loads the x64 MSVC and Windows
SDK environment, configures libclang and Bindgen, and fetches the repository's FFmpeg development libraries. It
defaults to Optimized for Run and Build and leaves persistent Windows environment variables unchanged.
From the repository root, even in a regular PowerShell terminal:

```powershell
pwsh -File scripts/dev-windows.ps1
pwsh -File scripts/dev-windows.ps1 -Configuration Release
pwsh -File scripts/dev-windows.ps1 -Configuration Debug
pwsh -File scripts/dev-windows.ps1 -CheckOnly
```

Optimized uses the Release optimization level for the app and its dependencies. It enables incremental builds,
uses 16 codegen units and disables link-time optimization. The first build populates `target/optimized/`.
Keep using the same profile between edits. Use Release for final performance measurements and Debug for debugging.

`-CheckOnly` prepares and checks prerequisites without building or launching the application. Install the Rust
`stable-x86_64-pc-windows-msvc` toolchain, the Visual Studio C++ desktop workload (including the Windows SDK and
CMake), and 64-bit LLVM first. Set `LIBCLANG_PATH` if LLVM is installed in a non-standard location.

For manual Cargo commands on Windows, use an x64 MSVC developer environment with libclang available and run:

```powershell
pwsh scripts/fetch-ffmpeg.ps1
$env:FFMPEG_DIR = "$PWD\ffmpeg"
$env:PATH = "$env:FFMPEG_DIR\bin;$env:PATH"
```

**Linux development environment (Debian / Ubuntu)**

From the repository root, as your regular user:

```bash
bash scripts/setup-linux.sh
bash scripts/dev-linux.sh --check-only
bash scripts/dev-linux.sh
bash scripts/dev-linux.sh --debug
```

The setup installs the same native libraries as Linux CI, FFmpeg in `ffmpeg/` and the stable Rust toolchain with rustfmt and Clippy.
Only the system package installation uses sudo; Rust and Cargo run as your user. The setup can be rerun and
does not install the legacy WebKit dependencies unless requested. For system packages alone, pass `--system-only`.
If Cargo is not on your shell PATH after the first setup, run `source "$HOME/.cargo/env"` (or use your custom
`CARGO_HOME`) and add it to your shell configuration.

The launcher defaults to Release, uses the stable toolchain and works from any directory. Check-only does not
compile or open a window, so it can also run over SSH or in a terminal coding session. To exercise the actual
desktop UI, run the launcher from your graphical session. Both Wayland and X11 are left to the native backend;
the script does not force either protocol, set a GPU backend or install graphics drivers. Install the appropriate
Vulkan/graphics driver for your GPU through your distribution (e.g. Mesa for Intel/AMD or the NVIDIA driver).
Audio, MIDI and capture devices must be accessible to your desktop user. The launcher builds with
the FFmpeg of `ffmpeg/`. For manual Cargo commands on Linux, set it first:

```bash
bash scripts/fetch-ffmpeg.sh
export FFMPEG_DIR="$PWD/ffmpeg" LD_LIBRARY_PATH="$PWD/ffmpeg/lib"
```

The scripts prepare the Xhape workspace, not external coding tools or their credentials. Run terminal development
tools from the repository root so they can read the project instructions. Node.js is optional for the native app;
use Node.js 24 and npm for the public site and other JavaScript tools.

For optional virtual X11/Wayland desktops, Windows MSVC cross-builds, Wine and a Windows KVM guest,
see the [bare-metal validation guide](scripts/README.md). These are opt-in and not installed by native CI.

**Run, build and test the native desktop application**

From the repository root:

```bash
cargo run -p xhape-ui --bin xhape
cargo build --release -p xhape-ui --bin xhape
cargo fmt --all --check
cargo clippy -p xhape-app -p xhape-ui --all-targets -- -D warnings
cargo test -p xhape-app -p xhape-ui
```

The release command builds the native executable in `target/release/`; it does not create an installer.
The Windows executable needs the matching FFmpeg DLLs available on its PATH. Native packaging and updater
integration are still in progress (see [the migration plan](plans/slint-migration.md)).

Node.js and npm are not needed to compile or run the native desktop binary. They are still used by separate
documentation and asset-generation tools, including the translation catalogue and icon generation.

> [!NOTE]
> Test Xhape in the actual native desktop window. The application uses the real Rust runtime for transport, cues,
> devices, project files and video rendering. The native UI also has headless tests, including software-rendered
> screenshots, in `crates/xhape-ui/tests/`.

### Architecture

**Rust owns the application logic; Slint presents state and forwards user intent.** The toolkit-independent
`xhape-app` crate owns application state, editing operations, undo/redo and the event bus. The
`xhape-ui` crate provides the native launcher, VJ and CUE interfaces through Slint components and Rust glue.
The UI and video compositor can share the wgpu device, allowing monitor textures to be displayed without
a CPU copy when supported. Video output windows remain owned by the wgpu compositor.

### Project layout

```text
Cargo.toml, Cargo.lock             Cargo workspace root
  crates/
    xhape-app/                 Toolkit-independent application API and runtime
    xhape-ui/                  Native desktop UI and xhape executable
      ui/                      Slint components, widgets and icons
      src/                     Rust bindings, windowing and application integration
      translations/            Bundled gettext translations
      tests/                   Native UI and headless rendering tests
    xhape-*/                   Core, project, audio, video, rendering and other engines
branding/                      Logo and app icon
docs/                          Specs and guides
plans/                         Development and migration plans
scripts/                       Build and asset-generation tools
```

| Crate | Holds |
| --- | --- |
| `xhape-app` | Toolkit-independent application runtime, operations, state, undo/redo and events. |
| `xhape-ui` | Native Slint interface, Rust bindings, windowing and the `xhape` executable. |
| `xhape-core` | Frame rates, timecode and the sample clock. |
| `xhape-project` | The `.xhape` model, archive, migrations and the editing session. |
| `xhape-audio` | Audio decoding, waveform peaks and tempo detection. |
| `xhape-engine` | Transport, LTC and MTC, mixer, cues, outputs, device lookup and cue firing (MIDI, OSC). |
| `xhape-video` | Video decoding through FFmpeg and the timecode-to-frame mapping. |
| `xhape-render` | GPU drawing (wgpu) of the video frames on the output windows. |
| `xhape-text` | Fonts and the rasterising of text for the Text Block, Animated Text, Countdown and Clock generators. |
| `xhape-link` | The Ableton Link session that shares the VJ tempo and beat phase. |
| `xhape-capture` | Live video inputs: cameras and capture cards. |
| `xhape-hardware` | The computer's CPU, memory and GPU load shown beside the VJ output. |
| `xhape-svg` | SVG files drawn as vectors at any size. |
| `xhape-voice` | Speech generation for operator tracks. |

## Status

Xhape is in early development (`0.13.0`). The native Slint UI is under active development on this branch.
The following table describes the published product’s feature set, not a guarantee of native UI parity. Follow the
[Slint migration plan](plans/slint-migration.md) for the implementation, parity review, packaging and switch-over status.

| Available today | Not built yet |
| --- | --- |
| **VJ:** clip grid with layers, groups and decks, quantized launch | **CUE:** chasing an external timecode |
| **VJ:** 44 effects, 10 generators, 29 blend modes and the Graph editor | macOS support (deferred) |
| **VJ:** BPM bar, Ableton Link, MIDI clock, map mode with LED and OSC feedback | **VJ:** clip triggering from timecode |
| **VJ:** Advanced Output with slices, soft edges and masks; recording | **VJ:** image sequences as clips |
| **CUE:** several timelines, audio, notes, MIDI, OSC, DMX and video tracks | **VJ:** parameter envelopes with keyframes |
| **CUE:** LTC and MTC generation with a full transport | **VJ:** mesh warping and pixel mapping |
| **CUE:** Live view, setlists with GO, spoken operator tracks | |
| **CUE:** MIDI and OSC remote control, with lit pads | |

## Contributing

Read [AGENTS.md](AGENTS.md) first: it covers the architecture rules, conventions, the testing approach and the git
workflow. In short, code, docs and commit messages are in English, work happens on a branch and goes through a pull
request. Native UI strings use Slint’s `@tr` translations and the bundled gettext catalogue in
`crates/xhape-ui/translations/`, which is edited by hand; `npm test` fails when a message of the UI
has no Spanish entry or its English differs from the catalogue's.

## License

Xhape is licensed under the GNU General Public License, version 3 or (at your option) any later version.
See [LICENSE](LICENSE).

Xhape™ and the Xhape logo are trademarks of Juan Luis Caro Benito. See [TRADEMARKS.md](TRADEMARKS.md).

The Windows build includes the Steinberg ASIO SDK (`third_party/asiosdk`), used under its GPLv3 option. ASIO is a trademark of Steinberg Media Technologies GmbH.

**People only**, in the live inputs of VJ mode, uses the [RobustVideoMatting](https://github.com/PeterL1n/RobustVideoMatting) model (GPL-3.0) and carries [ONNX Runtime](https://github.com/microsoft/onnxruntime) and its WebGPU provider (MIT).

NDI® is a registered trademark of Vizrt NDI AB ([ndi.video](https://ndi.video/)). Xhape does not include the NDI runtime: it uses the one installed on the computer.

Video is shared between Windows programs with the protocol of [Spout](https://spout.zeal.co/), by Lynn Jarvis.
