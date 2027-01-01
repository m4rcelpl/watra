import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (file) => readFileSync(new URL("../" + file, import.meta.url), "utf8");
const panel = "crates/watra-panel/web/";
const labels = new Set();
for (const file of ["web/index.html", panel + "index.html", panel + "button.html"]) {
  const page = read(file);
  assert.match(page, /id="language"/);
  // offline.js discovers versioned modules from the HTML alone.
  assert.match(page, /rel="modulepreload" href="\/language.js"/);
  for (const [, text] of page.matchAll(/data-i18n>([^<]+)</g)) labels.add(text);
  for (const [, text] of page.matchAll(/<nav[^>]*aria-label="([^"]+)"/g)) labels.add(text);
}
for (const file of ["web/app.js", "web/chart.js", "web/connection.js", panel + "connection.js", panel + "button.js"]) {
  for (const [, text] of read(file).matchAll(/translate\(("(?:[^"\\]|\\.)*")\)/g)) labels.add(JSON.parse(text));
}

let click, destination, saved;
const button = { addEventListener(_, action) { click = action; }, setAttribute() {} };
globalThis.document = { documentElement: {}, getElementById: () => button, querySelectorAll: () => [] };
globalThis.location = { href: "https://example.org/przycisk?lang=en#test", replace(url) { destination = url; } };
globalThis.localStorage = { getItem: () => saved, setItem(_, value) { saved = value; } };
const en = await import("../web/language.js");
assert.equal(en.locale, "en");
for (const text of labels) assert.notEqual(en.translate(text), text, text);
click();
assert.equal(saved, "pl");
assert.equal(destination.href, "https://example.org/przycisk#test");

location.href = destination.href;
const pl = await import("../web/language.js?polish");
assert.equal(pl.locale, "pl");
for (const text of labels) assert.equal(pl.translate(text), text);
localStorage.setItem = () => { throw new Error("storage disabled"); };
click();
assert.equal(destination.href, "https://example.org/przycisk?lang=en#test");
console.log(`Checked ${labels.size} panel translations`);
