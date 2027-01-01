# Xhape

Desktop application to build timecode tracks from songs, events and cues. It is a hybrid: QLab's cue / show-control
model with a REAPER-style timeline and track interface, in a modern look.

## Scope

- Supports both **MTC** (MIDI Timecode) and **LTC** (Linear/audio Timecode).
- Devices are user-selectable: audio interfaces (LTC and project audio) and MIDI interfaces/ports (MTC).
- Xhape is the **master clock and only generates** timecode (LTC out through audio, MTC out through MIDI). Chasing an
  external timecode (input) is out of scope for now. Xhape can be **remote controlled** (MIDI controllers, OSC) to start,
  stop and move its own clock; that is not chasing. See [docs/remote-control.md](docs/remote-control.md).

## Views

The timeline has two views, switched with the EDIT | LIVE control (Ctrl+1 / Ctrl+2): **Edit** is the editor, and
**Live** runs the show on stage, read-only apart from going to a cue. The backend owns everything Live shows: it derives
the cues from the project and computes their state and countdowns (`crates/xhape-engine/src/cues.rs`), and the UI
(`xhape-app/src/live_view/` and the Slint screens) only draws it. See [docs/timecode-signals.md](docs/timecode-signals.md).

## Project file format

Projects use the `.xhape` extension: a **zip container** holding:

- `project.json` — the full project description: one or more **timelines** (each with its own tracks, audio and notes,
  frame rate and start offset), the audio assets they share, and the output configuration (MTC/LTC settings, device
  preferences, OSC destinations). Tracks are audio, notes, **MIDI** (timed messages to a port) or **OSC** (timed
  messages to a destination). Only one timeline plays at a time. The backend owns the timeline operations (add, rename, remove,
  select the active one, set its timecode); the UI only shows the project it answers with.
- Media (audio, video, images) is **linked by path**, not bundled: a video can be several GB. Each asset has an optional `link` (absolute path plus a path relative to the project file); missing media is *offline*, never an error. Projects from before format 16, and generated speech, keep their media embedded under `audio/` and `video/`. **File > Media…** lists, relinks, searches and collects it (`xhape-project/src/media.rs`).

The full spec (layout, fields, versioning, device-name hints) is in [docs/project-format.md](docs/project-format.md); the
code is `crates/xhape-project/`.

## Logging and diagnostics

The backend writes a rotating `xhape.log` in the app's log folder and the Help menu opens that folder or exports a zip
with the logs and a report of the system and devices. Use `log::info!`/`warn!`/`error!` for events, and **never log
from an audio callback or `xhape-audio`/`xhape-ltc`/`xhape-click`/`xhape-mtc`/`xhape-midi`/`xhape-osc`/`xhape-video`/`xhape-render`/`xhape-text`/`xhape-capture`/`xhape-camera`/`xhape-cutout`/`xhape-ndi`/`xhape-spout`/`xhape-web`**: count in an atomic and let the `xhape-log`
lane write it. See [docs/diagnostics.md](docs/diagnostics.md).

## Stack

- Rust for everything: the backend crates and the Slint UI (`xhape-ui`), one Cargo workspace at the repository root (see below).
- Node only for the public site, the docs and the scripts in `scripts/`.

## Responsibilities: backend vs frontend

**The Rust backend does all the logic and every complex operation; the frontend only shows state and information.**

- Backend: validation, editing operations (add/move/remove/split/retarget), ordering, derived data (cues, labels'
  notation, countdowns), timing, device and network access, file formats. It answers with the resulting state.
- Frontend: renders what the backend sends, forwards the user's intent (a click, a typed value, a drag end) and
  translates words through `@tr` in the `.slint` files. No parsing, sorting, validation rules, scheduling or other processing beyond
  formatting for display.
- A new operation is a backend command that takes the project, applies the change and returns the new state, which the
  UI shows with the `apply` action (so it enters the undo history). Follow `timeline_*`, `clip_edit` and `cue_edit`.

## Backend workspace

`Cargo.toml` is the workspace root; every crate is in `crates/`:

