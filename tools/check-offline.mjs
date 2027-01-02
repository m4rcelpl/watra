// Exercise the worker without a browser or a controller, including an interrupted rollback.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const panel = new URL("../crates/watra-panel/web/", import.meta.url);
const read = (file) => readFileSync(new URL(file, panel), "utf8");
const handlers = {};
const stores = new Map();
globalThis.self = { addEventListener(name, fn) { handlers[name] = fn; } };
globalThis.location = { origin: "https://example.org" };
globalThis.caches = {
  async open(name) {
    if (!stores.has(name)) stores.set(name, new Map());
    const files = stores.get(name);
    return {
      async match(path) { return files.get(path)?.clone(); },
      async put(path, response) { files.set(path, response); },
    };
  },
  async delete(name) { stores.delete(name); },
};
let version = "1111111111111111";
let broken = "";
globalThis.fetch = async (path) => {
  if (typeof path !== "string") return new Response("network");
  if (path === broken) throw Error();
  const response = (body, type) => new Response(body, { headers: { "Content-Type": type } });
  if (path === "/" || path === "/przycisk") {
    const html = read(path === "/" ? "index.html" : "button.html");
    return response(html.replace(/"(\/[\w.]+)"/g, '"$1?v=' + version + '"'), "text/html");
  }
  assert.ok(path.endsWith("?v=" + version));
  const ext = path.split("?")[0].split(".").pop();
  if (ext === "bin") return response(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0), "application/octet-stream");
  return response(version, { js: "text/javascript", css: "text/css", webmanifest: "application/manifest+json",
    png: "image/png", svg: "image/svg+xml" }[ext]);
};
await import(new URL("offline.js", panel));
const renew = (page, force = false) => new Promise((resolve) => {
  handlers.message({ data: { page, force }, ports: [{ postMessage: resolve }], waitUntil() {} });
});
const slot = async (page) => (await stores.get("watra-3").get(page).clone().json()).name;
for (const [page, file] of [["/", "panel"], ["/przycisk", "button"]]) {
  const manifest = JSON.parse(read(file + ".webmanifest"));
  assert.equal(manifest.id, page);
  assert.equal(manifest.start_url, page);
  assert.equal(await renew(page), version);
}
const button = await slot("/przycisk");
const first = await slot("/");
const boot = "/recovery.js?v=" + version;
stores.get(first).set(boot, new Response("broken"));
let navigation;
handlers.fetch({ request: { url: location.origin + "/", method: "GET", mode: "navigate" },
  respondWith(result) { navigation = result; } });
assert.equal(await (await navigation).text(), "network");
assert.equal(await renew("/"), version);
assert.notEqual(await slot("/"), first);
const good = await slot("/");
const previous = version;
version = "2222222222222222";
broken = "/protocol.bin?v=" + version;
assert.equal(await renew("/"), null);
assert.equal(await slot("/"), good);
broken = "";
assert.equal(await renew("/"), version);
version = previous;
assert.equal(await renew("/"), previous);
const rolledBack = await slot("/");
assert.equal(await renew("/", true), previous);
assert.notEqual(await slot("/"), rolledBack);
assert.equal(await slot("/przycisk"), button);
stores.get("watra-3").set("/", new Response("bad index"));
assert.equal(await renew("/"), previous);
console.log("Checked panel installation, rollback, repair and offline cache isolation");
