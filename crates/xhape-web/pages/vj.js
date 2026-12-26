// The page of a VJ show: the clips of the deck, the master, video, audio and transition faders of each layer, the knobs
// of the dashboards and the tempo.

import { send } from "/app.js";
import { el } from "/dom.js";
import { t } from "/words.js";

const FADERS = ["master", "video", "audio", "transition"];
const GROUP_FADERS = ["master", "video"];
/** The least time between two values of a fader. */
const SEND_MS = 33;
/** How long a fader that was let go waits for Xhape to say its value back. */
const SETTLE_MS = 400;
/** How long after a picture could not be had it is asked for again, at first, and how many times. */
const RETRY_MS = 2000;
const RETRIES = 5;
/** How many of the last taps are told: as many as Xhape reads the tempo from. */
const TAPS = 8;
/** Where the clips and the tempo are always in sight, and only the faders and the dashboards take turns (style.css). */
const wide = matchMedia("(width >= 900px)");

export function vjScreen(view, role) {
  const launches = role !== "viewer";
  const fades = role === "operator";
  const decks = el("nav", { className: "decks" });
  const grid = el("div", { className: "grid" });
  const mixer = el("section", { className: "mixer" });
  const boards = el("section", { className: "mixer boards" });
  const tempo = tempoBar(fades);
  const tabs = ["clips", "faders", "dashboard", "tempo"].map((key) =>
    el("button", { onclick: () => show(key), value: key }, t(key)),
  );
  const show = (key) => {
    view.dataset.tab = key;
    for (const tab of tabs) tab.ariaPressed = tab.value === key;
  };
  wide.onchange = () => {
    if (wide.matches && view.dataset.tab !== "dashboard") show("faders");
  };
  const stopAll = el("button", { disabled: !launches, onclick: () => send({ do: "stopAll" }) }, t("stopAll"));
  view.className = "vj";
  show(wide.matches ? "faders" : "clips");
  view.replaceChildren(
    el("nav", { className: "tabs" }, ...tabs),
    el("section", { className: "clips" }, el("div", { className: "tools" }, decks, stopAll), grid),
    mixer,
    boards,
    tempo.node,
  );

  let cells = new Map();
  /** The pictures on the grid, kept while it is drawn again so that they do not blink. */
  let pictures = new Map();
  let columns = new Map();
  let strips = new Map();
  let composition = null;
  let dashboards = [];
  let rows = "";
  /** The layers of each group, to say on its header that something of it plays. */
  let groups = new Map();
  /** The groups folded or opened on this device, which says nothing to Xhape; the others are as Xhape has them. */
  const folds = new Map();
  /** What a folded group hides, in the grid and in the mixer. */
  let inGrid = [];
  let inMixer = [];

  return (parts, changed) => {
    if (changed.has("grid")) {
      drawGrid(parts.grid);
      // The mixer is built again only when its layers changed, never under a finger that holds a fader.
      const now = JSON.stringify(
        parts.grid.rows.map(({ id, name, number, color, within }) => [id, name, number, color, within]),
      );
      if (now !== rows) {
        rows = now;
        buildMixer(parts.grid);
        changed.add("levels").add("air");
      }
      fold();
    }
    if (changed.has("levels")) {
      for (const [id, faders] of strips) {
        for (const key of Object.keys(faders)) faders[key].set(parts.levels[id]?.[key] ?? 0);
      }
    }
    if (changed.has("dashboards")) buildBoards(parts.dashboards);
    if (changed.has("dashboards") || changed.has("knobs")) {
      for (const { id, knobs } of dashboards) {
        for (const [at, knob] of knobs) knob.set(parts.knobs[id]?.[at] ?? 0);
      }
    }
    if (changed.has("air") || changed.has("grid")) drawAir(parts.air);
    if (changed.has("air") || changed.has("dashboards")) showBoards(parts.air);
    if (changed.has("tempo")) tempo.draw(parts.tempo);
  };

  function buildBoards(list) {
    const none = el("p", { className: "dim" }, t("dashboard.none"));
    dashboards = list.map((board) => {
      const layer = board.number && (board.layer ?? t("layer", board.number));
      const clip = board.clip && (board.clip.word ? t(board.clip.word) : board.clip.name);
      const name = clip ?? layer ?? t("composition");
      const knobs = new Map(
        board.knobs.map(({ knob, name: own, auto }) => {
          const text = auto ? () => t("knob.auto") : percent;
          const action = (value) => ({ do: "knob", board: board.board, knob, value });
          return [knob, fader(own ?? t("knob", knob + 1), fades && !auto, text, action, name)];
        }),
      );
      const strip = el(
        "div",
        { className: "strip" },
        el("h2", {}, name, clip ? el("span", { className: "dim" }, ` · ${layer}`) : null),
        ...[...knobs.values()].map(({ node }) => node),
      );
      tint(strip, board);
      return { id: board.id, ofClip: Boolean(clip), strip, knobs };
    });
    boards.replaceChildren(...dashboards.map(({ strip }) => strip), none);
  }

  /** The dashboard of a clip is there while the clip plays. */
  function showBoards(air) {
    const playing = new Set((air?.playing ?? []).map((clip) => clip.clip));
    for (const { id, ofClip, strip } of dashboards) strip.hidden = ofClip && !playing.has(id);
    boards.lastElementChild.hidden = dashboards.some(({ strip }) => !strip.hidden);
  }

  function fold() {
    for (const { nodes, within } of [...inGrid, ...inMixer]) {
      const hidden = within.some((id) => groups.get(id).folded());
      for (const node of nodes) node.hidden = hidden;
    }
    for (const group of groups.values()) group.toggle.ariaExpanded = !group.folded();
  }

  function drawGrid(show) {
    decks.replaceChildren(
      ...show.decks.map((deck, at) =>
        el(
          "button",
          {
            disabled: !launches,
            ariaPressed: deck.id === show.deck,
            onclick: () => send({ do: "deck", deck: deck.id }),
          },
          deck.name ?? t("deck", at + 1),
        ),
      ),
    );
    cells = new Map();
    columns = new Map();
    grid.style.setProperty("--columns", show.columns.length);
    const heads = show.columns.map((column, at) => {
      const head = el(
        "button",
        {
          className: "column",
          disabled: !launches,
          ariaLabel: column.name ?? t("column", at + 1),
          onclick: () => send({ do: "column", column: column.id }),
        },
        column.name ?? String(at + 1),
      );
      columns.set(column.id, head);
      return head;
    });
    groups = new Map();
    inGrid = [];
    const before = pictures;
    pictures = new Map();
    const pictured = (clip) => {
      const source = `/picture/${clip.id}?v=${clip.picture}`;
      const node = before.get(source) ?? picture(source);
      pictures.set(source, node);
      return node;
    };
    const lines = show.rows.flatMap((row) => {
      const nodes = row.group ? groupLine(row, show) : layerLine(row, pictured);
      inGrid.push({ nodes, within: row.within });
      for (const id of row.group ? [] : row.within) groups.get(id).layers.add(row.id);
      return nodes;
    });
    grid.replaceChildren(el("span", { className: "corner" }), ...heads, ...lines);
  }

  function groupLine(group, show) {
    const name = nameOf(group);
    const folded = () => folds.get(group.id) ?? group.folded;
    const toggle = el(
      "button",
      {
        className: "fold",
        onclick: () => {
          folds.set(group.id, !folded());
          fold();
        },
      },
      el("span", { className: "name" }, name),
    );
    const head = el("div", { className: "layer group" }, toggle, stopKey(name, { do: "stopGroup", group: group.id }));
    head.style.setProperty("--depth", group.within.length + 1);
    groups.set(group.id, { folded, toggle, head, layers: new Set() });
    const columns = show.columns.map((column, at) => {
      const words = column.name ?? t("column", at + 1);
      return el(
        "button",
        {
          className: "groupColumn",
          disabled: !launches,
          ariaLabel: t("groupColumn", words, name),
          onclick: () => send({ do: "groupColumn", group: group.id, column: column.id }),
        },
        column.name ?? String(at + 1),
      );
    });
    return [head, ...columns];
  }

  function stopKey(name, action) {
    return el(
      "button",
      { className: "stop", disabled: !launches, ariaLabel: t("stopLayer", name), onclick: () => send(action) },
      "■",
    );
  }

  function layerLine(layer, pictured) {
    const name = nameOf(layer);
    const head = el(
      "div",
      { className: "layer" },
      el("span", { className: "name" }, name),
      stopKey(name, { do: "stopLayer", layer: layer.id }),
    );
    head.style.setProperty("--depth", layer.within.length);
    tint(head, layer);
    return [head, ...layer.clips.map((clip) => cell(clip, pictured))];
  }

  function cell(clip, pictured) {
    if (!clip) return el("span", { className: "empty" });
    const left = el("span", { className: "left" });
    const bar = el("progress", { max: 1, value: 0 });
    const node = el(
      "button",
      { className: "clip", disabled: !launches },
      el("span", { className: "picture" }, ...(clip.picture ? [pictured(clip)] : []), left, bar),
      el("span", { className: "name" }, clip.word ? t(clip.word) : clip.name),
    );
    if (clip.held) {
      left.textContent = t("clip.held");
      node.classList.add("held");
      holds(node, { do: "press", clip: clip.id }, { do: "release", clip: clip.id });
    } else {
      // A tap, so that the finger that scrolls the grid launches nothing.
      node.addEventListener("click", () => {
        send({ do: "press", clip: clip.id });
        send({ do: "release", clip: clip.id });
      });
    }
    cells.set(clip.id, { node, left, bar, rest: left.textContent });
    return node;
  }

  function drawAir(air) {
    const playing = new Map((air?.playing ?? []).map((clip) => [clip.clip, clip]));
    const waiting = new Map((air?.waiting ?? []).map((clip) => [clip.clip, clip]));
    for (const [id, { node, left, bar, rest }] of cells) {
      const on = playing.get(id);
      const wait = waiting.get(id);
      node.classList.toggle("on", Boolean(on));
      node.classList.toggle("stopping", Boolean(on?.stopping));
      node.classList.toggle("waiting", Boolean(wait));
      node.ariaPressed = Boolean(on);
      const text = wait ? t("clip.waiting", wait.beats) : on ? `▶ ${on.left ?? ""}` : rest;
      if (left.textContent !== text) left.textContent = text;
      bar.value = on?.progress ?? 0;
    }
    const busy = new Set((air?.playing ?? []).map((clip) => clip.layer));
    for (const { head, layers } of groups.values()) head.classList.toggle("on", [...layers].some((id) => busy.has(id)));
    for (const [id, head] of columns) head.classList.toggle("on", id === air?.column);
    composition?.master.set(air?.master ?? 1);
    composition?.blackout(Boolean(air?.blackout));
  }

  function buildMixer(show) {
    let dark = false;
    const blackout = el(
      "button",
      { className: "blackout", disabled: !fades, onclick: () => send({ do: "blackout", on: !dark }) },
      t("blackout"),
    );
    const master = fader(t("fader.master"), fades, percent, (value) => ({ do: "master", value }));
    composition = {
      master,
      blackout(on) {
        dark = on;
        blackout.ariaPressed = on;
        blackout.textContent = t(on ? "blackout.on" : "blackout");
      },
    };
    strips = new Map();
    inMixer = [];
    const sections = show.rows.map((row) => {
      const name = nameOf(row);
      const faders = {};
      for (const key of row.group ? GROUP_FADERS : FADERS) {
        const text = key === "transition" ? (value) => `${(value * show.maxTransition).toFixed(1)} s` : percent;
        const action = row.group ? { do: "groupFader", group: row.id } : { do: "fader", layer: row.id };
        faders[key] = fader(t(`fader.${key}`), fades, text, (value) => ({ ...action, fader: key, value }), name);
      }
      strips.set(row.id, faders);
      const className = row.group ? "strip group" : "strip";
      const strip = el("div", { className }, el("h2", {}, name), ...Object.values(faders).map(({ node }) => node));
      strip.style.setProperty("--depth", row.within.length + (row.group ? 1 : 0));
      tint(strip, row);
      inMixer.push({ nodes: [strip], within: row.within });
      return strip;
    });
    mixer.replaceChildren(
      el("div", { className: "strip" }, el("h2", {}, t("composition")), master.node, blackout),
      ...sections,
    );
  }
}

