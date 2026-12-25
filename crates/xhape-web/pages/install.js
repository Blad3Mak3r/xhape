// The page that explains how to have the web remote as an app of the device. First the device has to trust the
// certificate of Xhape: this page finds out by itself when it does. Then its browser can add the app.

import { el } from "/dom.js";
import { isApp, keep } from "/offline.js";
import { t } from "/words.js";

const RETRY_MS = 3000;
/** How long an address may take to answer: a phone looks for a name for a few seconds. */
const ANSWER_MS = 6000;

const view = document.getElementById("view");
/** What the browser gives when it can add the app by itself. */
let offered = null;
/** Draws the way to add the app, once the device trusts Xhape. */
let drawAdd = null;

addEventListener("beforeinstallprompt", (event) => {
  event.preventDefault();
  offered = event;
  drawAdd?.();
});
addEventListener("appinstalled", () => {
  offered = null;
  show(t("install.done.title"), el("p", {}, t("install.done.note")));
});

let system = /Android/.test(navigator.userAgent) ? "android" : "apple";

function show(title, ...rest) {
  view.className = "tell guide";
  view.replaceChildren(el("h1", {}, title), ...rest.filter((node) => node !== null));
}

/** The keys that change between the steps of each system. */
function systems(draw) {
  const key = (name) =>
    el(
      "button",
      {
        "aria-pressed": String(system === name),
        onclick: () => {
          system = name;
          draw();
        },
      },
      t(`install.${name}`),
    );
  return el("div", { className: "systems", role: "group", "aria-label": t("install.system") }, key("apple"), key("android"));
}

const steps = (...texts) => el("ol", {}, ...texts.map((step) => el("li", {}, ...[step].flat())));

/** The first step: the certificate. */
function trust() {
  const state = el("output", { role: "status" }, t("install.waiting"));
  const next = el("a", { className: "primary", hidden: true }, t("install.next"));
  const download = () => el("a", { className: "download", href: "/certificate.crt" }, t("install.download"));

  function draw() {
    show(
      t("install.trust.title"),
      el("p", {}, t("install.trust.note")),
      systems(draw),
      system === "apple"
        ? steps(
            [t("install.apple.download"), download()],
            t("install.apple.profile"),
            t("install.apple.trust"),
          )
        : steps(
            [t("install.android.download"), download()],
            t("install.android.settings"),
            t("install.android.choose"),
          ),
      state,
      next,
      el("a", { href: "/" }, t("install.skip")),
    );
  }

  draw();
  look(({ href }) => {
    state.textContent = t("install.trusted");
    next.href = href;
    next.hidden = false;
  });
}

/** Waits until an address of Xhape answers over HTTPS without a warning. */
async function look(found) {
  const name = await askName();
  for (;;) {
    const address = document.visibilityState === "visible" && (await trusted(name));
    if (address) return found(address);
    await new Promise((resolve) => setTimeout(resolve, RETRY_MS));
  }
}

async function askName() {
  try {
    return await (await fetch("/name")).text();
  } catch {
    return null;
  }
}

/** The page to go on with, or nothing. The name is better than the address, which can change. */
async function trusted(name) {
  const port = location.port && `:${location.port}`;
  const byName = new URL(`https://${name}${port}/install`);
  if (name && (await answers(byName))) return byName;
  // Over HTTPS this address is already known not to be trusted, only accepted by hand.
  const byAddress = new URL(`https://${location.host}/install`);
  if (location.protocol === "http:" && (await answers(byAddress))) return byAddress;
  return null;
}

async function answers({ origin }) {
  try {
    await fetch(`${origin}/name`, { mode: "no-cors", cache: "no-store", signal: AbortSignal.timeout(ANSWER_MS) });
    return true;
  } catch {
    return false;
  }
}

/** The second step: the app. */
function add() {
  const byAddress = /^[\d.]+$/.test(location.hostname);
  drawAdd = () => {
    const button = el("button", { className: "primary", onclick: () => offered?.prompt() }, t("install.add"));
    show(
      t("install.add.title"),
      el("p", {}, t("install.add.note")),
      ...(offered
        ? [button]
        : [
            systems(drawAdd),
            system === "apple"
              ? steps(t("install.apple.share"), t("install.apple.add"))
              : steps(t("install.android.menu"), t("install.android.add")),
          ]),
      byAddress ? el("p", { className: "failed" }, t("install.byAddress")) : null,
      el("a", { href: "/" }, t("install.skip")),
    );
  };
  drawAdd();
}

if (isApp) location.replace("/");
else if (location.protocol === "https:" && (await keep())) add();
else trust();
