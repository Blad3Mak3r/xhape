# VJ video sharing plan: Spout and NDI in and out

Written on 2026-12-15 from a read of the code and of the public Spout and NDI material. Nothing here is implemented
and nothing was measured on hardware. Items marked **verify** are claims taken from documentation or memory that the
spike Z0 must confirm before the design is final. Everything in AGENTS.md still applies.

## Goal

Xhape VJ can **receive** moving pictures from other programs on the same computer or network (for example
TouchDesigner, which can share through Spout on Windows and through NDI everywhere) and can **send** its composition
or a layer to them. Today Xhape has no way to take a picture from another program: its only live source is a camera or
capture card through FFmpeg (`xhape-capture`, the Live input generator).

## What Xhape lacks today

| Id | Missing | Where it shows |
| --- | --- | --- |
| Z-gap1 | No clip source that is another program's picture. | `Generator` has `LiveInput` for devices only (`xhape-project/src/generator.rs`). |
| Z-gap2 | No way to send the composition to another program except the recorder and the output windows. | `xhape-render/src/capture.rs` reads a frame back for the recorder only. |
| Z-gap3 | A live picture always passes through the CPU: `xhape_capture::Frame` holds `rgba: Vec<u8>`. | `xhape-capture/src/lib.rs:125`, `xhape-video/src/deck.rs:605-646`. |
| Z-gap4 | No sender list, no per-sender status, no preference for network discovery. | Live input lists devices only. |

## How a picture can reach Xhape

| Route | Systems | How it moves | Cost | Notes |
| --- | --- | --- | --- | --- |
| **Spout** | Windows | A DirectX 11 texture shared on the GPU, announced by name in shared memory | Lowest latency, no CPU copy possible | The main route to and from TouchDesigner on Windows. |
| **NDI** | Windows, Linux, macOS | Compressed video over the network (also on the same machine) | Some latency and CPU for decode/encode | The only route on Linux. Also reaches other computers. |
| **Syphon** | macOS | Shared GPU surface | Lowest latency | Only when a macOS build exists (macOS support is deferred). Out of this plan. |

Linux has no Spout, so on Linux only NDI is offered. The Spout generator and its output are simply absent on other
systems, as the Direct3D 12 decode path already is.

## Architecture

### Two generators, not one

Add two generator kinds next to `liveInput`: `spoutInput` and `ndiInput`. Each stores the **sender name** (as Live
input stores a device name), so a project finds the same sender again. A sender that is missing is a normal state,
never an error: the clip draws black, the inspector says "Not connected", and Xhape keeps looking (the rule the Live
input already follows). Like Live input they have no length, no countdown, no region, speed, direction, tempo or cues.

The graph editor's `liveInput` media node (`NodeMedia::Live { device }`, `xhape-video/src/deck.rs:416,533`) gets the
same two sources, so a sender can feed a graph.

### One shared "network or shared-GPU source" seam in the deck

`VideoDeck` keeps `lives: HashMap<String, Live>` keyed by device name, one open capture shared by every clip that shows
it (`deck.rs:188`). Generalise the key to `(SourceKind, name)` with `SourceKind` = `Device | Spout | Ndi`, keep the
open/close-with-the-clip behaviour, and make the value an enum over the three receivers. The receiver crates stay
behind a small common trait (`latest() -> Option<Arc<Frame>>`, `status()`, `stats()`), so the deck does not know which
route a picture came from.

### New crates (heavy and native dependencies go in their own, AGENTS.md)

| Crate | Holds | Systems |
| --- | --- | --- |
| `xhape-spout` | Sender discovery, receiver, sender; the Direct3D 11 work. | Windows (empty on others) |
| `xhape-ndi` | Dynamic load of the NDI runtime, finder, receiver, sender. | Windows, Linux, macOS |

Both follow the logging rule: **never log from their threads**; count in atomics (`CaptureStats` style) and let the
`xhape-log` lane write. Add both names to the list in AGENTS.md's "Logging and diagnostics" in the first PR that
creates them.

### Pictures: the CPU path first, the GPU path as a measured upgrade

1. **CPU path (every route).** The receiver thread produces the existing `Frame { index, width, height, rgba }` and
   the deck and renderer treat it exactly like a camera frame. For Spout this means a D3D11 device, a copy of the
   shared texture into a staging texture and a map. For NDI the receiver asks for BGRA and the SDK returns bytes.
   A 1080p BGRA frame is about 8 MB, a 4K one about 33 MB (arithmetic, not measured).
