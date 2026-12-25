// The pages as an app of the device. A browser only allows it over HTTPS, with a certificate the device trusts.

/** Whether this is open as an app and not as a page of the browser. */
export const isApp = matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;

/** Whether the pages are kept in the device, which also means that it trusts the certificate. */
export const isKept = () => Boolean(navigator.serviceWorker?.controller);

/** Keeps the pages in the device. Answers whether the browser let it. */
export async function keep() {
  try {
    await navigator.serviceWorker.register("/worker.js", { updateViaCache: "none" });
    return true;
  } catch {
    return false;
  }
}

/** Looks for a newer version of the pages: Xhape may have been updated while this one was open. */
export async function refresh() {
  try {
    await (await navigator.serviceWorker?.getRegistration())?.update();
  } catch {
    // Without Xhape the pages that are kept go on.
  }
}

/** Opens the newer version of the pages as soon as the device has it. */
export function followVersions() {
  if (isKept()) navigator.serviceWorker.addEventListener("controllerchange", () => location.reload());
}

let awake = null;

/** Keeps the screen on while the page is seen, where the browser lets it. */
export async function stayAwake() {
  if (document.visibilityState !== "visible" || (awake && !awake.released)) return;
  try {
    awake = await navigator.wakeLock?.request("screen");
  } catch {
    // Low battery, most likely: the screen goes off as in any other page.
  }
}
