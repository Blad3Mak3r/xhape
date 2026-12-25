// The page of a CUE show: where it is, what comes next and, for an operator, the keys that run it.

import { send, tell } from "/app.js";
import { el } from "/dom.js";
import { t } from "/words.js";

/** How long Stop is held before it stops, as the lock of Xhape. */
const HOLD_MS = 700;
/** After GO the key rests until Xhape has said what the next one does, so that a double tap is one GO. */
const REST_MS = 500;
/** How long the list stays where the finger left it before it follows the show again. */
const BROWSE_MS = 6000;

export function cueScreen(view, role) {
  const operator = role === "operator";
  let screen = null;

  return (parts, changed) => {
    if (!parts.show.ready) {
      screen = null;
      tell(t("notReady.title"), t("notReady.note"), el("p", { className: "project" }, parts.show.project));
      return;
    }
    if (!screen) {
      screen = build(view, operator);
      changed = new Set(Object.keys(parts));
    }
    screen(parts, changed);
  };
}

const name = (cue) => {
  if (!cue) return "";
  const text = cue.word ? t(cue.word) : cue.name;
  return cue.word?.startsWith("action") && cue.detail ? `${text} · ${cue.detail}` : text;
};

const legend = (key) => el("h2", {}, t(key));

function build(view, operator) {
  const clock = el("output", { className: "clock" });
  const state = el("span", { className: "state" });
  const entry = el("strong", { className: "entry" });
  const setlist = el("span", { className: "dim" });
  const warning = el("p", { className: "failed", hidden: true }, t("sendsFailed"));
  const order = el("ol", { className: "order" });
  const standby = el("div", { className: "standby" });
  const running = el("div", { className: "running" });
  const notes = el("div", { className: "notes" });
  const list = el("ol", { className: "cues" });
  const keys = operator ? operatorKeys() : null;

  view.className = "cue";
  view.replaceChildren(
    el("section", { className: "plate" }, clock, el("div", {}, state, entry, setlist), warning),
    el("section", { className: "now" }, legend("standby"), standby, legend("running"), running, notes),
    el("section", { className: "entries" }, legend("order"), order),
    el("section", { className: "list" }, legend("cues"), list),
    ...(keys ? [keys.node] : []),
  );

  let cues = new Map();
  let rows = [];
  let followed = null;
  let browsed = 0;
  list.addEventListener("pointerdown", () => (browsed = Date.now()));
  list.addEventListener("wheel", () => (browsed = Date.now()), { passive: true });

  return (parts, changed) => {
    if (changed.has("show")) drawShow(parts.show);
    if (changed.has("cues")) {
      cues = new Map(parts.cues.map((cue) => [cue.id, cue]));
      rows = parts.cues.map((cue) => cueRow(cue, operator));
      list.replaceChildren(...(rows.length ? rows.map((row) => row.node) : [el("li", { className: "dim" }, t("cues.none"))]));
      followed = null;
    }
    if (changed.has("statuses") || changed.has("cues")) {
      parts.statuses.each.forEach((status, at) => rows[at]?.status(status));
      follow(parts.statuses.follow);
    }
    if (changed.has("tick") || changed.has("cues")) drawTick(parts.tick);
  };

  function drawShow(show) {
    const at = show.entries.findIndex((entry) => entry.status === "current");
    entry.textContent = show.name;
    setlist.textContent = [show.setlist, at < 0 ? "" : `${at + 1} / ${show.entries.length}`, show.duration]
      .filter(Boolean)
      .join(" · ");
    order.replaceChildren(
      ...show.entries.map((entry) =>
        el(
          "li",
          { className: entry.status },
          el("span", { className: "number" }, entry.number),
          el("span", { className: "name" }, entry.name),
          el("span", { className: "tag" }, t(`order.${entry.status}`)),
        ),
      ),
    );
    order.querySelector(".current")?.scrollIntoView({ block: "nearest", inline: "center" });
    notes.dataset.entry = show.notes;
  }

  function drawTick(tick) {
    clock.textContent = tick.clock;
    // The show says more than the transport (a wait, a loop that ends), but not that it was stopped.
    state.textContent = tick.status === "ready" ? t(`state.${tick.state}`) : t(`show.${tick.status}`);
    state.className = `state ${tick.status === "blocked" ? "blocked" : tick.state}`;
    warning.hidden = !tick.sendsFailed;

    const next = tick.next && cues.get(tick.next.id);
    standby.replaceChildren(
      ...(next
        ? [
            el("span", { className: "number" }, next.number),
            el("strong", { className: "name" }, name(next)),
            el("span", { className: "left" }, tick.next.left),
          ]
        : [el("span", { className: "dim" }, t("standby.none"))]),
    );
    const bars = tick.running.map((run) =>
      el(
        "div",
        { className: "run" },
        el("span", { className: "number" }, cues.get(run.id)?.number ?? ""),
        el("span", { className: "name" }, name(cues.get(run.id))),
        el("span", { className: "left" }, run.left),
        el("progress", { value: run.progress, max: 1 }),
      ),
    );
    running.replaceChildren(...(bars.length ? bars : [el("span", { className: "dim" }, t("running.none"))]));
    const texts = [notes.dataset.entry, ...tick.notes.map((note) => note.text)].filter(Boolean);
    notes.replaceChildren(...(texts.length ? [legend("notes"), ...texts.map((text) => el("p", {}, text))] : []));
    keys?.draw(tick);
  }

  function follow(at) {
    if (at === null || at === followed || Date.now() - browsed < BROWSE_MS) return;
    followed = at;
    const row = rows[at]?.node;
    // Only the list moves: scrollIntoView would move the page under the keys too.
    if (row) list.scrollTo({ top: row.offsetTop - list.clientHeight / 3, behavior: "smooth" });
  }
}