const nameOf = (row) => row.name ?? t(row.group ? "group" : "layer", row.number);
const percent = (value) => `${Math.round(value * 100)} %`;

function tint(node, layer) {
  if (layer.color) node.style.setProperty("--trace", `rgb(${layer.color.join(" ")})`);
}

/** A still picture that says nothing the name does not. It stays out of sight until it is there. */
function picture(source) {
  const node = el("img", { alt: "", loading: "lazy", decoding: "async", draggable: false });
  let tries = 0;
  node.addEventListener("load", () => node.classList.add("ready"));
  node.addEventListener("error", () => {
    if (tries >= RETRIES) return;
    // The file may still be being read, or be missing for now.
    setTimeout(() => (node.src = `${source}&try=${tries}`), RETRY_MS * 2 ** tries++);
  });
  node.src = source;
  return node;
}

/** The tempo of the show and its beats. */
function tempoBar(enabled) {
  let taps = [];
  let now = { bpm: 0, held: false };
  const key = (text, label, action) =>
    el("button", { disabled: !enabled, ariaLabel: label, onclick: () => send(action()) }, text);
  const once = (text, label, name) => key(text, label, () => ({ do: "tempo", key: name }));
  const beats = [0, 1, 2, 3].map(() => el("span"));
  const bpm = el("input", {
    inputMode: "decimal",
    enterKeyHint: "done",
    autocomplete: "off",
    maxLength: 8,
    disabled: !enabled,
    onfocus: () => bpm.select(),
    onkeydown: (event) => event.key === "Enter" && bpm.blur(),
    onchange: () => send({ do: "bpm", text: bpm.value }),
    onblur: () => write(),
  });
  const tap = el("button", { className: "tap", disabled: !enabled }, t("tempo.tap"));
  // The moment is that of the finger and not that of its arrival, which the Wi-Fi delays more or less each time.
  const tapped = (event) => {
    taps = [...taps, event.timeStamp].slice(-TAPS);
    if (taps.length > 1) send({ do: "tap", taps });
  };
  tap.addEventListener("pointerdown", tapped);
  tap.addEventListener("keydown", (event) => isKey(event) && !event.repeat && tapped(event));
  const nudge = (text, label, direction) => {
    const node = el("button", { disabled: !enabled, ariaLabel: label }, text);
    holds(node, { do: "nudge", direction }, { do: "nudge", direction: 0 });
    return node;
  };
  const resync = once(t("tempo.resync"), t("tempo.resync.note"), "resync");
  const pause = key(t("pause"), t("tempo.pause.note"), () => ({ do: "holdBeats", on: !now.held }));
  const write = () => (bpm.value = now.bpm.toFixed(2));

  return {
    node: el(
      "section",
      { className: "tempo" },
      el("div", { className: "beats", ariaHidden: true }, ...beats),
      el("label", { className: "bpm" }, bpm, " BPM"),
      el("div", { className: "pair" }, once("−", t("tempo.minus"), "minus"), once("+", t("tempo.plus"), "plus")),
      tap,
      el("div", { className: "pair" }, once("÷2", t("tempo.half"), "half"), once("×2", t("tempo.double"), "double")),
      el("div", { className: "pair" }, nudge("◀◀", t("tempo.slower"), -1), nudge("▶▶", t("tempo.faster"), 1)),
      el("div", { className: "pair" }, resync, pause),
    ),
    draw(next) {
      now = next;
      if (document.activeElement !== bpm) write();
      beats.forEach((node, at) => {
        node.classList.toggle("on", at === now.beat);
        node.classList.toggle("held", now.held);
      });
      pause.ariaPressed = now.held;
      // In an Ableton Link session the bar is everybody's.
      resync.disabled = !enabled || now.link;
    },
  };
}

