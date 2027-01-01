// One line over the selected interval, with a crosshair and a table of the same data.

import { locale, translate } from "./language.js";

const NS = "http://www.w3.org/2000/svg";
const HEIGHT = 160;
const PAD = { top: 10, right: 12, bottom: 22, left: 40 };
const HOUR = 3600_000;

function svg(name, attributes = {}, text) {
  const e = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
}

const clock = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
const exact = new Intl.DateTimeFormat(locale, { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });

export class Chart {
  /** `format` turns a value into text with its unit. */
  constructor(label, format) {
    this.format = format;
    this.points = [];
    this.span = HOUR;
    this.at = null;
    /** A longer pause between points breaks the line. */
    this.gap = 30_000;
    this.root = document.createElement("div");
    this.root.className = "chart";
    this.svg = svg("svg", { role: "img", "aria-label": label, tabindex: 0 });
    this.tip = document.createElement("div");
    this.tip.className = "tip";
    this.tip.hidden = true;
    this.table = document.createElement("table");
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    summary.textContent = translate("Dane w tabeli");
    this.more = document.createElement("button");
    this.more.textContent = translate("Pokaż starsze pomiary");
    this.more.hidden = true;
    details.append(summary, this.table, this.more);
    details.addEventListener("toggle", () => this.fillTable(details.open));
    this.root.append(this.svg, this.tip, details);

    this.svg.addEventListener("pointermove", (e) => this.hover(e.clientX - this.svg.getBoundingClientRect().left));
    this.svg.addEventListener("pointerleave", () => this.select(null));
    this.svg.addEventListener("blur", () => this.select(null));
    this.svg.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
      if (!step || !this.points.length) return;
      e.preventDefault();
      const last = this.points.length - 1;
      this.select(Math.min(last, Math.max(0, (this.at ?? last) + step)));
    });
    new ResizeObserver(() => this.draw()).observe(this.svg);
  }

  set(points) {
    this.select(null);
    this.points = points;
    this.fillTable(this.table.parentElement.open);
    this.draw();
  }

  add(time, value) {
    const last = this.points.at(-1);
    if (last && time - last[0] < (this.span > HOUR ? 60000 : 5000)) return;
    this.points.push([time, value]);
    while (time - this.points[0][0] > this.span) this.points.shift();
    this.draw();
  }

  draw() {
    const width = this.svg.clientWidth;
    this.svg.replaceChildren();
    if (!width) return;
    if (this.points.length < 2) {
      this.svg.append(svg("text", { x: PAD.left, y: HEIGHT / 2 }, translate("Wykres pojawi się po kilku pomiarach.")));
      return;
    }
    const values = this.points.map((p) => p[1]);
    // At least four units high, so that noise does not look like a storm.
    let [low, high] = [Math.min(...values), Math.max(...values)];
    const spare = Math.max(0, 4 - (high - low)) / 2;
    // About four lines for any range. A device may send numbers of any size, and a line for every hundred
    // would stop the page.
    const need = (high - low + 2 * spare) / 3;
    const ten = 10 ** Math.max(0, Math.floor(Math.log10(need)));
    const step = ten * [1, 2, 5, 10].find((s) => s * ten >= need);
    low = Math.floor((low - spare) / step) * step;
    high = Math.ceil((high + spare) / step) * step;

    const end = this.points.at(-1)[0];
    const start = Math.min(this.points[0][0], end - 10 * 60_000);
    const x = (t) => PAD.left + ((t - start) / (end - start)) * (width - PAD.left - PAD.right);
    const y = (v) => PAD.top + ((high - v) / (high - low)) * (HEIGHT - PAD.top - PAD.bottom);
    this.scale = { x, y };

    for (let v = low; v <= high; v += step) {
      this.svg.append(
        svg("line", { class: "grid", x1: PAD.left, x2: width - PAD.right, y1: y(v), y2: y(v) }),
        svg("text", { x: PAD.left - 8, y: y(v) + 4, "text-anchor": "end" }, v),
      );
    }
    const axis = this.span > HOUR ? exact : clock;
    this.svg.append(
      svg("text", { x: PAD.left, y: HEIGHT - 4 }, axis.format(start)),
      svg("text", { x: width - PAD.right, y: HEIGHT - 4, "text-anchor": "end" }, axis.format(end)),
    );
    // A gap in the data stays a gap in the line.
    let path = "";
    this.points.forEach(([t, v], i) => {
      const gap = i === 0 || this.points[i][2] || t - this.points[i - 1][0] > this.gap;
      path += `${gap ? "M" : "L"}${x(t).toFixed(1)} ${y(v).toFixed(1)}`;
    });
    const [t, v] = this.points.at(-1);
    this.svg.append(svg("path", { class: "line", d: path }), svg("circle", { class: "dot", cx: x(t), cy: y(v), r: 5 }));
    this.cursor = svg("g");
    this.svg.append(this.cursor);
    if (this.at !== null) this.select(this.at);
  }

  hover(px) {
    if (this.points.length < 2) return;
    let best = 0;
    this.points.forEach((p, i) => {
      if (Math.abs(this.scale.x(p[0]) - px) < Math.abs(this.scale.x(this.points[best][0]) - px)) best = i;
    });
    this.select(best);
  }

  select(i) {
    this.at = i;
    this.cursor?.replaceChildren();
    const point = this.points[i];
    this.tip.hidden = !point;
    if (!point || !this.scale) return;
    const [px, py] = [this.scale.x(point[0]), this.scale.y(point[1])];
    this.cursor.append(
      svg("line", { class: "cross", x1: px, x2: px, y1: PAD.top, y2: HEIGHT - PAD.bottom }),
      svg("circle", { class: "dot", cx: px, cy: py, r: 5 }),
    );
    const value = document.createElement("b");
    value.textContent = this.format(point[1]);
    this.tip.replaceChildren(value, ` ${exact.format(point[0])}`);
    this.tip.style.left = `${Math.min(Math.max(px, 70), this.svg.clientWidth - 70)}px`;
  }

  /** Keep the table bounded for long intervals. */
  fillTable(open) {
    this.table.replaceChildren();
    this.more.onclick = null;
    this.more.hidden = true;
    if (!open) return;
    const row = this.table.createTHead().insertRow();
    for (const name of [translate("Data i godzina"), translate("Wartość")]) row.append(Object.assign(document.createElement("th"), { textContent: name }));
    const body = this.table.createTBody();
    const points = this.points.toReversed();
    let i = 0;
    this.more.onclick = () => {
      const stop = Math.min(points.length, i + 180);
      while (i < stop) {
        const [t, v] = points[i++];
        const r = body.insertRow();
        r.insertCell().textContent = exact.format(t);
        r.insertCell().textContent = this.format(v);
      }
      this.more.hidden = i === points.length;
    };
    this.more.onclick();
  }
}
