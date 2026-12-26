# Web remote plan

Agreed on 2026-12-24: devices are approved in Xhape, with the roles below. Xhape
runs a small web server on the computer of the show, so phones, tablets and other computers on the same network open a
page that follows the show and, with the right role, operates it:

- **CUE:** the running order, the cues and the clock of the prepared setlist, live. With no setlist prepared, a screen
  that says the show is not ready yet.
- **VJ:** the clip grid, to launch clips and move the M, V, A and T faders, the knobs of the dashboards and the tempo. No video preview.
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
  `xhape-control` as a new `Input`. `xhape-web` neither logs nor writes to disk:
  `xhape-app` does.
- Pages: plain HTML, CSS and JavaScript modules embedded in the binary. No framework, no build step, nothing loaded
  from the internet: a show network often has none. English and Spanish, by the language of the device; a test keeps
  the two word lists in step, as for the `.po`.

**Messages.** On connecting, the page gets a full snapshot (the cue list, or the grid), then only what changes. The
clock goes out 10 times a second and the page draws it as it comes. Fader moves are sent at most 30 times a
second. A fader under a finger ignores what comes back until it is let go; for anyone else the last move wins. A
connection that breaks releases what it held, so a Piano clip never stays on. On reconnecting the page takes a new
snapshot and never repeats a command.

## Pages

**CUE.** The running order with the current and next entries; the timecode; playing cues with the time left;
the cue on standby with its countdown; the cue list, which follows the show; operator notes. Operators also get GO
(with what it will do), devamp, pause and a press-and-hold Stop. Disconnected is shown over the whole page, because a
frozen clock that looks alive is worse than none.

**Not ready.** Shown while no setlist is prepared, also when the window is in Live over an ordinary timeline. It turns
into the show by itself when a setlist is prepared.

**VJ.** The decks and the grid with the name of each clip and the colour of each layer, what plays and its progress, and the stop key of
each layer; the M, V, A and T faders per layer; the groups with their columns, stop, fold and M and V faders, plus the composition master and blackout; the linked knobs of the
dashboards; the tempo. On a phone they are four tabs. Each clip has the still picture of the grid (W12), asked for once and kept by the browser; no video is sent.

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
| VJ · Camera | Nothing | Send its camera, as every role below |
| VJ · Viewer | The grid | Nothing |
| VJ · Launcher | The grid | Launch clips and columns, stop layers, change deck |
| VJ · Operator | The grid | The above, plus M, V, A, T, composition master, blackout, dashboards and tempo |

A change of role applies at once, without signing in again. No role edits the project, reads files or manages devices:
that stays in the Xhape window.

## Devices

**Preferences > Remote control > Web remote** holds the switch, port, network interface, address and QR, and the list:

| Column | Where it comes from | Limits |
| --- | --- | --- |
| Name | Typed at sign-in | Text a stranger wrote. |
| System | What the browser says of itself | iPadOS says it is macOS; the page tells them apart by its touch points. A browser can lie. |
| Kind (computer, tablet, phone) | The same, with touch points | A good guess, not a proof. |
| IP | The connection | |
| MAC | The neighbour table of the operating system (ARP) | See below. |
| Role | Chosen in Xhape | |
| Log out | Deletes its token and closes its connection | It may ask to enter again. |
| Ban | Refuses the device and its MAC | Banned devices are listed, to undo it. |

Those that wait come first, then those that are in, connected or not, and the banned ones last.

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
  The camera page is the exception (W13): browsers give a camera only to a secure page.
- HTTP also denies the page the browser's screen wake lock, which needs a secure page: phones must have auto-lock off,
  or use the app (W15). The guide says so.
- The authority Xhape makes can only sign for private addresses and the name of its computer, by its name constraints,
  so a stolen key cannot pass for a site of the internet. Its keys are in `web-keys.json`, readable only by the user.
- `Host` and `Origin` are checked on every request and WebSocket, so another website open on that device cannot use the
  server. The page is opened by address or by the name of this computer: any other name in `Host` is refused, which
  stops one pointed here by a stranger.
- Limits: 16 waiting requests in all, 4 from one address, 32 pages open, bounded messages and
  connections, a rate per page. A flood of requests cannot fill the window.
- Names are text typed by strangers: cut to 40 characters, and always drawn as text.
- Names, IPs and MACs stay in `web.json`, never in a project, the logs or the diagnostics zip. `docs/privacy.md` lists
  them, and removing a device deletes them.

## Items

| Id | Phase | Work | Status |
| --- | --- | --- | --- |
| W1 | 1. Doors | `xhape-web`: server, embedded page, WebSocket, limits, `Host` and `Origin` checks, tests with a fake show | done (#460) |
| W2 | 1. Doors | Devices: sign-in requests, tokens, roles, log out and ban in `web.json` | done (#460) |
| W3 | 1. Doors | System, kind and MAC of a device (Linux and Windows), with the Private label | done (#460) |
| W4 | 1. Doors | Preferences > Remote control > Web remote: switch, port, interface, QR, requests and device list; the lamp in the status bar | done (#460) |
| W5 | 2. CUE | The CUE page, read-only, and the not-ready screen | done (#460) |
| W6 | 2. CUE | GO, devamp, transport and go to cue for operators | done (#460) |
| W7 | 3. VJ | The VJ grid, read-only, with what plays | done (#460) |
| W8 | 3. VJ | Launching clips and columns, stopping layers, decks | done (#460) |
| W9 | 3. VJ | M, V, A and T faders, composition master and blackout | done (#460) |
| W10 | 4. Finish | `docs/web-remote.md` with its sidebar entry, `docs/privacy.md`, `PRODUCT.md` | done (#460) |
| W11 | 4. Finish | Rehearsal with real phones and tablets on Windows and Linux: firewall prompt, Wi-Fi loss, many devices during playback | open |
| W12 | 3. VJ | Still thumbnails on the clips of the VJ page | done (#460) |
| W13 | 5. Camera | HTTPS on the same port, with certificates that Xhape makes and a device can install | done (#481) |
| W14 | 5. Camera | A device as a camera of the VJ show: WebRTC to a Live input (`xhape-camera`), the page, the Camera role | done (#481) |
| W16 | 5. Camera | The camera page laid out as the camera of a phone, with zoom, light and, on Android, focus on a point and by hand | done |
| W17 | 5. Camera | The screen of a device as well as its camera, where its browser can share it | done |
| W18 | 5. Camera | The least delay: 60 pictures a second, a sharp picture from the start, decoding on a thread of its own, YUV handed to the GPU | done |
| W15 | 6. App | The rest of the pages over HTTPS once the device trusts the certificate, with the screen kept on | done |
| W19 | 6. App | The guide to install the certificate on iPhone and Android, which finds out by itself when the device trusts it | done |
| W20 | 6. App | The pages as an app of the device: they open without Xhape and go on by themselves when they find it | done |
| W21 | 6. App | A name for the computer on the local network (multicast DNS), in its certificate, so that the app outlives a change of address | done |
| W22 | 7. More | The tempo on the VJ page: typed, tapped, nudged, held and resynced | done |
| W23 | 7. More | The knobs of the composition, layer and clip dashboards on the VJ page | done |
| W24 | 7. More | The version of Xhape on the pages of a device that is in | done |

Phases 1 to 3 land together.

## Decisions of the owner

- A device signs in by being approved in Xhape, not with a password for each role (2026-12-24).
- Xhape makes its own certificates, so that a phone can be a camera in VJ (2026-12-25).
- The app of the devices trusts that certificate, installed on each one, instead of a public one under `xhape.app`: a show
  cannot depend on the internet (2026-12-25).
