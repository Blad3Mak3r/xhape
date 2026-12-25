// The zoom, the focus and the light of a camera, as far as the browser lets a page move them. Safari moves no focus; Chrome
// on Android moves all three.

const between = (value, { min, max }) => Math.min(max, Math.max(min, value));

/** The lens of `track`, a camera that looks where `facing` says. What a page cannot move is null. */
export function lensOf(track, facing) {
  const can = track.getCapabilities?.() ?? {};
  const now = track.getSettings();
  let wanted = {};
  let busy = false;

  /** Asks the camera for `change`. It takes a while, so what comes meanwhile is asked for together, the last of each. */
  async function ask(change) {
    Object.assign(wanted, change);
    if (busy) return;
    busy = true;
    while (Object.keys(wanted).length > 0) {
      const set = wanted;
      wanted = {};
      // One it does not take leaves the camera as it was.
      await track.applyConstraints({ advanced: [set] }).catch(() => {});
    }
    busy = false;
  }

  const light = can.torch ? (on) => ask({ torch: on }) : null;
  return { zoom: zoomOf(can, now, ask), focus: focusOf(can, now, ask, facing), light };
}

function zoomOf({ zoom: range }, now, ask) {
  if (!(range?.max > range?.min)) return null;
  // A phone counts in times, a webcam often in hundredths.
  const unit = range.min >= 10 ? range.min : 1;
  const zoom = {
    /** How many times larger than the normal picture. */
    times: (now.zoom ?? range.min) / unit,
    /** The ones that have a key, as many as fit under a thumb. */
    stops: [range.min / unit, 1, 2, 4, 8]
      .filter((stop, at, all) => stop > 0 && all.indexOf(stop) === at && stop * unit === between(stop * unit, range))
      .sort((a, b) => a - b),
    to(times) {
      zoom.times = between(times * unit, range) / unit;
      ask({ zoom: zoom.times * unit });
    },
  };
  return zoom;
}

function focusOf({ focusMode: modes = [], focusDistance: range }, now, ask, facing) {
  const has = (mode) => modes.includes(mode);
  // Lenses move evenly with one over the distance. Only a phone gives metres; what a webcam counts starts at 0.
  const turned = range?.min > 0;
  const turn = (value) => (turned ? 1 / value : value);
  const near = turned ? turn(range.min) : range?.max;
  // One that reaches infinity says a number too large to mean anything.
  const far = turned ? (range.max > 1000 ? 0.001 : turn(range.max)) : range?.min;
  const byHand = has("manual") && near !== far && range !== undefined;
  // Every camera of Chrome says that it knows the points; only those of Android take them.
  const byPoint =
    has("continuous") && navigator.mediaDevices.getSupportedConstraints().pointsOfInterest && /Android/.test(navigator.userAgent);
  if (!byHand && !byPoint) return null;
  const focus = {
    byPoint,
    byHand,
    /** From 0, the nearest it can see, to 1, the farthest. */
    part: byHand && now.focusDistance > 0 ? between((turn(now.focusDistance) - near) / (far - near), { min: 0, max: 1 }) : 0.5,
    auto: () => ask({ focusMode: "continuous", pointsOfInterest: [{ x: 0.5, y: 0.5 }] }),
    /** Focuses on what is at `x` and `y` of the picture, 0 to 1 from its top left corner as Xhape gets it. */
    at: (x, y) => ask({ focusMode: "continuous", pointsOfInterest: [onSensor(x, y, facing)] }),
    to(part) {
      focus.part = part;
      ask({ focusMode: "manual", focusDistance: turn(near + (far - near) * part) });
    },
  };
  return focus;
}

/** Chrome on Android takes the points on the sensor, which lies on its side in a phone, and not on the picture it gives. */
function onSensor(x, y, facing) {
  const angle = screen.orientation?.angle ?? 0;
  const lying = innerWidth > innerHeight;
  // A tablet is made to be held on its side, as its sensor is.
  const tablet = (angle % 180 === 0) === lying;
  const mounted = tablet ? 0 : facing === "user" ? 270 : 90;
  const turned = (mounted + (facing === "user" ? angle : 360 - angle)) % 360;
  if (turned === 90) return { x: y, y: 1 - x };
  if (turned === 180) return { x: 1 - x, y: 1 - y };
  if (turned === 270) return { x: 1 - y, y: x };
  return { x, y };
}