| Crate | Holds |
| --- | --- |
| `xhape-core` | `FrameRate`, `Timecode`, the sample `Clock`, `ENGINE_RATE`, and `patience`: asking a drive, a driver or a service that may never answer, and joining a thread stuck in one. Never wait for one on the UI thread or under a lock it takes. |
| `xhape-project` | The `.xhape` model, archive, migrations, the editing `Session` and its operations. |
| `xhape-audio` | Decoding, waveform peaks, tempo detection. |
| `xhape-engine` | Transport, LTC/MTC, mixer, cues, outputs, device lookup, cue firing (MIDI/OSC). |
| `xhape-video` | Video files through FFmpeg: probing, frame-exact decoding on a thread, timecode-to-frame mapping. |
| `xhape-render` | The GPU (wgpu) drawing of video frames on the output window. |
| `xhape-text` | Fonts (`fontdb`, a bundled fallback) and the CPU rasterising of text blocks (`skrifa`, `harfrust`), for the Text Block generator. |
| `xhape-link` | The Ableton Link session of the VJ beat clock (`rusty_link`, built with CMake and libclang), and the pure mapping of its tempo and phase. |
| `xhape-capture` | Live video inputs (cameras, capture cards) through FFmpeg's libavdevice: listing devices and a thread that keeps the newest picture, for the Live input generator. |
| `xhape-camera` | The cameras of the web remote: the WebRTC sessions (`str0m`) with the browsers and their newest picture, for the Live input generator. |
| `xhape-cutout` | Cutting people out of a live input without a green screen: a small model run on the GPU by ONNX Runtime and its WebGPU provider, both loaded at run time, on a thread per input. |
| `xhape-midi2` | The MIDI port of Xhape's own on Windows, through the preview of Windows MIDI Services shipped beside the program; `src/bindings.rs` is generated. |
| `xhape-ndi` | NDI sources in and screens out, through the NDI runtime installed on the computer, loaded at run time and never bundled; without it there is simply no NDI. |
| `xhape-spout` | Spout sources in and screens out on Windows, through shared memory and Direct3D 11 textures; elsewhere it answers that there is nothing. |
| `xhape-hardware` | Sampling of the computer load (CPU, memory, GPU) shown beside the VJ output; a counter a platform cannot report stays absent. |
| `xhape-svg` | SVG files as pictures: parsed once and rasterised as vectors at whatever size they are drawn (`resvg`). |
| `xhape-app` | The application API the UI calls: runtime state, one method per operation, the event bus, platform paths: the whole backend API the UIs call, plain and toolkit-free (plans/slint-migration.md, S1). |
| `xhape-ui` | The Slint UI: `.slint` components in `ui/` and their Rust glue; the `xhape` binary. |
| `xhape-web` | The web remote: the server for the devices of the network, their sign-in and roles, and the pages (`pages/`, plain HTML, CSS and JavaScript with English and Spanish in `words.js`). It knows the app through the `Show` trait (`xhape-app/src/web/`). |
| `xhape-voice` | The blocking client of the speech provider that generates voices, called on a worker thread. |

New heavy or native dependencies (e.g. video) go in a crate of their own.

The UI follows
the "Bench Instrument" design recorded in `PRODUCT.md` and `DESIGN.md`; read them before UI work. Every user-facing
string goes through `@tr` (English in the `.slint` file, Spanish in the `.po`), never hard-coded.

## Skills

Installed in `.agents/skills/` (locked in `skills-lock.json`) and linked into `.claude/skills/`. Use them whenever
the task matches:

| Skill | Use it for |
| --- | --- |
| `ponytail` | Any coding task: the smallest change that fully solves it. |
| `impeccable` | Any UI work (design, critique, polish, layout, motion). Create `PRODUCT.md` with `init` and `DESIGN.md` with `document` when it asks for them. |
| `rust-best-practices` | Writing or reviewing Rust code. |
| `slint` | Any `.slint` file and its Rust glue (the Slint UI of the migration plan). |
| `find-skills` | Discovering and installing further skills. |
| `git-workflow` | Branches, commits, pushes, PRs, CI investigation, conflicts and explicitly requested releases. |

## Agent workflow

The main session owns the task end to end: inspect the repository directly, plan when useful, implement, run
checks, review the actual diff, and perform authorized Git/PR operations. Keep related decisions and tool results
in the same context. Revise the plan as evidence changes; do not route work through fixed specialist roles or
model tiers. Use the smallest change that fully meets the request.

- Load only matching skills on demand. Read their `SKILL.md` first and only the reference files needed for the
  current step. Skills are procedures executed in the current session, not a reason to spawn another agent.
- Search with focused `rg`/glob/file reads; quote concrete paths and lines when explaining findings. Keep brief
  working notes for long tasks or context compaction; record constraints, decisions, changed files and remaining checks.