const isKey = (event) => event.key === "Enter" || event.key === " ";

/** Asks for `down` when a finger lands on the node and for `up` when it leaves. */
function holds(node, down, up) {
  let held = false;
  const press = () => {
    if (held) return;
    held = true;
    send(down);
  };
  const release = () => {
    if (!held) return;
    held = false;
    send(up);
  };
  node.addEventListener("pointerdown", (event) => {
    node.setPointerCapture(event.pointerId);
    press();
  });
  node.addEventListener("pointerup", release);
  node.addEventListener("pointercancel", release);
  node.addEventListener("keydown", (event) => isKey(event) && press());
  node.addEventListener("keyup", (event) => isKey(event) && release());
  node.addEventListener("blur", release);
  node.addEventListener("contextmenu", (event) => event.preventDefault());
}

/** A fader that moves as much as the finger does, so that touching it never makes the level jump. */
function fader(name, enabled, text, action, owner = t("composition")) {
  const fill = el("span", { className: "fill" });
  const reading = el("output");
  const node = el(
    "div",
    {
      className: "fader",
      role: "slider",
      tabIndex: enabled ? 0 : -1,
      ariaLabel: `${owner} · ${name}`,
      ariaValueMin: 0,
      ariaValueMax: 100,
      ariaDisabled: !enabled,
    },
    fill,
    el("span", { className: "name" }, name),
    reading,
  );
  let value = 0;
  let finger = null;
  let settles = 0;
  let sent = 0;
  let timer = 0;

  function show(next) {
    value = next;
    node.style.setProperty("--value", value);
    node.ariaValueNow = Math.round(value * 100);
    reading.textContent = text(value);
    node.ariaValueText = reading.textContent;
  }

  function tell() {
    clearTimeout(timer);
    const wait = sent + SEND_MS - Date.now();
    if (wait > 0) {
      timer = setTimeout(tell, wait);
      return;
    }
    sent = Date.now();
    settles = sent + SETTLE_MS;
    send(action(value));
  }

  function move(next) {
    next = Math.min(1, Math.max(0, next));
    if (next === value) return;
    show(next);
    tell();
  }

  if (enabled) {
    node.addEventListener("pointerdown", (event) => {
      if (finger) return;
      node.setPointerCapture(event.pointerId);
      finger = { id: event.pointerId, x: event.clientX, from: value };
    });
    node.addEventListener("pointermove", (event) => {
      if (event.pointerId === finger?.id) move(finger.from + (event.clientX - finger.x) / node.clientWidth);
    });
    const drop = (event) => {
      if (event.pointerId === finger?.id) finger = null;
    };
    node.addEventListener("pointerup", drop);
    node.addEventListener("pointercancel", drop);
    node.addEventListener("keydown", (event) => {
      const step = { ArrowRight: 0.05, ArrowUp: 0.05, ArrowLeft: -0.05, ArrowDown: -0.05 }[event.key];
      if (!step) return;
      event.preventDefault();
      move(value + step);
    });
  }
  show(0);
  return {
    node,
    /** What Xhape says, unless the finger is saying otherwise. */
    set(next) {
      if (finger || Date.now() < settles || next === value) return;
      show(next);
    },
  };
}
