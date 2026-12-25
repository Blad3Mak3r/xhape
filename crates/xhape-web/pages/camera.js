// The page that makes a device a camera of the VJ show. A browser gives its camera only to a page it trusts, over
// HTTPS, so over HTTP this page explains the way there. The picture goes to Xhape through WebRTC, and the page keeps
// trying until its owner stops it.

import { el } from "/dom.js";
import { lensOf } from "/lens.js";
import { isKept } from "/offline.js";
import { pingGraph } from "/ping.js";
import { t } from "/words.js";

const view = document.getElementById("view");
// The other pages stay on HTTP, unless the device trusts the certificate.
const home = isKept() ? "/" : `http://${location.host}/`;
document.getElementById("home").href = home;

/** What is asked of the camera; it gives the nearest it has. */
const SIZE = { width: { ideal: 1920 }, height: { ideal: 1080 } };
/** Pictures a second. At 60 each one arrives sooner; at 30 the camera takes in twice the light. */
const FAST = 60;
const BRIGHT = 30;
/** What is asked of the screen, which is made smaller to fit: a larger one takes longer to encode and to decode. */
const SCREEN = { width: { max: 1920 }, height: { max: 1920 }, frameRate: { ideal: FAST } };
/** Bits a second at most: enough for 1080p in movement at 60 pictures a second, and little for a Wi-Fi. */
const MAX_BITRATE = 14_000_000;
/** The steps of the focus slider. */
const FOCUS_STEPS = 1000;
/** How far a finger slides along the zoom to double it. */
const DOUBLE_PX = 70;
const drawn = (paths) => `<svg viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor"
  stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
/** Two arrows that go round. */
const TURN = drawn('<path d="M4.4 10.4a8 8 0 0 1 14.4-2.7M19.6 13.6a8 8 0 0 1-14.4 2.7M19.2 4v4h-4M4.8 20v-4h4"/>');
const LIGHT = drawn('<path d="M13.2 3 6 13.4h5.2L10.4 21 18 10.2h-5.6z"/>');
const RETRY_MS = 2000;
/** How long a connection may take to be made. */
const CONNECT_MS = 10_000;

if (window.isSecureContext && navigator.mediaDevices) film();
else if (location.protocol === "http:") explain();
else tell(t("camera.none.title"), t("camera.none.note"));

function tell(title, note, ...more) {
  view.className = "tell";
  view.replaceChildren(el("h1", {}, title), el("p", {}, note), ...more);
}

/** Over HTTP: what the browser will say, and how to go on. */
function explain() {
  tell(
    t("camera.warn.title"),
    t("camera.warn.note"),
    el("a", { className: "primary", href: `https://${location.host}/camera` }, t("camera.warn.go")),
    el("a", { href: "/install" }, t("install.offer")),
  );
}

/** Whether a finger went from `a` to `b` on purpose. */
const moved = (a, b) => Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY) > 8;

/** A zoom with one decimal at most, as its language writes it. */
const short = (times) =>
  times.toLocaleString(document.documentElement.lang, { maximumFractionDigits: 1 }).replace(/^0(?=\D)/, "");

/** `ms` as hours, minutes and seconds. */
function clock(ms) {
  const part = (unit, at) => String(Math.floor(ms / 1000 / unit) % (at ? 60 : 100)).padStart(2, "0");
  return [3600, 60, 1].map(part).join(":");
}