- Use direct tools, scripts, tests and CI for mechanical work and validation. Run independent tool calls in parallel
  when safe. Do not delegate reading, coding, documentation, Git operations or ordinary review by default.
- An optional general-purpose subagent is justified only for genuinely independent parallel work, an isolated
  verification with a clear evidence packet, or demonstrable context pressure that focused reads cannot solve.
  State why isolation helps, keep scope narrow, avoid conflicting edits, and verify its results against actual
  files and checks. Respect user authorization and tool permissions; never require subagents to finish a task.
- Impeccable runs inline by default, including its reviewer, asset producer, documenter and manual-edit procedures.
  The Xhape policy in its two skill entry points takes precedence over upstream delegation gates; keep the actual
  visual checks and disclose when a review was not independent.
- Check completion against the user's request, plan, test results and diff. Report unrun checks and blockers
  explicitly. For changes to this workflow, use [the evaluation cases](.agents/evals/workflow.md).

## Plans

Agreed work plans live in `plans/`, one file per area. Before working on an area that has a plan, read it and follow
its rules, ids and order; when an item lands or is dropped, update its status in the same pull request.

- VJ mode: [plans/vj-improvements.md](plans/vj-improvements.md).
- Slint UI migration: [plans/slint-migration.md](plans/slint-migration.md).
- Analytics and telemetry: [plans/analytics.md](plans/analytics.md).
- Web remote (phones, tablets and other computers): [plans/web-remote.md](plans/web-remote.md).

A plan describes features by what Xhape does or lacks, never by comparison with another product.

## Conventions

- English for code, comments, docs, commit messages and PR text.
- CSS (the public site and docs only) uses modern syntax: native nesting with an explicit `&`, oklch colours, logical properties for spacing and sides, `inset` shorthands and range media queries; `npm run lint:css` enforces it.
- Every VJ effect, generator and blend mode is documented in `docs/vj-*.md`, under a heading ending in its serde name in backticks; a test (`xhape-project/tests/docs.rs`) enforces it.
- Commands (npm, run from the repo root unless noted):
  - `npm install` — install the dependencies of the site, docs and scripts.
  - `npm test` — script unit tests (`node --test`, no dependencies).
  - The Slint UI keeps its English in `@tr("key" => "English")` and its Spanish in `xhape-ui/translations/es/LC_MESSAGES/xhape-ui.po` (msgctxt = key, msgid = the English), written by hand; `node --test scripts/slint-i18n.test.mjs` (part of `npm test`) keeps them in step.
  - `npm run lint:css` — Stylelint on every stylesheet (`.stylelintrc.json`).
  - `npm --prefix docs ci`, then `npm run docs:dev` / `npm run docs:build` — the docs site (VitePress, its own package in
    `docs/`). A new user-facing guide in `docs/` needs a sidebar entry in `docs/.vitepress/config.mts`; the CI `Public site`
    job fails on a dead link. See [docs/landing-page.md](docs/landing-page.md).
  - `bash scripts/setup-linux.sh` — prepare Debian/Ubuntu native development dependencies and stable Rust (from the repo root, regular user).
  - `bash scripts/dev-linux.sh --check-only` — check the Linux environment without compiling or opening a window;
    `bash scripts/dev-linux.sh` runs the real Slint app in Release, `--debug` uses Debug.
  - Direct Cargo commands on Linux: `bash scripts/fetch-ffmpeg.sh` once, then
    `export FFMPEG_DIR="$PWD/ffmpeg" LD_LIBRARY_PATH="$PWD/ffmpeg/lib"` (the FFmpeg 9.1 that every installer carries).
  - For a headless Linux machine, see [bare-metal validation](scripts/README.md): install visual tools with
    `scripts/setup-linux-visual.sh`, then run the real app in `scripts/visual-linux.sh x11` or `wayland`.
    Use the private desktop for input automation and screenshots, never the owner's active desktop.
  - Optional Windows checks: `scripts/setup-windows-cross.sh` and `scripts/windows-cross.sh` (experimental);
    `scripts/dev-windows-wine.sh` can run a prebuilt executable. Wine is not native Windows validation.
    Use the existing Windows CI or a real Windows guest (`scripts/setup-windows-vm.sh`) for authoritative checks.
  - `cargo run -p xhape-ui --bin xhape` — the Slint app.
  - `bash scripts/package-linux.sh` — the native deb and AppImage with cargo-packager and the rpm with cargo-generate-rpm (`cargo install cargo-packager cargo-generate-rpm --locked`
    first); the Windows installer is built by the manual `Package native` workflow. See [docs/releasing.md](docs/releasing.md).
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
    `cargo test --workspace`, `cargo build -p xhape-ui --bin xhape`.
