// Cross-origin isolation on hosts that cannot send headers (GitHub Pages;
// FATE-116, FATE-65). Import it first, before anything that needs
// SharedArrayBuffer (the threaded build, the network worker's rings):
//
//   import "./coi.js";
//
// On a host that sends COOP/COEP itself (scripts/devserve.py, a Cloudflare
// Pages `_headers` file, Caddy) the page is already isolated and this does
// nothing. Otherwise it registers coi-sw.js, which re-serves every response
// in its scope with the headers, and reloads once so the worker controls the
// page. If isolation still fails (private windows without service workers,
// an old browser), the page goes on without it: the single-threaded build
// runs, and the network worker refuses with a message saying why.
//
// `?coi=0` skips the worker, to test the fallback on a hosted build.
const KEY = "fate-coi-reload";
if (
  !self.crossOriginIsolated &&
  self.isSecureContext &&
  "serviceWorker" in navigator &&
  new URLSearchParams(location.search).get("coi") !== "0"
) {
  try {
    await navigator.serviceWorker.register(new URL("./coi-sw.js", import.meta.url));
    if (!navigator.serviceWorker.controller && !sessionStorage.getItem(KEY)) {
      // register() resolves before the worker is active; a reload then would
      // load the page uncontrolled again (FATE-116 did, so a first visit
      // often ran without isolation). `ready` waits for an active worker.
      await navigator.serviceWorker.ready;
      // One reload at most per tab session, so a browser that ignores the
      // worker's headers cannot loop.
      sessionStorage.setItem(KEY, "1");
      location.reload();
      await new Promise(() => {});
    }
  } catch (e) {
    console.warn("no cross-origin isolation:", e);
  }
}
if (self.crossOriginIsolated) sessionStorage.removeItem(KEY);