function film() {
  let facing = "environment";
  let fps = FAST;
  /** Whether the picture is that of the screen, and not of a camera. */
  let ofScreen = false;
  /** While it goes from one source to another. */
  let changing = false;
  let stream = null;
  /** What the browser lets this page move of the camera that is open. */
  let lens = null;
  /** How it focuses: "auto", "point" or "hand". */
  let focusing = "auto";
  /** Whether its owner wants the picture in Xhape. */
  let sending = false;
  let peer = null;
  let again = 0;
  let awake = null;
  /** Counts the attempts, so that one that was overtaken does nothing more. */
  let turn = 0;
  let hinting = 0;
  /** When it began to send, and what moves its clock. */
  let began = 0;
  let ticking = 0;

  const state = el("output", { role: "status" });
  /** How the picture leaves: its lines, how long it has been live and its pictures a second. */
  const lines = el("b");
  const since = el("time", { role: "timer", "aria-live": "off" }, clock(0));
  const rate = el("b");
  const rateKey = el("button", { onclick: () => change({ fps: fps === FAST ? BRIGHT : FAST }) }, rate, "fps");
  const readings = el("div", { className: "band top" }, el("span", {}, lines, "p"), since, rateKey);
  const ping = pingGraph();
  const video = el("video", { muted: true, autoplay: true, playsInline: true });
  const mark = el("span", { className: "mark", hidden: true });
  const shown = el("p", { hidden: true }, t("camera.screen.note"));
  const picture = el("div", { className: "picture" }, video, mark, shown);
  const stops = el("div", { className: "stops", role: "group", "aria-label": t("camera.zoom"), hidden: true });
  const reach = el("input", {
    type: "range",
    max: FOCUS_STEPS,
    "aria-label": t("camera.focus.distance"),
    oninput: () => lens.focus.to(reach.value / FOCUS_STEPS),
  });
  const distance = el(
    "div",
    { className: "distance", hidden: true },
    el("span", {}, t("camera.focus.near")),
    reach,
    el("span", {}, t("camera.focus.far")),
  );
  const focusKey = el("button", { className: "round focus", onclick: changeFocus });
  const lightKey = el("button", { className: "round light", "aria-label": t("camera.light"), onclick: changeLight });
  lightKey.insertAdjacentHTML("beforeend", LIGHT);
  const back = el("a", { className: "round back", href: home, "aria-label": "Xhape" });
  back.append(el("img", { src: "/icon.svg", alt: "", width: 28, height: 28 }));
  const shutter = el("button", { className: "shutter", onclick: () => (sending ? stop() : send()) });
  const flip = el("button", { className: "round flip", "aria-label": t("camera.flip"), hidden: true });
  flip.addEventListener("click", () => change({ facing: facing === "user" ? "environment" : "user" }));
  flip.insertAdjacentHTML("beforeend", TURN);
  const sources = [false, true].map((screen) =>
    el("button", { onclick: () => screen !== ofScreen && change({ ofScreen: screen }) }, t(screen ? "camera.screen" : "camera")),
  );
  // The browsers of Android have no way to give the screen.
  const source = el("div", { className: "source", role: "group", hidden: !navigator.mediaDevices.getDisplayMedia }, ...sources);
  document.getElementById("bar").hidden = true;
  view.className = "camera";
  view.replaceChildren(
    picture,
    readings,
    ping.node,
    el(
      "div",
      { className: "controls" },
      distance,
      stops,
      el("div", { className: "band keys" }, focusKey, shutter, lightKey, back, state, flip, source),
    ),
  );
  touch();
  drag();
  setSending(false);
  // As in any camera, what it sees comes before the button.
  open().then((opened) => opened && say("ready"));

  function say(key, look = "") {
    clearTimeout(hinting);
    state.textContent = t(`camera.${key}`);
    state.dataset.look = look;
  }

  /** Says something for a moment, and then what it said before. */
  function hint(key) {
    if (state.dataset.look === "fault") return;
    const { textContent } = state;
    if (textContent === t(`camera.${key}`)) return;
    clearTimeout(hinting);
    state.textContent = t(`camera.${key}`);
    hinting = setTimeout(() => (state.textContent = textContent), 3000);
  }

  function setSending(on) {
    sending = on;
    shutter.classList.toggle("on", on);
    clearInterval(ticking);
    since.textContent = clock(0);
    since.classList.toggle("on", on);
    if (on) {
      began = Date.now();
      ticking = setInterval(() => (since.textContent = clock(Date.now() - began)), 500);
    }
    shutter.setAttribute("aria-label", t(on ? "camera.stop" : "camera.start"));
  }

  async function send() {
    shutter.disabled = true;
    const opened = stream !== null || (await open());
    shutter.disabled = false;
    if (!opened) return;
    setSending(true);
    keepAwake();
    connect();
  }

  function stop() {
    hangUp();
    setSending(false);
    awake?.release().catch(() => {});
    awake = null;
    say("ready");
  }

  /** Opens the camera that looks where `facing` says. */
  async function open() {
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: { ...SIZE, frameRate: { ideal: fps }, facingMode: facing, zoom: true },
      });
    } catch (error) {
      closed(error.name === "NotAllowedError" ? "denied" : "missing");
      return false;
    }
    await show();
    return true;
  }

  /** Shows the picture of `stream`, and what can be moved of it. */
  async function show() {
    const [track] = stream.getVideoTracks();
    track.contentHint = "motion";
    // The system took the camera away, for a call or another app, or its owner stopped sharing the screen.
    track.addEventListener("ended", () => {
      if (!stream?.getTracks().includes(track)) return;
      if (!ofScreen) closed("missing");
      else {
        closed("screen.ended");
        backToCamera();
      }
    });
    // The screen would show itself inside itself, without end.
    video.srcObject = ofScreen ? null : stream;
    shown.hidden = !ofScreen;
    // A picture of oneself is expected as in a mirror; Xhape gets it as it is.
    video.classList.toggle("mirror", facing === "user");
    lens = ofScreen ? null : lensOf(track, facing);
    showLens();
    showSource();
    const { width, height, frameRate } = track.getSettings();
    lines.textContent = width && height ? Math.min(width, height) : "–";
    rate.textContent = frameRate ? Math.round(frameRate) : "–";
    rateKey.disabled = ofScreen || !(track.getCapabilities?.().frameRate?.max > BRIGHT);
    rateKey.setAttribute("aria-label", t(fps === FAST ? "camera.rate.fast" : "camera.rate.bright"));
    const cameras = await navigator.mediaDevices.enumerateDevices();
    flip.hidden = ofScreen || cameras.filter(({ kind }) => kind === "videoinput").length < 2;
  }

  function showSource() {
    sources.forEach((key, at) => key.setAttribute("aria-pressed", ofScreen === (at === 1)));
  }

  /** Opens the camera again, once the page is seen: it cannot from behind another app. */
  function backToCamera() {
    if (document.hidden) document.addEventListener("visibilitychange", backToCamera, { once: true });
    else if (!stream) open();
  }

  /** There is no camera, for the reason `why`. */
  function closed(why) {
    stop();
    stream = null;
    lens = null;
    video.srcObject = null;
    flip.hidden = true;
    rateKey.disabled = true;
    ofScreen = false;
    shown.hidden = true;
    showLens();
    showSource();
    say(why, "fault");
  }

  function showLens() {
    stops.hidden = !lens?.zoom;
    stops.replaceChildren(
      ...(lens?.zoom?.stops ?? []).map((stop) => el("button", { onclick: () => zoomTo(stop) }, el("span"))),
    );
    if (lens?.zoom) showZoom();
    focusKey.hidden = !lens;
    lightKey.hidden = !lens?.light;
    lightKey.classList.remove("on");
    lightKey.setAttribute("aria-pressed", false);
    setFocusing("auto");
  }

  /** The key of the nearest stop below says the zoom there is; the others, where they lead. */
  function showZoom() {
    const { times, stops: all } = lens.zoom;
    const on = Math.max(0, all.findLastIndex((stop) => stop <= times + 0.05));
    // The one in use stays in the middle, over the button.
    stops.style.setProperty("--off", (all.length - 1) / 2 - on);
    [...stops.children].forEach((key, at) => {
      key.classList.toggle("on", at === on);
      key.setAttribute("aria-pressed", at === on);
      key.firstChild.textContent = at === on ? `${short(times)}×` : short(all[at]);
    });
  }

  function zoomTo(times) {
    lens.zoom.to(times);
    showZoom();
    // The point was one of the picture before.
    if (focusing === "point") setFocusing("auto");
  }

  function setFocusing(how) {
    focusing = how;
    distance.hidden = how !== "hand";
    if (how !== "point") mark.hidden = true;
    focusKey.textContent = how === "hand" ? "MF" : "AF";
    focusKey.classList.toggle("on", how !== "auto");
    focusKey.setAttribute("aria-label", t(`camera.focus.${lens?.focus ? how : "none"}`));
  }

  /** From automatic to by hand, and from anything else back to automatic. */
  function changeFocus() {
    if (focusing === "auto") {
      if (!lens.focus?.byHand) {
        hint(lens.focus ? "focus.touch" : "focus.none");
        return;
      }
      setFocusing("hand");
      reach.value = lens.focus.part * FOCUS_STEPS;
      lens.focus.to(lens.focus.part);
    } else {
      lens.focus.auto();
      setFocusing("auto");
    }
  }

  function changeLight() {
    const on = lightKey.classList.toggle("on");
    lightKey.setAttribute("aria-pressed", on);
    lens.light(on);
  }

  /** Focuses on what was touched. */
  function focusAt({ clientX, clientY }) {
    if (!lens) return;
    if (!lens.focus?.byPoint) {
      hint("focus.none");
      return;
    }
    const box = video.getBoundingClientRect();
    const scale = Math.min(box.width / video.videoWidth, box.height / video.videoHeight);
    // In landscape the picture starts at the left (see style.css).
    const left = matchMedia("(orientation: landscape)").matches ? 0 : (box.width - video.videoWidth * scale) / 2;
    const across = (clientX - box.left - left) / (video.videoWidth * scale);
    const y = (clientY - box.top - box.height / 2) / (video.videoHeight * scale) + 0.5;
    // Beside the picture, on the black.
    if (!(across >= 0 && across <= 1 && y >= 0 && y <= 1)) return;
    lens.focus.at(facing === "user" ? 1 - across : across, y);
    setFocusing("point");
    mark.style.left = `${clientX - box.left}px`;
    mark.style.top = `${clientY - box.top}px`;
    // It closes on the point again each time.
    mark.hidden = true;
    void mark.offsetWidth;
    mark.hidden = false;
  }

  /** One finger on the picture focuses, and two move the zoom, wherever they are on the screen. */
  function touch() {
    const fingers = new Map();
    let tap = null;
    let from = null;
    const apart = () => {
      const [a, b] = [...fingers.values()];
      return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
    };
    const follow = () => {
      from = lens?.zoom && fingers.size === 2 ? { apart: Math.max(1, apart()), times: lens.zoom.times } : null;
    };
    view.addEventListener("pointerdown", (event) => {
      fingers.set(event.pointerId, event);
      tap = fingers.size === 1 && picture.contains(event.target) ? event : null;
      follow();
    });
    view.addEventListener("pointermove", (event) => {
      if (!fingers.has(event.pointerId)) return;
      fingers.set(event.pointerId, event);
      if (tap && moved(tap, event)) tap = null;
      if (from && lens?.zoom) zoomTo((from.times * apart()) / from.apart);
    });
    // Safari would also enlarge the page.
    document.addEventListener("gesturestart", (event) => event.preventDefault());
    for (const kind of ["pointerup", "pointercancel", "pointerleave"]) {
      view.addEventListener(kind, (event) => {
        if (kind === "pointerup" && tap) focusAt(event);
        tap = null;
        fingers.delete(event.pointerId);
        follow();
      });
    }
  }

  /** A finger that slides along the keys of the zoom moves it through what is between them. */
  function drag() {
    let from = null;
    let slid = false;
    stops.addEventListener("pointerdown", (event) => {
      from = { clientX: event.clientX, clientY: event.clientY, times: lens.zoom.times };
      slid = false;
    });
    stops.addEventListener("pointermove", (event) => {
      if (!event.isPrimary || !from || !lens?.zoom || (!slid && !moved(from, event))) return;
      if (!slid) stops.setPointerCapture(event.pointerId);
      slid = true;
      // On its side the phone has the keys in a column, the largest on top.
      const upright = stops.clientWidth > stops.clientHeight;
      const slide = upright ? event.clientX - from.clientX : from.clientY - event.clientY;
      zoomTo(from.times * 2 ** (slide / DOUBLE_PX));
    });
    for (const kind of ["pointerup", "pointercancel"]) stops.addEventListener(kind, () => (from = null));
    stops.addEventListener(
      "click",
      (event) => {
        if (slid) event.stopPropagation();
        slid = false;
      },
      true,
    );
  }

  /** Goes on from another camera, at another rate, or from the screen, without stopping what is sent. */
  async function change(to) {
    if (changing) return;
    changing = true;
    // Asked for while there is still a camera to stay with.
    const screen = to.ofScreen ? await navigator.mediaDevices.getDisplayMedia({ video: SCREEN }).catch(() => null) : null;
    if (to.ofScreen && !screen) hint("screen.none");
    else {
      // Phones open one camera at a time.
      const old = stream;
      stream = screen;
      for (const track of old?.getTracks() ?? []) track.stop();
      ({ facing, fps } = { facing, fps, ...to });
      ofScreen = screen !== null;
      if (screen) await show();
      if (screen || (await open())) {
        const sender = peer?.getSenders()[0];
        if (sender) await sender.replaceTrack(stream.getVideoTracks()[0]).catch(connect);
        if (!sending) say("ready");
      }
    }
    changing = false;
  }

  function hangUp() {
    turn += 1;
    clearTimeout(again);
    ping.stop();
    peer?.close();
    peer = null;
  }

  function retry(key) {
    hangUp();
    say(key, "fault");
    again = setTimeout(connect, RETRY_MS);
  }

  async function connect() {
    hangUp();
    if (!stream) {
      // Between one camera and the other.
      again = setTimeout(connect, RETRY_MS);
      return;
    }
    const mine = turn;
    if (state.dataset.look !== "fault") say("connecting", "wait");
    const made = new RTCPeerConnection();
    peer = made;
    made.addEventListener("connectionstatechange", () => {
      if (mine !== turn) return;
      if (made.connectionState === "connected") {
        clearTimeout(again);
        say("sending", "live");
        ping.follow(made);
      } else if (["disconnected", "failed", "closed"].includes(made.connectionState)) retry("lost");
    });
    const sender = made.addTransceiver(stream.getVideoTracks()[0], {
      direction: "sendonly",
      // The Wi-Fi lets it through before what can wait.
      sendEncodings: [{ maxBitrate: MAX_BITRATE, priority: "high", networkPriority: "high" }],
    });
    preferH264(sender);
    try {
      await made.setLocalDescription(await made.createOffer());
      const answer = await fetch("/camera", {
        method: "POST",
        headers: { "Content-Type": "application/sdp" },
        body: made.localDescription.sdp,
      });
      if (mine !== turn) return;
      if (!answer.ok) {
        const why = await answer.json().catch(() => "failed");
        if (mine === turn) retry(`refused.${why}`);
        return;
      }
      await made.setRemoteDescription({ type: "answer", sdp: await answer.text() });
      if (mine === turn && made.connectionState !== "connected") {
        again = setTimeout(() => retry("lost"), CONNECT_MS);
      }
    } catch {
      if (mine === turn) retry("lost");
    }
  }

  /** Phones encode H.264 in hardware, which spares their battery. */
  function preferH264(transceiver) {
    const codecs = RTCRtpSender.getCapabilities?.("video")?.codecs;
    if (!codecs || !transceiver.setCodecPreferences) return;
    const first = ({ mimeType }) => (mimeType.toLowerCase() === "video/h264" ? 0 : 1);
    transceiver.setCodecPreferences([...codecs].sort((a, b) => first(a) - first(b)));
  }

  async function keepAwake() {
    try {
      awake = await navigator.wakeLock?.request("screen");
    } catch {
      // The phone saves battery: its owner has to keep the screen on.
    }
  }

  document.addEventListener("visibilitychange", () => {
    // The lock is lost whenever the page is left.
    if (document.visibilityState === "visible" && sending) keepAwake();
  });
}