function cueRow(cue, operator) {
  const status = el("span", { className: "tag" });
  const node = el(
    "li",
    {},
    el("span", { className: "number" }, cue.number),
    el("span", { className: "name" }, name(cue)),
    el("span", { className: "track" }, cue.track),
    status,
    el("span", { className: "time" }, cue.time),
    el("span", { className: "duration" }, cue.duration ?? ""),
  );
  if (cue.color) node.style.setProperty("--trace", cue.color);
  if (operator) {
    // Two taps, because one of them can be the finger that scrolls.
    const go = el("button", { onclick: () => send({ do: "cue", number: cue.number }) }, t("goHere"));
    node.tabIndex = 0;
    const open = () => {
      const was = node.classList.contains("open");
      for (const other of node.parentElement.querySelectorAll(".open")) other.classList.remove("open");
      node.classList.toggle("open", !was);
      node.scrollIntoView({ block: "nearest" });
    };
    node.addEventListener("click", open);
    node.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && event.target === node) open();
    });
    node.append(go);
  }
  return {
    node,
    status(key) {
      node.dataset.status = key;
      status.textContent = t(`status.${key}`);
    },
  };
}

function operatorKeys() {
  let rests = 0;
  let last = null;
  const go = el("button", {
    className: "go",
    onclick: () => {
      rests = Date.now() + REST_MS;
      go.disabled = true;
      send({ do: "go" });
      setTimeout(() => last && draw(last), REST_MS);
    },
  });
  const play = el("button", { onclick: () => send({ do: last?.state === "playing" ? "pause" : "play" }) });
  const cancel = el("button", { hidden: true, onclick: () => send({ do: "cancelDevamp" }) }, t("cancelDevamp"));
  const stop = holdButton(t("stop"), t("stopHold"), () => send({ do: "stop" }));

  function draw(tick) {
    last = tick;
    go.textContent = t(`go.${tick.go}`);
    go.disabled = tick.go === "none" || Date.now() < rests;
    play.textContent = t(tick.state === "playing" ? "pause" : "play");
    cancel.hidden = !tick.devampPending;
  }
  return { node: el("section", { className: "keys" }, go, cancel, play, stop), draw };
}

/** A key that acts only after it was held for a while. */
function holdButton(title, hint, act) {
  let timer = 0;
  const release = () => {
    clearTimeout(timer);
    timer = 0;
    button.classList.remove("holding");
  };
  const press = () => {
    if (timer) return;
    button.classList.add("holding");
    timer = setTimeout(() => {
      release();
      act();
    }, HOLD_MS);
  };
  const isKey = (event) => event.key === "Enter" || event.key === " ";
  const button = el(
    "button",
    {
      className: "hold",
      onpointerdown: press,
      onpointerup: release,
      onpointerleave: release,
      onpointercancel: release,
      onkeydown: (event) => isKey(event) && press(),
      onkeyup: (event) => isKey(event) && release(),
      onblur: release,
      oncontextmenu: (event) => event.preventDefault(),
    },
    title,
    el("small", {}, hint),
  );
  return button;
}