2. **GPU path (Spout, Windows).** Open the sender's texture on a D3D11 device, copy it GPU to GPU into a texture made
   for sharing with Direct3D 12 (an NT handle), and import that into wgpu through the same route R10 already uses for
   decoded video (`xhape-video/src/d3d12.rs`, `xhape-render/src/shared.rs`, `SharedPicture`). The frame then never
   touches the CPU.

**Why a copy in the middle (verify).** Spout creates its sender texture with `D3D11_RESOURCE_MISC_SHARED` by default
(an old-style handle), and the NT-handle option exists but is optional
([`SpoutDirectX.cpp`](https://github.com/leadedge/Spout2/blob/master/SPOUTSDK/SpoutGL/SpoutDirectX.cpp)). Direct3D 12
opens NT shared handles; to my understanding it cannot open an old-style handle, so a D3D11 device has to open it
first. The spike confirms this and measures the copy. If a sender offers an NT handle the copy may be skippable.

**Synchronisation (verify).** Spout guards the texture with a named mutex and a frame counter, not a keyed mutex
([deepwiki summary](https://deepwiki.com/leadedge/Spout2/2.1-texture-sharing-workflow)). The receiver must take that
mutex around its copy, hold it as briefly as possible, and never wait on it from the render thread.

**Colour and alpha (open question 4).** Spout formats are mostly `B8G8R8A8`; whether the alpha is straight or
premultiplied depends on the sender. The renderer's alpha handling for camera frames (opaque) does not decide this.

### NDI specifics

- The NDI runtime is **loaded at run time** from the system (`Processing.NDI.Lib.*`) with `libloading`, not linked.
  Without it, the NDI generator and output show "NDI runtime not installed" and a link to its download; everything
  else works. This also keeps the build free of the SDK (CI has no SDK).
- Bindings: either the `grafton-ndi` crate (Apache-2.0, needs the NDI 6 SDK installed and its `Bin` folder on the
  path, tested on Windows only per its page: [lib.rs](https://lib.rs/crates/grafton-ndi)) or a small hand-written
  binding of the dozen calls we use (find, recv, send), loaded dynamically. The second avoids the SDK at build time
  and is the recommendation, at the cost of keeping the struct layouts correct (**verify** that the SDK headers'
  licence lets us copy the layouts into the repository).
- Receive as BGRA first. UYVY (the SDK's cheap format) needs a new shader pass beside `yuv.wgsl`; leave it as a later
  optimisation if the measured copy cost asks for it.
- The finder lists sources on the local network (mDNS) and optional extra IPs from Preferences.

### Output (send)

The composition already can be drawn without a window and read back (`Screen::capture`,
`xhape-render/src/capture.rs`). Reuse it:

- **NDI out:** feed the read-back frames to an NDI sender on its own thread. Name it from Preferences (default
  "Xhape"). No new rendering.
- **Spout out:** the same read-back works first (upload to a D3D11 shared texture on the sender side). The GPU path
  is the reverse of the input: the composition's texture is copied into a D3D12 shared texture, opened on a D3D11
  device, and copied into the Spout sender texture.
- What is sent: the composition output first. A later step lets a layer, a group or a screen be chosen. Project video
  output routes (F19) are the place to save "send to Spout/NDI" with its name; read that code before this step.

### Project format and docs

- New generator kinds are added **without a format version bump**, as `liveInput` and `text` were (an older build
  does not read them): update `docs/project-format.md`, and add the headings "Spout input" and "NDI input", each ending in its serde name in backticks (`spoutInput`, `ndiInput`), to `docs/vj-generators.md` (the heading ending in the serde name is enforced by
  `xhape-project/tests/docs.rs`).
- Output settings (sender names, extra NDI IPs, which output is on) are Preferences, per machine. Whether a project
  also stores "this output sends to Spout/NDI" is open question 5.
- Every user-facing string goes through `@tr` with the Spanish in the `.po`.

## Licences

| Piece | Licence | Consequence for Xhape (GPL-3.0) |
| --- | --- | --- |
| Spout2 SDK (SpoutDX / SpoutLibrary) | BSD-2-Clause (**verify** against the repository's LICENSE) | Compatible. Vendor the needed sources under `third_party/` with the licence text, or use the crate route below. |
| NDI SDK and runtime | Proprietary, free of charge, redistribution under NDI's terms; NDI is a registered trademark of Vizrt NDI AB | **Needs Blade's decision** (open question 2): accept NDI's SDK licence, show the required attribution, and decide whether the installer bundles the runtime or tells the user to install it. Loading the runtime dynamically avoids shipping SDK code in the GPL binary, but this is a licence question to confirm with the licence text, not a certainty. |
| `grafton-ndi` | Apache-2.0 | Compatible, but it links the SDK at build time. |

I have not read the NDI licence text itself, only crate pages; do that before Z3.

## Spout in Rust: how to get it

There is no established Rust crate for Spout that I found. Two routes:

- **A. Wrap SpoutDX (C++).** Build the few SpoutDX files with `cc` in `xhape-spout`'s `build.rs` and call a thin C
  shim. Uses the reference implementation, so sender discovery and the mutex protocol match what TouchDesigner
  expects. Costs a C++ toolchain in the Windows build (CI already builds `rusty_link` with CMake).
- **B. Reimplement the protocol with the `windows` crate** (already a dependency in `xhape-video`). No C++, but we own
  the sender list layout in shared memory and the mutex/semaphore protocol, which can change between Spout versions.

Recommendation: A for the first version; revisit B only if the C++ build is a problem.

## Phases

Each phase is one or more PRs; name the ids in the PR. Order is the recommended one.

| Id | Phase | What lands | Depends on |
| --- | --- | --- | --- |
| Z0 | Spike on Windows (no UI) | A small test binary: list Spout senders, open TouchDesigner's, copy to staging and to a D3D12-importable texture; measure ms per frame at 1080p and 4K. Confirms the **verify** items above. Same for NDI receive from TouchDesigner's NDI Out. Results written back into this file. | A Windows machine with TouchDesigner (Blade's). |
| Z1 | Spout input, CPU path | `xhape-spout` receiver, `spoutInput` generator, deck seam, inspector (sender picker, refresh, status), docs, tests. | Z0 |
| Z2 | Spout input, GPU path | D3D11→D3D12 shared texture into the renderer behind the CPU fallback. Opt-in until measured. | Z1, R10's shared-texture code |
| Z3 | NDI input | `xhape-ndi` (dynamic load), finder, receiver, `ndiInput` generator, Preferences for extra IPs, attribution text. Works on Linux and Windows. | Licence decision |
| Z4 | Graph editor sources | Spout and NDI as sources of the graph `liveInput` node. | Z1, Z3 |
| Z5 | NDI output | Composition sender, Preferences (name, on/off), status in the VJ bar. | Z3 |
| Z6 | Spout output | CPU read-back path first, GPU path after. | Z1 |
| Z7 | Choose what is sent | Layer, group or screen as the source of a sender; saved with the output routes. | Z5, Z6 |
| Z8 | Syphon (macOS) | Only if and when a macOS build exists. | macOS support |

## Tests

CI runners have no GPU, no Spout and no NDI runtime, and **tests must not need hardware** (AGENTS.md):

- Pure parts get unit tests: sender-name validation, generator serde, the deck's open/close of shared sources with a
  fake receiver behind the trait, status mapping, and the docs test.
- The receivers are covered by `#[ignore]`d tests that need a real sender and a note on how to run them locally.
- The real app is driven on Windows with TouchDesigner sending (Spout Out TOP and NDI Out TOP) and the result
  screenshot reported, as AGENTS.md "Testing the application" asks. The Linux NDI path is tested with a test pattern
  sender from NDI's own tools.

## Open questions for Blade

1. **Order:** Spout first (Windows, lowest latency, what TouchDesigner users on Windows expect) and NDI after, as
   above, or NDI first because it also gives Linux a route and needs no D3D work? Recommended: Spout first.
2. **NDI licensing:** are you willing to accept the NDI SDK licence and show NDI's trademark attribution? Should the
   installer bundle the NDI runtime or ask the user to install NDI's? Recommended: do not bundle, load if present.
3. **Spout route:** wrap the reference C++ (A) or write it in Rust (B)? Recommended: A.
4. **Alpha:** should Xhape treat Spout/NDI frames as straight alpha with an inspector switch "Premultiplied", or
   decide per route? Recommended: a switch, default straight for Spout and premultiplied for NDI (**verify** in Z0).
5. **Output in the project:** do senders belong to the machine (Preferences only) or to the show (saved in the
   project with the output routes)? Recommended: both the name and on/off per project, extra NDI IPs per machine.
6. **First output scope:** only the whole composition at first (recommended), or layers from the start?
7. **Latency target:** is a one-frame buffer acceptable for NDI receive (smoother) or do you want the newest frame
   always (lower latency, may drop)? Recommended: the newest frame, as Live input does.
