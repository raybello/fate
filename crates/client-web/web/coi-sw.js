// Cross-origin isolation for static hosts that cannot send headers
// (GitHub Pages; FATE-116). The page registers this worker; it re-serves
// every same-scope response with the headers that make the page
// cross-origin isolated (spec 06a §8), which SharedArrayBuffer and wasm
// threads need:
//
//   Cross-Origin-Opener-Policy: same-origin
//   Cross-Origin-Embedder-Policy: require-corp
//   Cross-Origin-Resource-Policy: same-origin
//
// The headers only apply once the worker controls the page, so index.html
// reloads once after the first registration.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (e) => {
  const req = e.request;
  // A Chrome quirk: these requests throw if fetched from a worker.
  if (req.cache === "only-if-cached" && req.mode !== "same-origin") return;
  e.respondWith(
    fetch(req).then((res) => {
      if (res.status === 0) return res; // opaque: leave it alone
      const headers = new Headers(res.headers);
      headers.set("Cross-Origin-Opener-Policy", "same-origin");
      headers.set("Cross-Origin-Embedder-Policy", "require-corp");
      headers.set("Cross-Origin-Resource-Policy", "same-origin");
      return new Response(res.body, {
        status: res.status,
        statusText: res.statusText,
        headers,
      });
    })
  );
});
