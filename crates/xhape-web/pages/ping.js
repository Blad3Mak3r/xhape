// How long a packet takes to go to Xhape and come back, as a number and a line of the last minute.

import { el } from "/dom.js";
import { t } from "/words.js";

/** The browser measures it once a second. */
const EVERY_MS = 1000;
const KEPT = 60;
/** The least the line spans, so that a good network looks calm, in milliseconds. */
const SPAN = 50;
/** From here on it is seen on stage. */
const SLOW = 100;

/** A graph that is hidden until it follows a connection. */
export function pingGraph() {
  const number = el("b");
  const node = el("div", { className: "ping", hidden: true }, el("span", {}, "ping"), el("span", {}, number, " ms"));
  node.insertAdjacentHTML(
    "beforeend",
    `<svg viewBox="0 0 ${KEPT - 1} 1" preserveAspectRatio="none" aria-hidden="true"><polyline vector-effect="non-scaling-stroke"/></svg>`,
  );
  const line = node.querySelector("polyline");
  let times = [];
  let timer = 0;

  function draw() {
    const last = Math.round(times.at(-1));
    const top = Math.max(SPAN, ...times);
    number.textContent = last;
    node.classList.toggle("slow", last >= SLOW);
    // The newest is always at the right.
    line.setAttribute("points", times.map((time, at) => `${KEPT - times.length + at},${1 - time / top}`).join(" "));
    node.hidden = false;
  }

  function stop() {
    clearInterval(timer);
    timer = 0;
    times = [];
    node.hidden = true;
  }

  function follow(peer) {
    stop();
    const mine = setInterval(async () => {
      const time = roundTrip(await peer.getStats());
      // It may have stopped meanwhile.
      if (time === undefined || mine !== timer) return;
      times = [...times, time * 1000].slice(-KEPT);
      draw();
    }, EVERY_MS);
    timer = mine;
  }

  node.setAttribute("role", "img");
  node.setAttribute("aria-label", t("camera.ping"));
  return { node, follow, stop };
}

/** In seconds: that of the video, or else the one of the last check of the connection. */
function roundTrip(stats) {
  const all = [...stats.values()];
  const video = all.find(({ type, roundTripTime }) => type === "remote-inbound-rtp" && roundTripTime !== undefined);
  const pair = all.find(({ type, nominated, state }) => type === "candidate-pair" && nominated && state === "succeeded");
  return video?.roundTripTime ?? pair?.currentRoundTripTime;
}