- **CI** (`.github/workflows/ci.yml`) on the migration branch runs on pull requests and pushes to `native-ui`: Rust Format on Linux first,
  then one Native CI job per supported platform (Linux and Windows) running Clippy, Rust/Slint tests and the
  native binary build with the commands above. Native CI disables Rust debug symbols (not assertions or Slint
  testing metadata); pushes to `native-ui` populate the dependency cache used by its PRs. Public site checks run
  when their inputs change. `Security advisories` (`cargo deny check advisories`, `deny.toml`) fails on a known vulnerability in
  `Cargo.lock`.
  The legacy Tauri/React app lives only on `main` until the switch-over.
  macOS support and CI are deferred. Run the same commands locally first. Tests must not need audio or MIDI
  hardware: a runner has none.
- **Releases** (`.github/workflows/release.yml`) are run by hand with a version `X.Y.Z`. They run the whole CI on the version's commit and
  publish nothing if it fails. `scripts/set-version.mjs` writes it into
  every file that carries it (`package*.json`, the Cargo manifests and `Cargo.lock`, the README), so never
  edit a version by hand: run `node scripts/set-version.mjs --check` to see whether they agree. The app updates itself from the
  `latest.json` the workflow uploads to the GitHub Release (`xhape-ui/src/updater.rs`). See [docs/releasing.md](docs/releasing.md).

## Testing the application

Run the real native app (`cargo run -p xhape-ui --bin xhape`) and drive that window; the
Rust and Slint checks above are required and do not replace it. A software-rendered screenshot test or a synthetic
fixture is a quick look only: say so in the report. Stop the app you started when you finish.

## Git workflow

This section is authoritative for every session. Load the `git-workflow` skill for the detailed procedure.

- **No AI attribution, ever.** No mention of AI, Claude, Codex or any assistant in commits or PRs: no
  `Co-Authored-By:` trailers, no "Generated with ..." footers. This overrides default commit/PR templates.
- **English only** for commit messages, branch names, PR titles and PR descriptions.
- **Never commit or push directly to `main` or `native-ui`.** Work on a branch and open a PR.
  - Bootstrap exception: the repository has no commits yet, so the very first scaffold commit may go straight to
    `main` when the user asks for it. Everything after that goes through branches and PRs.
- **Branch names** are `<type>/<short-description>` in lowercase kebab-case, with `<type>` one of `feature`, `fix`,
  `docs`, `chore`, `refactor`, `test`, `perf`, `build`, `ci`, `hotfix` (e.g. `feature/ltc-generator`).
- **Commits** use Conventional-Commit-like subjects: `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `perf`,
  `build`, `ci`, with an optional scope, imperative mood, lowercase, no trailing period, at most 72 characters
  (e.g. `feat(timeline): add snap-to-grid for cue blocks`). Add a short body (why, not what) when it is not
  self-explanatory.
- **Commit incrementally**: one logical change per commit, not one big commit at the end.
- **Stage explicitly** with `git add <paths>`, never `git add -A` / `git add .`. Never commit
  `.claude/settings.local.json`, `.env*`, credentials, or build output (`target/`, `dist/`,
  `node_modules/`).
- **Pull requests**: open one when the work is ready (base the requested integration branch; `native-ui` for migration work, otherwise `main`). Title in the same style as commit subjects;
  body with **Summary**, **Changes** and **Validation** (exactly which checks were run and which were not, and why).
  Do not enable auto-merge unless asked.
- **Never use bare `git stash` / `git stash pop`** (the stash is shared across worktrees); prefer a temporary WIP
  commit.
- **No destructive commands** (`reset --hard`, `clean -f`, `checkout .`, `branch -D`, `push --force`) unless
  explicitly requested. When a force push is needed, use `--force-with-lease`, never on `main` or `native-ui`.
- **Never skip hooks or signing** (`--no-verify`, `--no-gpg-sign`) unless explicitly told to.
- **Tags and releases** only when explicitly requested; never move or delete an existing tag.
