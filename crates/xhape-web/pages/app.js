// The page of the web remote: signing in, the connection to Xhape and which screen shows. Xhape decides everything; the
// screens draw the parts it sends and send back what the finger asked for.

import { cueScreen } from "/cue.js";
import { vjScreen } from "/vj.js";
import { t } from "/words.js";

const view = document.getElementById("view");
const who = document.getElementById("who");
const offline = document.getElementById("offline");

/** An element with its properties and children. Names come from other people, so text is only ever set as text. */
export function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (name.startsWith("on")) node.addEventListener(name.slice(2), value);
    else if (name in node && name !== "role") node[name] = value;
    else node.setAttribute(name, value);
  }
  node.append(...children.filter((child) => child !== null));
  return node;
}

let socket = null;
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
  const opened = new WebSocket(`ws://${location.host}/ws`);
  socket = opened;
  opened.addEventListener("message", ({ data }) => {
    retry = 0;
    offline.hidden = true;
    hear(JSON.parse(data));
  });
  opened.addEventListener("close", () => {
    if (socket !== opened) return;
    // A device that is not in is told so before it is hung up on: it asks to come in, or it cannot.
    if (you && !["pending", "approved"].includes(you.access)) return;
    offline.replaceChildren(el("strong", {}, t("offline")), el("span", {}, t("offlineNote")));
    offline.hidden = false;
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
  who.textContent = you.access ? you.name : "";
  if (you.role !== "none") who.append(el("span", { className: "tag" }, t(`role.${you.role}`)));
  view.className = "";
  if (you.access === null) return signIn();
  if (you.access === "banned") return tell(t("banned.title"), t("banned.note"));
  if (you.access === "pending") {
    return tell(t("pending.title"), t("pending.note", you.name), el("output", { className: "code" }, you.code));
  }
  if (!you.mode) return tell(t("empty.title"), t("empty.note"));
  if (you.role === "none") return tell(t(`noRole.${you.mode}`), t("noRole.note", you.name));
  const screen = you.mode === "cue" ? cueScreen : vjScreen;
  draw = screen(view, you.role);
}

/** A screen with one thing to say. */
export function tell(title, note, ...more) {
  view.className = "tell";
  view.replaceChildren(el("h1", {}, title), el("p", {}, note), ...more);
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
  tell(t("signIn.title"), t("signIn.note"), form);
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

// A phone that wakes up has a connection that died long ago, whatever it says.
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && socket?.readyState > WebSocket.OPEN && !offline.hidden) connect();
});

tell(t("connecting"), "");
connect();
