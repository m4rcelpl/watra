// Keeps a copy of the page in the phone. Only a page with HTTPS may do this, so it needs the way
// through the internet once. Later the page opens also without any network, to use Bluetooth.

const CACHE = "watra";
const FILES = ["/", "/style.css", "/app.js", "/chart.js", "/connection.js", "/protocol.wasm", "/icon.svg"];

self.addEventListener("install", (e) => {
  self.skipWaiting();
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES)));
});
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

/** The device first, so that a new version is never hidden behind an old copy. */
async function load(request) {
  try {
    const answer = await fetch(request, { signal: AbortSignal.timeout(8000) });
    if (answer.ok) (await caches.open(CACHE)).put(request, answer.clone());
    if (answer.status < 500) return answer;
  } catch {}
  return (await caches.match(request, { ignoreSearch: true })) ?? Response.error();
}

self.addEventListener("fetch", (e) => {
  if (e.request.method === "GET" && FILES.includes(new URL(e.request.url).pathname)) e.respondWith(load(e.request));
});
