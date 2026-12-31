# Logging and diagnostics

Code: `crates/xhape-app/src/diagnostics/` (the log, the report and the zip). A bundled app has no console, so the backend keeps its own log.

## Log file

`xhape.log` lives in the app's log folder (under the identifier `app.xhape.desktop`, `xhape_app::Paths`):

| OS | Folder |
| --- | --- |
| Linux | `~/.local/share/app.xhape.desktop/logs/` |
| macOS | `~/Library/Logs/app.xhape.desktop/` |
| Windows | `%LOCALAPPDATA%\app.xhape.desktop\logs\` |

- One line per event, `2026-11-06T12:34:56.789Z INFO  message`, UTC, written and flushed at once so a crash loses nothing.
- **Size limit**: at 1 MiB the file moves to `xhape.1.log` (older ones to `xhape.2.log` ... `xhape.4.log`, the oldest is
  dropped), so the logs never take more than about 5 MiB.
- **Age limit**: rotated files older than 14 days are deleted when the app starts.
- Level `info`; `XHAPE_LOG=debug` (or `warn`, ...) before starting the app changes it. Libraries only log warnings and errors.
- If the folder cannot be used the app runs without a log and prints one line to stderr.

## What is logged

App start (version, OS, architecture); a panic (message and place: one of the UI thread ends the app, one of another thread ends only what that thread did); project new / open / import audio / save / delete;
every error a project command returns; output start with the resolved devices as JSON (`OutputInfo` without the
warnings) and each warning; output stop; transport state changes with the frame; an audio or LTC device lost; a device
that renders faster than real time; the show ending; and fault counts.

### Faults and the audio threads

Audio callbacks must not allocate or wait, so they never log. The stream error callbacks, `xhape-mtc`, `xhape-midi` and `xhape-osc` count into
`SharedClock::faults`:

| Counter | Counts |
| --- | --- |
| `xruns` | `cpal::ErrorKind::Xrun`: the device under- or overran its buffer, heard as a dropout. The device stays in use. |
| `stream_errors` | Every other stream error. The device is marked lost. `DeviceChanged` and `RealtimeDenied` are not counted: the stream goes on playing after them. |
| `mtc_errors` | MIDI messages that could not be sent. |
| `cue_errors` | Messages of the MIDI and OSC cue tracks that could not be sent (`xhape-midi`, `xhape-osc`). |

The `xhape-log` lane (`xhape-app/src/transport/logging.rs`) compares them every ~33 ms and writes one line at most each second, e.g.
`3 audio dropouts, 1 MIDI messages not sent`. cpal has no counter for late callbacks beyond `Xrun`; the existing
real-time pace check (`clock_unpaced`) covers a device that runs ahead of the clock.

A device that calls back no more for a second also counts as lost, without a stream error. A lost programme device is
looked for at once and the output opens again when it is there. One that had worked for less than 10 s waits first: 1 s,
then 2, 4 and at most 8 while it goes on failing, so that a device that opens but never plays does not fill the log
(`DeviceLane`, `xhape-app/src/transport/lanes.rs`).

### Memory on Linux

glibc keeps what its heaps free, and gives threads up to eight heaps per core. In a long show, where decoders and
monitors come and go, the process grew to 3 GB with some 300 MB in use. `xhape_app::memory::limit_heaps` allows two
heaps, before any other thread starts. To tell a leak from memory that the allocator keeps, call `malloc_trim(0)` from a
debugger: what the process gives back was free.

### Memory of the VJ mode

While the VJ window is open, one line every 30 s, and one more when the process grows or shrinks by 64 MiB:

```
VJ memory: process 1450 MiB, computer 14210 of 32536 MiB; videos open 4 and 2 stopped, editor GPU 210 of 384 MiB, outputs GPU 320 of 448 MiB
```

The GPU figures are what the textures and buffers use, of the blocks the device took from the system. They leave out the
pictures of the GPU decoder, which follow the videos open, and the driver's own. What stops being used is
given back after a while: a stopped video closes after 60 s, and the textures of a layer that shows nothing, or of an empty
composition, go after 10 s.

### Streamed sound

The sound of the VJ grid's clips is read from their files while it plays (`xhape-sound` thread, `xhape-app/src/vj/stream.rs`). The audio
callback only counts the reads that found their one-second block not loaded yet (and played silence for), and the `xhape-log`
lane writes one line, at most each second, when that count grew or the memory of the blocks changed by 16 MiB or more:
`VJ sound streaming: 3 blocks late (5 in total), 40 MiB of blocks in memory`. Blocks late on a fast scrub are expected; on
steady playback they point at a slow disk or network drive.

### VJ output frame times

Each output window writes one line every 10 s while it presents frames (the render thread of the app crate; `xhape-render`
only keeps counters, `xhape-app/src/video/output/frame_stats.rs` formats them):

```
VJ output main: 59.9 fps over 10 s (599 frames), frame median 16.67 ms p95 17.20 ms p99 19.80 ms, missed 3 (period 16.7 ms); cpu per frame: lock 0.05 ms grid 0.40 ms stage 1.20 ms (upload 0.80 ms: 12 textures 24.0 MB, 12 yuv) encode 0.30 ms submit 0.20 ms (1.0 submits) present 0.10 ms, acquire 15.20 ms; compositions 1.00/frame; gpu median 2.10 ms p95 3.00 ms (n=300)
```

| Field | Means |
| --- | --- |
| `fps`, `frames` | Frames presented in the window and their rate. |
| `frame median / p95 / p99` | Time between two consecutive presented frames. A pause (black or idle window) restarts the measure. |
| `missed N (period P)` | Intervals longer than 1.5 periods. The period is the median interval, at most 16.67 ms: a 144 Hz display is judged by 6.9 ms, anything slower than 60 Hz by the 60 Hz budget (the surface's refresh rate is not read). |
| `lock` | Refreshing the mapping from the session (its lock and the copy). |
| `grid` | Taking the grid snapshot, with its locks and modulation. |
| `stage` | Staging the frame: uploads (included), vertices, effect inputs. |
| `upload` | Putting pictures in their textures; `textures` and MB count only pictures written (not those already there), `yuv` those a GPU pass converted from planes. |
| `encode`, `submit`, `submits` | Recording the passes, finishing and submitting the encoder, and `Queue::submit` calls per frame (one: YUV conversions are recorded in the frame's encoder). |
| `present` | Handing the frame to the display. |
| `acquire` | Waiting for the next surface texture: the frame pacing, so large while the window keeps up. Not work. |
| `compositions` | Frames that drew at least one picture, per frame: 1 for a window that draws its own composition. Screens that share one (see [video.md](video.md#one-composition-for-every-screen)) add up to about 1 between those at one refresh rate; the uploads and passes count for the one that drew it. |
| `gpu median / p95 (n)` | GPU time of the frame's encoder from timestamp queries, `gpu n/a` when the adapter has none. One measurement is in flight at a time and is read a frame or more later, so `n` is lower than the frames; it includes the YUV conversions. |

The editor monitors' line (`VJ monitor ...`, every 30 s) also gives `gpu draw+readback avg`, the time in the GPU capture and its readback, and ends with `decoded pictures shared N, copied N`: the GPU-decoded pictures its GPU drew in place from the decoder's texture, and those that were copied to memory first.

In the output line, `upload` also counts `N shared`: pictures drawn in place from the decoder's D3D12 texture or from one received through Spout (see `XHAPE_D3D12_DECODE` below).

Other lines of the VJ output and monitor:

| Line | Means |
| --- | --- |
| `cut-out: ...` | Once, when a live input with **People only** cannot cut anybody out: why (no graphics card for it, or its libraries are missing). The input is shown whole. |
| `video output NAME: GPU ready in N ms on BACKEND (ADAPTER), shader compiler DXC` or `FXC ...` | Once per screen, when its GPU is ready. On DX12 it says which shader compiler it has; FXC (no `dxcompiler.dll` beside the executable) takes seconds, see [video.md](video.md). `independent device` or `device shared by the process` says whether a lost one can be replaced. `VJ monitor: GPU ready in ...` is the same for the editor monitors. |
| `video output NAME: the graphics device was lost (CODE), and replaced` or `... and the output opens again on a new window: REASON` or `... and there is no new one yet: REASON` | Once per loss. CODE is why Direct3D removed it: `0x887a0006` the GPU hung, `0x887a0007` it was reset, `0x887a0020` an internal error of the driver, `0x887a0005` it was taken out or its driver updated. With independent devices (Windows 11 24H2 or later, and drivers that allow them) each screen gets a new one. Without them Direct3D 12 has one device per graphics card in the whole program and makes no other while anything holds the lost one, as the windows of the interface do: with no new one, Xhape must be started again. `XHAPE_D3D12_INDEPENDENT=0` turns them off. |
| `draws with no frame: N timeout, N occluded, N outdated, N lost, N failed` | The draws of the last 10 s that gave no picture, by why. It ends every output line. |
| `VJ output NAME: no frame presented in N s (N drawn); draws with no frame: ...` | Written once instead of the output line when a window presented nothing for a whole interval (white or black window). It says why. |
| `video: D3D12VA: N clips, N fell back, N frames copied to memory by the decoder, N copied to memory for CPU drawing` | Every 30 s while D3D12 decoding is on: clips decoded on D3D12VA, clips that D3D11VA or the CPU decoded instead, pictures the decoder copied to memory, and shared pictures a screen copied to memory to draw them on the CPU. |
| `video: D3D12VA decoding was asked for, but N clip(s) could not use it ...` | When the count of clips that fell back changes. |
| `video output: the display is kept on` or `the display may turn off again` | When the first screen opens or is sent, and when the last one closes. The warning `could not keep the display on: REASON` means the system refused, so its power settings still apply. |
| `video output: shared through Spout inside the GPU` or `... by way of memory: REASON` | Once for each screen sent through Spout, with its first picture. |
| warn `... D3D12 pictures could not be opened by this screen and were copied to memory: REASON` | Once per screen (`VJ monitor: a D3D12 picture could not be opened ...` for the monitors): its GPU could not open the decoder's texture, so pictures are copied. |

D3D12 decoding is on by default on Windows. **Preferences > Application > Graphics > Keep decoded video on the GPU** turns it off (it applies after a restart), and `XHAPE_D3D12_DECODE=1` or `=0` overrides the preference; `--safe-graphics` turns it off for one run. It decodes on D3D12VA into textures that the screens draw in place, selects the DX12 backend of wgpu, and falls back to D3D11VA and then to the transfer, per clip, when D3D12VA cannot decode it or 32 files are already open on it. `WGPU_BACKEND` still wins over the backend it selects. H.264 profiles that GPUs do not decode (High 4:2:2, High 4:4:4 Predictive, CAVLC 4:4:4 Intra, as in lossless files) always decode on the CPU.

Each clip's decode line (`file (codec profile WxH) on device: N frames in 30 s, decode avg X ms max Y ms`) ends with `, transfer avg X ms max Y ms` when the clip is decoded on the GPU: the part of the decode spent copying each frame from the GPU to memory (`av_hwframe_transfer_data`), so the rest is waiting for the decoder. Software and DXV clips have no such copy and print no suffix.

To record a baseline: build in release (`cargo build --release -p xhape-ui --bin xhape`), open the same project with the same media, play steadily
for 60 s with the outputs and monitors you want to measure, then export the diagnostics zip from Help > Export
diagnostics... and keep the `VJ output` lines (about six per window) with the GPU and OS named in `report.txt`.

## Interrupted sessions

`crates/xhape-app/src/diagnostics/crash.rs`. Each session keeps a file of its own, `session-<pid>-<time>.txt`, locked in the
log folder, and deletes it on the way out. One that is there at the next start and is not locked is of a session that was
interrupted: the welcome window says so, with what failed, and offers to save the diagnostics zip and to open the form of
`.github/ISSUE_TEMPLATE/problem.yml` with the version, the system and the cause filled in. It is told once,
instead of opening the last show by itself, and the log keeps what the file had.

What the file has after its first line tells the cause:

| Text | Means |
| --- | --- |
| `panicked at FILE:LINE...` | A panic of the UI thread. |
| `fault CODE` and lines `at LIBRARY+OFFSET` | A crash in native code: the signal (Linux) or exception (Windows), and the libraries of the stack from the fault down, by file name only. The first one of FFmpeg or of a graphics driver is blamed; with neither, Xhape is. |
| nothing | The process was killed, the computer was turned off with Xhape open, or Windows ended it without calling the handler. |

The handler (the `crash-handler` crate) runs inside the process that failed, so it only walks the stack and writes to the
open file. Windows ends some processes without calling it: a stack buffer check that fails, or a library that aborts through
a C runtime other than Xhape's. Those are noticed, but with no cause. The library blamed is a clue, not a proof: memory
damaged by one can fail in another.

## Help menu

| Item | Command | Does |
| --- | --- | --- |
| Open log folder | `diagnostics_open_log_dir` | Opens the log folder in the system's file manager. |
| Export diagnostics… | `diagnostics_export(path)` | Writes a zip to `path` (the UI asks with the save dialog): `report.txt` and every log file. |

`report.txt` holds the app version, OS, export time, log folder, the graphics settings (what is saved and what this run
started with), the audio devices and the MIDI output and input ports the system lists, and the `OutputInfo` of the running output
(or `not running`). The zip is written to a temporary file and renamed, so a
failed export leaves any file already there as it was.

On Linux, Xhape detects the GPU at start and turns WebKitGTK's DMA-BUF renderer off where it is known to cause repaint glitches or blank windows: older Intel GPUs (Sandy Bridge to Haswell), the NVIDIA driver, virtual machines and machines with no render node. Elsewhere it stays on. In Preferences > Graphics, **Interface DMA-BUF renderer** forces it on or off, and **Video output backend** picks Vulkan or OpenGL for the video output (Automatic uses OpenGL on Intel Ivy Bridge, Bay Trail and Haswell GPUs, whose Mesa Vulkan driver is incomplete, and the log says so once). The windows of the interface draw through OpenGL too on those GPUs, and on a computer whose graphics Slint refuses through Vulkan (a virtual machine with no GPU); the editor's monitors are then copied through memory. Both apply after a restart and are logged at start. **Output frame latency** (1 or 2, default 1, on every system) sets how many frames the output window may queue ahead of the display, to compare frame pacing; it applies the next time the video output opens, with no restart, and the log notes it when it is 2. A variable already set in the environment wins over the preferences: `WEBKIT_DISABLE_DMABUF_RENDERER=0` or `1`, and `WGPU_BACKEND` (for example `vulkan` or `gl`).
