// Each page has two slots. Only publish a complete copy, even when replacing damaged files
// with the very same version. A failed transfer must leave the previous offline page usable.
const INDEX = "watra-3";
const PAGES = ["/", "/przycisk"];
const filesOf = (html) => [...html.matchAll(/"(\/[\w.]+\?v=([a-f0-9]{16}))"/g)];
let queue = Promise.resolve();

async function current(page) {
  const pointer = await (await caches.open(INDEX)).match(page);
  const slot = await pointer?.json().catch(() => null);
  return slot?.hashes && [INDEX + page + "-a", INDEX + page + "-b"].includes(slot.name) ? slot : null;
}

// A cache hit alone does not mean that the browser still has the complete file.
async function checksum(response) {
  const bytes = await response.clone().arrayBuffer();
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  return btoa(String.fromCharCode(...new Uint8Array(hash)));
}

async function verified(slot, path) {
  if (!slot?.hashes[path]) return;
  const r = await (await caches.open(slot.name)).match(path);
  if (r && await checksum(r) === slot.hashes[path]) return r;
}

async function download(path, type) {
  const r = await fetch(path, { cache: "no-store", redirect: "error", signal: AbortSignal.timeout(15000) });
  if (r.status !== 200 || !r.headers.get("Content-Type")?.startsWith(type)) throw Error();
  return r;
}

async function replace(page, force) {
  const answer = await download(page, "text/html");
  const files = filesOf(await answer.clone().text());
  const version = files[0]?.[2];
  const entry = page === "/" ? "/app.js" : "/button.js";
  if (!version || files.some((m) => m[2] !== version) ||
      ![entry, "/protocol.bin"].every((p) => files.some((m) => m[1] === p + "?v=" + version))) throw Error();

  const active = await current(page);
  const paths = [...new Set(files.map((m) => m[1]))];
  if (!force && active && (await Promise.all([page, ...paths].map((p) => verified(active, p)))).every(Boolean))
    return version;

  const prefix = INDEX + page + "-";
  const name = prefix + (active?.name === prefix + "a" ? "b" : "a");
  await caches.delete(name);
  const next = await caches.open(name);
  const hashes = { [page]: await checksum(answer) };
  for (const path of paths) {
    const ext = path.split("?")[0].split(".").pop();
    const type = { js: "text/javascript", css: "text/css", bin: "application/octet-stream",
      svg: "image/svg+xml", png: "image/png", webmanifest: "application/manifest+json" }[ext];
    if (!type) throw Error();
    const r = await download(path, type);
    if (ext === "bin" && !WebAssembly.validate(await r.clone().arrayBuffer())) throw Error();
    hashes[path] = await checksum(r);
    await next.put(path, r);
  }
  await next.put(page, answer);
  await (await caches.open(INDEX)).put(page, Response.json({ name, hashes }));
  return version;
}

self.addEventListener("install", (e) => e.waitUntil(self.skipWaiting()));
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("message", (e) => {
  const { page, force } = e.data ?? {};
  if (!PAGES.includes(page)) return;
  const reply = (version) => e.ports[0]?.postMessage(version);
  queue = queue.then(() => replace(page, force)).then(reply, () => reply(null));
  e.waitUntil(queue);
});

async function cached(request, page) {
  for (const p of page ? [page] : PAGES) {
    const slot = await current(p);
    if (!slot) continue;
    // Old firmware has no recovery script. New pages need it even when the main module fails.
    const boot = page && Object.keys(slot.hashes).find((path) => path.startsWith("/recovery.js?v="));
    if (boot && !await verified(slot, boot)) return;
    const copy = await verified(slot, request);
    if (copy) return copy;
  }
}

self.addEventListener("fetch", (e) => {
  const { origin, pathname, search } = new URL(e.request.url);
  if (e.request.method !== "GET" || origin !== location.origin) return;
  const page = e.request.mode === "navigate" && PAGES.includes(pathname) ? pathname : null;
  if (!page && !search.startsWith("?v=")) return;
  e.respondWith(cached(page || pathname + search, page).catch(() => null).then((copy) => copy ?? fetch(e.request)));
});
