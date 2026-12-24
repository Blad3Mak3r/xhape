# Web remote plan

Proposed on 2026-12-24 (code read only); **not agreed yet**, see [Open questions](#open-questions-for-the-owner). Xhape
runs a small web server on the computer of the show, so phones, tablets and other computers on the same network open a
page that follows the show and, with the right role, operates it:

- **CUE:** the running order, the cues and the clock of the prepared setlist, live. With no setlist prepared, a screen
  that says the show is not ready yet.
- **VJ:** the clip grid, to launch clips and move the M, V, A and T faders. No video preview.
- **Devices:** each one signs in once, is recognised by a cookie, and has a role that Xhape gives it and can take away.

Every agent and every contributor follows this file. Name the item ids (`W1`, `W2`…) in the commits' body and the PR.
Re-check the evidence first: file references are from 2026-12-24. When an item lands, set its **Status** to
`done (#PR)`; when the owner drops it, `dropped` with one line of why.

## Rules

- **Off by default**, like every other network input. Turning it on is a choice of the machine, not of the project.
- **No access before approval.** A device that nobody approved receives nothing of the show: no names, no state.
- **The server checks every command** against the role of the device, on arrival. What the page hides is only a courtesy.
- **The show never waits for the web.** Nothing here runs on an audio callback or the render thread. A slow device loses
  updates or its connection.
- **One path for every control.** A command from the web goes through the same operations as MIDI and OSC, so it does
  exactly what its on-screen twin does, with the same undo and the same show lock.
- CUE and VJ are separate: separate pages, separate roles.

## What exists already

| Need | Today | Consequence |
| --- | --- | --- |
| State of a prepared show | `App::show_state` / `show_watch` (`xhape-app/src/show.rs`): running order, cues, position, countdowns, GO | The CUE page is a new view of it. `None` means nothing is prepared, which is the "not ready" screen. |
| Rows of the cue list | `xhape-app/src/live_view.rs`, free of Slint | Reused, so the page cannot disagree with Live. |
| GO, devamp, prepare, transport | `show_action`, `send_transport`; the OSC API v1 does the same from the network | Same calls behind a role check. |
| What the grid plays | `GridState` (`xhape-app/src/vj/`): playing and pending clips, progress, master, blackout | Pushed to the VJ page. |
| Launching and faders | `Target` and `Command` (`xhape-project/src/vj_mapping/`), run by `VjRunner` on `xhape-control` | `ClipLaunch`, `LayerMaster` (M), `LayerOpacity` (V), `LayerVolume` (A) and `LayerTransition` (T) exist, with coalescing and one undo step a sweep. |
| Preferences of the machine | `control.json`, Preferences > Remote control | The web remote keeps its own `web.json` beside it. |

Missing: the HTTP and WebSocket server, the devices with their roles, and the pages.

## Architecture

- New crate **`xhape-web`**: the server, the sign-in, the device store and the embedded pages. It does not know
  `xhape-app`; it asks for state and hands over commands through a small trait, so it is tested with a fake show.
- Server: `axum` (HTTP and WebSocket) on a `tokio` runtime of its own thread, `xhape-web`. Both are maintained, and
  `tokio` is already in `Cargo.lock`. `tiny_http` was discarded: its last release is from October 2022.
- `xhape-app/src/web/` implements the trait, reads `show_state` and `GridState`, and sends VJ commands to
  `xhape-control` as a new `Input`. Like the crates of the audio path, `xhape-web` counts in atomics and `xhape-log`
  writes.
- Pages: plain HTML, CSS and JavaScript modules embedded in the binary. No framework, no build step, nothing loaded
  from the internet: a show network often has none. English and Spanish, by the language of the device; a test keeps
  the two word lists in step, as for the `.po`.

**Messages.** On connecting, the page gets a full snapshot (the cue list, or the grid), then only what changes. The
clock goes out 10 times a second and the page runs it between two messages. Fader moves are sent at most 30 times a
second. A fader under a finger ignores what comes back until it is let go; for anyone else the last move wins. A
connection that breaks releases what it held, so a Piano clip never stays on. On reconnecting the page takes a new
snapshot and never repeats a command.

## Pages

**CUE.** The running order with the current and next entries; the clock and timecode; playing cues with the time left;
the cue on standby with its countdown; the cue list, which follows the show; operator notes. Operators also get GO
(with what it will do), devamp, pause and a press-and-hold Stop. Disconnected is shown over the whole page, because a
frozen clock that looks alive is worse than none.

**Not ready.** Shown while no setlist is prepared, also when the window is in Live over an ordinary timeline. It turns
into the show by itself when a setlist is prepared.

**VJ.** The decks and the grid with the name and colour of each clip, what plays and its progress, and the stop key of
each layer; the M, V, A and T faders per layer, plus the composition master and blackout. On a phone the grid and the
faders are two tabs. Clips have text only at first; still thumbnails are a later option (W12) that costs no video.

Both follow `DESIGN.md` (dark, phosphor for active, vermilion for live or fault) with touch targets of 44 px or more.

## Signing in

1. The device opens the address, or scans the QR shown in Xhape. The page asks for a **name** ("Ana's iPad"): browsers
   do not say the name of the device, so the user types it.
2. The page shows a four-digit code and waits. Xhape lists the request with the same code, the system, the kind of
   device and the IP. Codes that match show it is that device and not another with the same name.
3. The operator chooses a role and approves, or refuses. A request is a lamp in the status bar, never a dialog over a
   show.
4. The device keeps a random 256-bit token in a cookie (`HttpOnly`, `SameSite=Strict`, long-lived and renewed on use).
   Xhape stores only its hash. Next time the device enters by itself.

## Roles

A device holds two roles, one for CUE and one for VJ, each **No access** until chosen. The dropdown in the list sets
the one of the mode that is open. The list is fixed in code; custom roles only if these fall short.

| Role | Sees | Can do |
| --- | --- | --- |
| CUE · Viewer | The show | Nothing |
| CUE · Operator | The show | GO, devamp, play, pause, stop, go to a cue |
| VJ · Viewer | The grid | Nothing |
| VJ · Launcher | The grid | Launch clips and columns, stop layers, change deck |
| VJ · Operator | The grid | The above, plus M, V, A, T, composition master and blackout |

A change of role applies at once, without signing in again. No role edits the project, reads files or manages devices:
that stays in the Xhape window.

## Devices

**Preferences > Web remote** holds the switch, port, network interface, address and QR, and the list:

| Column | Where it comes from | Limits |
| --- | --- | --- |
| Name | Typed at sign-in; can be renamed in Xhape | |
| System | What the browser says of itself | iPadOS says it is macOS; the page tells them apart by its touch points. A browser can lie. |
| Kind (computer, tablet, phone) | The same, with touch points and screen size | A good guess, not a proof. |
| IP | The connection | |
| MAC | The neighbour table of the operating system (ARP) | See below. |
| Role | Chosen in Xhape | |
| Log out | Deletes its token and closes its connection | It may ask to enter again. |
| Ban | Refuses the device and its MAC | Banned devices are listed, to undo it. |

Connected devices come first; the known ones that are away stay below with when they were last seen.

### What a MAC address can and cannot do

A browser never tells its MAC. Xhape can only ask the operating system which MAC answers for an IP, which works **on
the same network** and not through a router or a VPN. That address is also often not the physical one:

- iPhone, iPad and recent Macs use a private address per network. It stays fixed on WPA2 or better, and **changes every
  two weeks** on open or weak networks; its owner can also change it
  ([Apple](https://support.apple.com/en-nz/102509)).
- Android uses a random address per network that normally stays until a factory reset
  ([Android](https://source.android.com/docs/core/connect/wifi-mac-randomization-behavior)).

So a ban by MAC alone can be dodged, and must not be what keeps the show safe. Approval is:

- A banned device that comes back with another MAC and no cookie is simply **new**: it waits for approval and sees
  nothing.
- A ban covers the token **and** the MAC. With no MAC known, it covers the token, and the list says so.
- A known token that arrives from a different MAC goes back to waiting for approval, which stops a cookie copied to
  another device. The cost is one more approval when a laptop moves from Wi-Fi to cable, or a private address rotates.
- An address that is private is labelled **Private** (its locally administered bit is set); a missing one shows `—`.

## Security

- **HTTP first.** No device trusts a certificate for a local address by itself, so HTTPS would open with an alarming
  browser warning. With plain HTTP, someone already on the same Wi-Fi could read the traffic, cookie included. The MAC
  check makes a stolen cookie harder to use, not impossible. The guide says to use a show network with a password.
  HTTPS is W13.
- HTTP also denies the page the browser's screen wake lock, which needs a secure page: phones must have auto-lock off,
  or W13. The page says so.
- `Host` and `Origin` are checked on every request and WebSocket, so another website open on that device cannot use the
  server.
- Limits: 16 waiting requests in all, 1 per device, 32 connections, bounded messages and send queues, a rate per
  device. A flood of requests cannot fill the window.
- Names are text typed by strangers: cut to 40 characters, and always drawn as text.
- Names, IPs and MACs stay in `web.json`, never in a project, the logs or the diagnostics zip. `docs/privacy.md` lists
  them, and removing a device deletes them.

## Items

| Id | Phase | Work | Status |
| --- | --- | --- | --- |
| W1 | 1. Doors | `xhape-web`: server, embedded page, WebSocket, limits, `Host` and `Origin` checks, tests with a fake show | open |
| W2 | 1. Doors | Devices: sign-in requests, tokens, roles, log out and ban in `web.json` | open |
| W3 | 1. Doors | System, kind and MAC of a device (Linux and Windows), with the Private label | open |
| W4 | 1. Doors | Preferences > Web remote: switch, port, interface, QR, requests and device list; the lamp in the status bar | open |
| W5 | 2. CUE | The CUE page, read-only, and the not-ready screen | open |
| W6 | 2. CUE | GO, devamp, transport and go to cue for operators | open |
| W7 | 3. VJ | The VJ grid, read-only, with what plays | open |
| W8 | 3. VJ | Launching clips and columns, stopping layers, decks | open |
| W9 | 3. VJ | M, V, A and T faders, composition master and blackout | open |
| W10 | 4. Finish | `docs/web-remote.md` with its sidebar entry, `docs/privacy.md`, `PRODUCT.md` | open |
| W11 | 4. Finish | Rehearsal with real phones and tablets on Windows and Linux: firewall prompt, Wi-Fi loss, many devices during playback | open |
| W12 | Later | Still thumbnails on the clips of the VJ page | open (needs decision) |
| W13 | Later | HTTPS with a certificate the user installs on each device; screen wake lock | open (needs decision) |

Phase 1 ships together with phase 2: a server with nothing to show has no use. Phase 3 can follow in the next release.

## Open questions for the owner

- How does a device sign in? Proposed: approval in Xhape, as above. The alternative is a password per role, which needs
  nobody at the computer but is shared and cannot tell who is who.
- Is the role table right? Proposed: as above, with Stop held so it cannot happen by accident.
