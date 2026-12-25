// The page that makes a device a camera of the VJ show. A browser gives its camera only to a page it trusts, over
// HTTPS, so over HTTP this page explains the way there. The picture goes to Xhape through WebRTC, and the page keeps
// trying until its owner stops it.

import { el } from "/dom.js";
import { t } from "/words.js";

const view = document.getElementById("view");
const home = `http://${location.host}/`;
document.getElementById("home").href = home;

/** What is asked of the camera; it gives the nearest it has. */
const WANTED = { width: { ideal: 1920 }, height: { ideal: 1080 }, frameRate: { ideal: 30 } };
/** Bits a second at most: enough for 1080p in movement, and little for a Wi-Fi. */
const MAX_BITRATE = 10_000_000;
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
    el("p", {}, t("camera.warn.install")),
    el("a", { href: "/certificate.crt" }, t("camera.warn.certificate")),
  );
}

function film() {
  let facing = "environment";
  let stream = null;
  let peer = null;
  let again = 0;
  let awake = null;
  /** Counts the attempts, so that one that was overtaken does nothing more. */
  let turn = 0;

  const video = el("video", { muted: true, autoplay: true, playsInline: true });
  const state = el("output", { role: "status" });
  const start = el("button", { className: "primary", onclick: () => (stream ? stop() : begin()) }, t("camera.start"));
  const flip = el("button", { onclick: turnRound, hidden: true }, t("camera.flip"));
  view.className = "camera";
  view.replaceChildren(video, el("div", { className: "keys" }, state, flip, start));
  say("ready");

  function say(key, look = "") {
    state.textContent = t(`camera.${key}`);
    state.dataset.look = look;
  }

  async function begin() {
    start.disabled = true;
    const opened = await open();
    start.disabled = false;
    if (!opened) return;
    start.textContent = t("camera.stop");
    start.className = "";
    keepAwake();
    connect();
  }

  function stop() {
    hangUp();
    for (const track of stream.getTracks()) track.stop();
    stream = null;
    video.srcObject = null;
    awake?.release().catch(() => {});
    awake = null;
    flip.hidden = true;
    start.textContent = t("camera.start");
    start.className = "primary";
    say("ready");
  }

  /** Opens the camera that looks where `facing` says. */
  async function open() {
    try {
      stream = await navigator.mediaDevices.getUserMedia({ video: { ...WANTED, facingMode: facing } });
    } catch (error) {
      stream = null;
      say(error.name === "NotAllowedError" ? "denied" : "missing", "fault");
      return false;
    }
    const [track] = stream.getVideoTracks();
    track.contentHint = "motion";
    // The system took the camera away, for a call or another app.
    track.addEventListener("ended", () => {
      if (stream?.getTracks().includes(track)) stop();
    });
    video.srcObject = stream;
    // A picture of oneself is expected as in a mirror; Xhape gets it as it is.
    video.classList.toggle("mirror", facing === "user");
    const cameras = await navigator.mediaDevices.enumerateDevices();
    flip.hidden = cameras.filter(({ kind }) => kind === "videoinput").length < 2;
    return true;
  }

  async function turnRound() {
    flip.disabled = true;
    facing = facing === "user" ? "environment" : "user";
    // Phones open one camera at a time.
    const old = stream;
    stream = null;
    for (const track of old.getTracks()) track.stop();
    const opened = await open();
    flip.disabled = false;
    if (!opened) {
      stream = old;
      const fault = state.textContent;
      stop();
      state.textContent = fault;
      state.dataset.look = "fault";
      return;
    }
    const sender = peer?.getSenders()[0];
    if (sender) await sender.replaceTrack(stream.getVideoTracks()[0]).catch(connect);
  }

  function hangUp() {
    turn += 1;
    clearTimeout(again);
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
      } else if (["disconnected", "failed", "closed"].includes(made.connectionState)) retry("lost");
    });
    const sender = made.addTransceiver(stream.getVideoTracks()[0], {
      direction: "sendonly",
      sendEncodings: [{ maxBitrate: MAX_BITRATE }],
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
    if (document.visibilityState === "visible" && stream) keepAwake();
  });
}
