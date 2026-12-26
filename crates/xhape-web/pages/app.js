// The page of the web remote: signing in, the connection to Xhape and which screen shows. Xhape decides everything; the
// screens draw the parts it sends and send back what the finger asked for.

import { cueScreen } from "/cue.js";
import { el } from "/dom.js";
import { followVersions, isApp, keep, refresh, stayAwake } from "/offline.js";
import { vjScreen } from "/vj.js";
import { t } from "/words.js";

const view = document.getElementById("view");
const who = document.getElementById("who");
const version = document.getElementById("version");
const offline = document.getElementById("offline");

/** How long a connection may take to open: an address where nobody is can take minutes to say so. */
const OPEN_MS = 5000;

let socket = null;
/** Phones and tablets can have the pages as an app. */
const canInstall = !isApp && navigator.maxTouchPoints > 0;
/** An arrow that goes down into a tray. */
const INSTALL = `<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.7"
  stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v10M8 10.5l4 4 4-4M5 19h14"/></svg>`;

let retry = 0;
let again = 0;
let you = null;
/** What the screen that shows does with the parts that changed. */
let draw = null;
let parts = {};

export function send(action) {
  // What was pressed without a connection is not kept: it would come back at the wrong moment.
  if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(action));
}

function connect() {
  clearTimeout(again);
  if (socket && socket.readyState <= WebSocket.OPEN) return;
  const opened = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws`);
  socket = opened;
  const late = setTimeout(() => opened.close(), OPEN_MS);
  opened.addEventListener("open", () => {
    clearTimeout(late);
    if (retry) refresh();
  });
  opened.addEventListener("message", ({ data }) => {
    retry = 0;
    offline.hidden = true;
    hear(JSON.parse(data));
  });
  opened.addEventListener("close", () => {
    clearTimeout(late);
    if (socket !== opened) return;
    // A device that is not in is told so before it is hung up on: it asks to come in, or it cannot.
    if (you && !["pending", "approved"].includes(you.access)) return;
    // With nothing on the screen yet there is nothing out of date to cover.
    if (you) {
      offline.replaceChildren(el("strong", {}, t("offline")), el("span", {}, t("offlineNote")));
      offline.hidden = false;
    } else {
      tell(t("searching"), t("searching.note"));
    }
    retry = Math.min(retry + 1, 5);
    again = setTimeout(connect, retry * 500);
  });
}

function hear(message) {
  if (message.you) {
    you = message.you;
    parts = {};
    open();
  }
  if (message.set) {
    Object.assign(parts, message.set);
    draw?.(parts, new Set(Object.keys(message.set)));
  }
}

/** Shows the screen that goes with what the device may do now. */
function open() {
  draw = null;
  version.textContent = you.version ?? "";
  who.replaceChildren(el("span", { className: "name" }, you.access ? you.name : ""));
  if (you.role !== "none") who.append(el("span", { className: "tag" }, t(`role.${you.role}`)));
  view.className = "";
  // Whoever follows the grid can also send a camera.
  if (you.mode === "vj" && !["none", "camera"].includes(you.role)) {
    who.append(el("a", { className: "key", href: "/camera" }, t("camera")));
  }
  if (canInstall && you.access) {
    const key = el("a", { className: "key", href: "/install", "aria-label": t("install") });
    key.innerHTML = INSTALL;
    who.append(key);
  }
  if (you.access === null) return signIn();
  if (you.access === "banned") return tell(t("banned.title"), t("banned.note"));
  if (you.access === "pending") {
    return tell(t("pending.title"), t("pending.note", you.name), el("output", { className: "code" }, you.code));
  }
  if (!you.mode) return tell(t("empty.title"), t("empty.note"));
  if (you.role === "none") return tell(t(`noRole.${you.mode}`), t("noRole.note", you.name));
  if (you.role === "camera") {
    return tell(t("camera.role.title"), t("camera.role.note"), el("a", { className: "primary", href: "/camera" }, t("camera.open")));
  }
  const screen = you.mode === "cue" ? cueScreen : vjScreen;
  draw = screen(view, you.role);
  stayAwake();
}

/** A screen with one thing to say. */
export function tell(title, note, ...more) {
  view.className = "tell";
  view.replaceChildren(el("h1", {}, title), el("p", {}, note), ...more.filter((node) => node !== null));
}

function signIn() {
  const name = el("input", { id: "name", maxLength: 40, autocomplete: "off", required: true });
  const failed = el("p", { className: "failed", role: "alert" });
  const submit = el("button", { className: "primary" }, t("signIn.send"));
  const form = el(
    "form",
    {
      onsubmit: async (event) => {
        event.preventDefault();
        submit.disabled = true;
        const reason = await ask(name.value);
        submit.disabled = false;
        if (reason) failed.textContent = t(`signIn.failed.${reason}`);
        else connect();
      },
    },
    el("label", { htmlFor: "name" }, t("signIn.name")),
    name,
    submit,
    failed,
  );
  tell(
    t("signIn.title"),
    t("signIn.note"),
    form,
    canInstall ? el("a", { href: "/install" }, t("install.offer")) : null,
  );
}

/** Asks to come in under `name`. Answers why not, or nothing. */
async function ask(name) {
  try {
    const answer = await fetch("/sign-in", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name, touches: navigator.maxTouchPoints }),
    });
    return answer.ok ? null : await answer.json();
  } catch {
    return "offline";
  }
}

addEventListener("online", connect);
// A phone that wakes up has a connection that died long ago, whatever it says.
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && socket?.readyState > WebSocket.OPEN && !offline.hidden) connect();
  if (draw) stayAwake();
});

followVersions();
keep();
tell(t("connecting"), "");
connect();
