// Keeps a copy of the page in the phone. Only a page with HTTPS may do this, so it needs the way
// through the internet once. Later the page opens from the phone at once, also without a network.
//
// A page names its files together with a version. The copy is replaced as a whole after a look at
// the device, and the next opening uses it. So nobody waits for a new version at the gate, and two
// versions never mix.

const CACHE = "watra-2";
const PAGES = ["/", "/przycisk"];
/** The first seconds belong to whoever opened the page. */
const PAUSE = 4000;

const filesOf = (html) => [...html.matchAll(/"(\/[\w.]+\?v=\w+)"/g)].map((m) => m[1]);

/** One after another, or one would throw away the files that another has just brought. */
let queue = Promise.resolve();
const renew = (page) => (queue = queue.then(() => replace(page)).catch(() => {}));

async function replace(page) {
  const answer = await fetch(page, { cache: "no-cache", signal: AbortSignal.timeout(15000) });
  if (!answer.ok || answer.redirected) return;
  const cache = await caches.open(CACHE);
  const files = filesOf(await answer.clone().text());
  // Somebody else answers, a login page of a hotel for example.
  if (!files.length) return;
  for (const f of files) if (!(await cache.match(f))) await cache.add(f);
  await cache.put(page, answer);
  // Files that no page needs any more.
  const needed = new Set(PAGES);
  for (const p of PAGES) for (const f of filesOf(await (await cache.match(p))?.text() ?? "")) needed.add(f);
  for (const r of await cache.keys()) {
    const { pathname, search } = new URL(r.url);
    if (!needed.has(pathname + search)) await cache.delete(r);
  }
}

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil((async () => {
  for (const name of await caches.keys()) if (name !== CACHE) await caches.delete(name);
  await self.clients.claim();
})()));

// A page that came from the network asks for a copy when it is done with its own work. One that came
// from the copy is looked after below.
self.addEventListener("message", (e) => {
  if (!PAGES.includes(e.data)) return;
  e.waitUntil(caches.open(CACHE).then((c) => c.match(e.data)).then((copy) => copy || renew(e.data)));
});

self.addEventListener("fetch", (e) => {
  const { origin, pathname, search } = new URL(e.request.url);
  if (e.request.method !== "GET" || origin !== location.origin) return;
  const page = e.request.mode === "navigate" && PAGES.includes(pathname);
  if (!page && !search.startsWith("?v=")) return;
  const copy = caches.open(CACHE).then((c) => c.match(page ? pathname : pathname + search));
  e.respondWith(copy.then((c) => c ?? fetch(e.request)));
  if (page) {
    e.waitUntil(copy.then(async (c) => {
      if (!c) return;
      await new Promise((done) => setTimeout(done, PAUSE));
      await renew(pathname);
    }).catch(() => {}));
  }
});
