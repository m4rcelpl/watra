// Watra front end. Plain modules, no build step, no libraries.
//
// The state comes whole after every change. A device describes itself with a list of
// entities, so a new kind of controller needs no change here.
//
// The hub serves this page, and so does a device alone. They differ in connection.js.

import { Chart } from "./chart.js";
import * as connection from "./connection.js";

const KIND = { sensor: 0, binary: 1, light: 2, gpio: 3, switch: 4 };
const UNIT = { celsius: 1, dbm: 2, bytes: 3, seconds: 4 };
const FLAG = { diagnostic: 1, analog: 2 };
const PIN = { off: 0, input: 1, pullUp: 2, pullDown: 3, output: 4, analog: 5 };

const ENTITY = {
  chip_temperature: "Temperatura układu",
  rgb: "Dioda RGB",
  boot_button: "Przycisk BOOT",
  wifi_rssi: "Sygnał Wi-Fi",
  heap_free: "Wolna pamięć",
  uptime: "Czas pracy",
  power_save: "Oszczędzanie energii",
};
const LINK = { usb: "USB", wifi: "Wi-Fi", ble: "Bluetooth" };
const BLUETOOTH = {
  on: "Bluetooth włączony",
  off: "Bluetooth wyłączony",
  unauthorized: "Bluetooth bez zgody systemu",
  unsupported: "Bluetooth niedostępny",
  not_built: "Bluetooth nieskonfigurowany",
  starting: "Bluetooth czeka na zgodę systemu",
};
const ERROR = {
  offline: "Sterownik jest niedostępny.",
  asleep: "Sterownik śpi. Spróbuj po wybudzeniu.",
  timeout: "Sterownik nie odpowiedział na czas.",
  bad_request: "Sterownik odrzucił te dane.",
  unsupported: "Ten sterownik tego nie potrafi.",
  wrong_key: connection.full ? "Klucz jest nieprawidłowy." : "To nie jest link do panelu.",
  wrong_token: "To nie jest token tunelu Cloudflare.",
  already_paired: "Sterownik jest już sparowany z innym hubem.",
};
const WIFI_FAILURE = {
  NoAccessPointFound: "nie znaleziono sieci",
  AuthenticationExpired: "złe hasło lub słaby sygnał",
  FourWayHandshakeTimeout: "złe hasło",
  HandshakeTimeout: "złe hasło",
  Timeout: "przekroczono czas",
};

const TUNNEL_FAILURE = {
  NoConnection: "brak połączenia z Cloudflare",
  Timeout: "Cloudflare nie odpowiada",
  Lost: "połączenie zostało przerwane",
  TlsClosed: "Cloudflare zakończył połączenie",
  Http2GoAway: "Cloudflare zakończył połączenie",
  TlsCertificate: "to nie jest serwer Cloudflare",
  TlsSignature: "to nie jest serwer Cloudflare",
};

const $ = (id) => document.getElementById(id);

/** Builds an element: `h("p.muted", { title: "x" }, "text", child)`. Text is never parsed as HTML. */
function h(spec, props = {}, ...children) {
  const [tag, ...classes] = spec.split(".");
  const e = Object.assign(document.createElement(tag), props);
  if (classes.length) e.className = classes.join(" ");
  e.append(...children);
  return e;
}
/** Changes text only when needed, so that a selection survives. */
function put(e, text) {
  if (e.textContent !== text) e.textContent = text;
}
/** Does not fight with the user over a control in use. */
function sync(control, key, value) {
  if (document.activeElement !== control && control[key] !== value) control[key] = value;
}

function toast(text) {
  const t = h("p.toast", {}, text);
  $("toasts").append(t);
  setTimeout(() => t.remove(), 5000);
}

/** The text of an error for people. */
function explain(e) {
  // A request that did not get through has no code.
  if (e instanceof TypeError || e.name === "TimeoutError") return `Brak połączenia ${connection.PEER}.`;
  return "code" in e ? ERROR[e.code] ?? "Coś poszło nie tak. Spróbuj ponownie." : e.message;
}
async function post(path, body = {}) {
  try {
    return await connection.request(path, body);
  } catch (e) {
    if (e.code === "login") showLogin();
    throw new Error(explain(e));
  }
}
/** Runs an action of a button: blocks it meanwhile and shows an error. */
async function act(button, action) {
  button.disabled = true;
  try {
    await action();
  } catch (e) {
    toast(explain(e));
  } finally {
    button.disabled = false;
  }
}

function confirm(title, text, yes) {
  const d = $("confirm");
  d.querySelector("h2").textContent = title;
  d.querySelector("p").textContent = text;
  d.querySelector("[value=yes]").textContent = yes;
  d.returnValue = "";
  d.showModal();
  return new Promise((done) => d.addEventListener("close", () => done(d.returnValue === "yes"), { once: true }));
}

const number = (v, digits = 0) => v.toLocaleString("pl", { minimumFractionDigits: digits, maximumFractionDigits: digits });

function duration(s) {
  const [d, hours, m] = [Math.floor(s / 86400), Math.floor(s / 3600) % 24, Math.floor(s / 60) % 60];
  if (d) return `${d} d ${hours} h`;
  if (hours) return `${hours} h ${m} min`;
  return m ? `${m} min` : `${s} s`;
}

function show(entity) {
  const v = entity.value;
  if (v === null) return "brak danych";
  if (entity.kind === KIND.binary) return v ? "wciśnięty" : "zwolniony";
  switch (entity.unit) {
    case UNIT.celsius: return `${number(v / 100, 1)} °C`;
    case UNIT.dbm: return `${v} dBm`;
    case UNIT.bytes: return `${number(v / 1024)} KB`;
    case UNIT.seconds: return duration(v);
    default: return number(v);
  }
}
const clock = (t) => new Date(t).toLocaleTimeString("pl", { hour: "2-digit", minute: "2-digit" });
const title = (d) => d.name || `${d.model || "Sterownik"} ${d.id}`;

/** Sends only the newest value while the user drags a slider. */
function sender(path, entity) {
  let next = null;
  let busy = false;
  return async (value) => {
    next = value;
    if (busy) return;
    busy = true;
    try {
      while (next !== null) {
        const v = next;
        next = null;
        await post(path, { entity, value: v });
      }
    } catch (e) {
      toast(e.message);
    } finally {
      busy = false;
    }
  };
}

// Parts of the device page. Each has `root` and `update(entity or device)`.

function sensorCard(device, entity) {
  const value = h("p.reading");
  const chart = new Chart(`${ENTITY[entity.name] ?? entity.name}, ostatnia godzina`, (v) => `${number(v, 1)} °C`);
  connection.measurements(device.id, entity.id)
    .then((points) => chart.set(points.map(([t, v]) => [t, v / 100])))
    .catch(() => {});
  return {
    root: h("section.card.live", {}, h("h2", {}, ENTITY[entity.name] ?? entity.name), value, chart.root),
    update(e, now, online, d) {
      const saving = d.entities.some((x) => x.name === "power_save" && x.value);
      // One report every five minutes is not a gap.
      chart.gap = saving ? 400_000 : 30_000;
      if (e.value === null) return value.replaceChildren("–");
      value.replaceChildren(number(e.value / 100, 1), h("small", {}, "°C"));
      if (online) chart.add(now, e.value / 100);
    },
  };
}

function lightCard(device, entity) {
  const send = sender(`/api/devices/${device.id}/set`, entity.id);
  const power = h("input", { type: "checkbox", role: "switch", ariaLabel: ENTITY[entity.name] ?? entity.name });
  const color = h("input", { type: "color", value: "#ff7a2f" });
  const level = h("input", { type: "range", min: 1, max: 255, value: 96 });
  const value = () => (power.checked ? level.valueAsNumber : 0) * 0x1000000 + parseInt(color.value.slice(1), 16);
  let quietUntil = 0;
  const changed = () => {
    quietUntil = Date.now() + 1500;
    send(value());
  };
  power.addEventListener("change", changed);
  for (const e of [color, level]) {
    e.addEventListener("input", () => {
      power.checked = true;
      changed();
    });
  }
  return {
    root: h("section.card.live", {},
      h("h2", {}, ENTITY[entity.name] ?? entity.name),
      h("div.light", {},
        h("div.row.between", {}, h("span.switch", {}, power), h("label.row", {}, "Kolor", color)),
        h("label", {}, "Jasność", level))),
    update(e, _, online) {
      for (const c of [power, color, level]) c.disabled = !online;
      // The echo of an older value must not move the slider back.
      if (e.value === null || Date.now() < quietUntil) return;
      const v = e.value >>> 0;
      const brightness = v >>> 24;
      power.checked = brightness > 0;
      if (brightness) {
        sync(level, "valueAsNumber", brightness);
        sync(color, "value", `#${(v & 0xffffff).toString(16).padStart(6, "0")}`);
      }
    },
  };
}

function switchCard(device, entity) {
  const control = h("input", { type: "checkbox", role: "switch", ariaLabel: ENTITY[entity.name] ?? entity.name });
  const saving = entity.name === "power_save";
  const note = h("p.small", { role: "status" });
  control.addEventListener("change", () => act(control, () =>
    post(`/api/devices/${device.id}/set`, { entity: entity.id, value: control.checked ? 1 : 0 })));
  return {
    root: h("section.card", {},
      h("div.row.between", {}, h("h2", {}, ENTITY[entity.name] ?? entity.name), h("span.switch", {}, control)),
      ...(saving ? [h("p.muted.small", {}, "Sterownik śpi i budzi się co 5 minut na kilka sekund, żeby wysłać dane. We śnie dioda i wyjścia są wyłączone, a po każdym wybudzeniu piny wracają do trybu „Wyłączony”.")] : []),
      note),
    update(e, _, online, d) {
      const waiting = saving && d.power_save !== null;
      // The hub keeps a change of this one for a sleeping device.
      const usable = online || saving;
      if (!control.disabled || !usable) control.checked = Boolean(waiting ? d.power_save : e.value);
      if (!usable) control.disabled = true;
      else if (this.usable === false) control.disabled = false;
      this.usable = usable;
      note.hidden = !waiting;
      if (waiting) put(note, `${d.power_save ? "Włączy" : "Wyłączy"} się przy najbliższym połączeniu ze sterownikiem${d.wakes ? `, około ${clock(d.wakes)}` : ""}.`);
    },
  };
}

function pinRow(device, entity) {
  const path = `/api/devices/${device.id}/set`;
  const options = [
    [PIN.off, "Wyłączony"],
    [PIN.input, "Wejście"],
    [PIN.pullUp, "Wejście, pull-up"],
    [PIN.pullDown, "Wejście, pull-down"],
    [PIN.output, "Wyjście"],
  ];
  if (entity.flags & FLAG.analog) options.push([PIN.analog, "Pomiar napięcia"]);
  const mode = h("select", { ariaLabel: `Tryb ${entity.name}` }, ...options.map(([value, text]) => h("option", { value }, text)));
  const level = h("input", { type: "checkbox", role: "switch", ariaLabel: `Stan ${entity.name}` });
  const output = h("span.switch", {}, level);
  const text = h("span");
  const set = (m, l) => post(path, { entity: entity.id, value: m | (l << 8) });
  mode.addEventListener("change", () => act(mode, () => set(Number(mode.value), 0)));
  level.addEventListener("change", () => act(level, () => set(PIN.output, level.checked ? 1 : 0)));
  return {
    root: h("div.pin", {}, h("b", {}, entity.name), mode, h("span.value", {}, output, text)),
    update(e, _, online) {
      const m = (e.value ?? 0) & 0xff;
      const l = ((e.value ?? 0) >> 8) & 0xffff;
      if (!mode.disabled || !online) sync(mode, "value", String(m));
      mode.disabled = level.disabled = !online;
      output.hidden = m !== PIN.output;
      if (m === PIN.output) sync(level, "checked", l === 1);
      put(text, m === PIN.analog ? `${number(l / 1000, 2)} V` : m === PIN.off || m === PIN.output ? "" : l ? "wysoki" : "niski");
    },
  };
}

function linksRow() {
  const parts = {};
  const root = h("div.links", { ariaLabel: "Połączenia" });
  for (const name of Object.keys(LINK)) {
    const p = { box: h("div.link"), delay: h("span"), state: h("span.small.muted") };
    p.box.append(h("b", {}, LINK[name], p.delay), h("div.wire"), p.state);
    parts[name] = p;
    root.append(p.box);
  }
  return {
    root,
    update(d, hub) {
      for (const l of d.links) {
        const p = parts[l.name];
        p.box.className = `link${l.up ? " up" : ""}${l.active ? " active" : ""}`;
        put(p.delay, l.up && l.rtt !== null ? `${l.rtt} ms` : "");
        let state = l.active ? "W użyciu" : l.up ? "W rezerwie, gotowe" : "Brak połączenia";
        if (d.wakes) state = "Uśpione";
        else if (!l.up && l.name === "wifi" && d.net?.state === 0) state = "Sieć nieustawiona";
        else if (!l.up && l.name === "ble" && hub.bluetooth !== "on") state = BLUETOOTH[hub.bluetooth] ?? state;
        put(p.state, state);
      }
    },
  };
}

function wifiCard(device) {
  const path = `/api/devices/${device.id}`;
  const status = h("p");
  const scan = h("button", { type: "button" }, "Szukaj sieci");
  const forget = h("button.danger", { type: "button" }, "Usuń sieć");
  const networks = h("div.networks", { hidden: true });
  const ssid = h("input", { name: "ssid", required: true, maxLength: 32, autocomplete: "off", spellcheck: false });
  const password = h("input", { name: "password", type: "password", maxLength: 63, autocomplete: "off" });
  const save = h("button.primary", {}, "Połącz");
  const form = h("form.wifi-form", {},
    h("label", {}, "Nazwa sieci (2,4 GHz)"), ssid,
    h("label", {}, "Hasło"), password,
    h("div.row", {}, save));
  form.children[0].htmlFor = ssid.id = `ssid-${device.id}`;
  form.children[2].htmlFor = password.id = `password-${device.id}`;
  let shown;
  scan.addEventListener("click", () => act(scan, async () => {
    await post(`${path}/wifi-scan`);
    scan.textContent = "Szukam…";
  }));
  forget.addEventListener("click", async () => {
    if (await confirm("Usunąć sieć ze sterownika?", "Sterownik straci połączenie Wi-Fi i zapomni hasło. Pozostanie USB i Bluetooth.", "Usuń sieć"))
      act(forget, () => post(`${path}/wifi-clear`));
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      if (password.value && password.value.length < 8) throw new Error("Hasło Wi-Fi ma co najmniej 8 znaków.");
      await post(`${path}/wifi`, { ssid: ssid.value, password: password.value });
      form.reset();
      toast("Zapisano. Sterownik łączy się z siecią.");
    });
  });
  return {
    root: h("section.card", {}, h("h2", {}, "Sieć Wi-Fi"), status, networks, form, h("div.row", {}, scan, forget)),
    update(d) {
      const n = d.net;
      put(status, !n || n.state === 0 ? "Sieć nie jest ustawiona."
        : n.state === 2 ? `Połączono z „${n.ssid}”, adres ${n.ip}.`
        : n.state === 3 ? `Nie można połączyć z „${n.ssid}”: ${WIFI_FAILURE[n.detail] ?? n.detail}. Próbuję dalej.`
        : `Łączenie z „${n.ssid}”…`);
      forget.hidden = !n || n.state === 0;
      scan.disabled = save.disabled = forget.disabled = !d.online;
      const key = JSON.stringify(d.scan);
      if (key === shown) return;
      shown = key;
      networks.hidden = !d.scan;
      if (!d.scan) return;
      scan.textContent = "Szukaj ponownie";
      networks.replaceChildren(...(d.scan.length ? d.scan.map((ap) => {
        const b = h("button", { type: "button" }, h("span", {}, ap.ssid), h("span.muted.small", {}, `${ap.secured ? "" : "otwarta, "}${ap.rssi} dBm`));
        b.addEventListener("click", () => {
          ssid.value = ap.ssid;
          password.focus();
        });
        return b;
      }) : [h("p.muted", {}, "Nie znaleziono żadnej sieci.")]));
    },
  };
}

/** Access to the page that the device serves by itself, for phones without the hub. */
function panelCard(device) {
  const path = `/api/devices/${device.id}/web`;
  const note = h("p");
  const make = h("button", { type: "button" });
  const off = h("button.danger", { type: "button" }, "Wyłącz panel");
  const link = h("div.panel-link", { hidden: true });
  const tunnel = tunnelPart(device);
  const root = h("section.card", {}, h("h2", {}, "Panel na telefonie"), note, link, h("div.row.actions", {}, make, off), tunnel.root);
  let on = false;
  make.addEventListener("click", async () => {
    if (on && !(await confirm("Utworzyć nowy link?", "Poprzedni przestanie działać na wszystkich urządzeniach.", "Utwórz nowy link"))) return;
    act(make, async () => {
      const r = await post(path, { on: true });
      link.replaceChildren(...(await linkParts(r)));
      link.hidden = false;
    });
  });
  off.addEventListener("click", () => act(off, async () => {
    await post(path, { on: false });
    link.hidden = true;
    link.replaceChildren();
  }));
  return {
    root,
    update(d) {
      // Older firmware says nothing about a panel.
      root.hidden = d.net?.web == null;
      on = Boolean(d.net?.web);
      put(note, on ? "Sterownik udostępnia swój panel w sieci domowej. Działa bez huba."
        : "Sterownik może sam pokazywać swój panel w sieci domowej, bez huba. Otworzy go tylko ten, kto ma link.");
      put(make, on ? "Utwórz nowy link" : "Włącz i utwórz link");
      off.hidden = !on;
      make.disabled = off.disabled = !d.online;
      tunnel.update(d);
    },
  };
}

/** The same panel from the internet, through Cloudflare Tunnel. */
function tunnelPart(device) {
  const path = `/api/devices/${device.id}/tunnel`;
  const note = h("p");
  const domain = h("input", { name: "domain", required: true, maxLength: 100, placeholder: "brama.example.com", autocapitalize: "off", spellcheck: false });
  const token = h("input", { name: "token", type: "password", required: true, autocomplete: "off" });
  const save = h("button", {}, "Włącz dostęp z internetu");
  const off = h("button.danger", { type: "button" }, "Wyłącz dostęp z internetu");
  const form = h("form.tunnel-form", {},
    h("label", {}, "Domena", domain),
    h("label", {}, "Token tunelu z Cloudflare", token),
    h("p.muted.small", {}, "Token trafia tylko do sterownika. Hub go nie zapamiętuje."),
    h("div.row", {}, save));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    act(save, async () => {
      await post(path, { domain: domain.value, token: token.value });
      token.value = "";
      toast("Zapisano. Utwórz nowy link, żeby otworzyć panel z internetu.");
    });
  });
  off.addEventListener("click", () => act(off, () => post(path, { domain: "", token: "" })));
  const root = h("div.tunnel", {}, h("h3", {}, "Dostęp z internetu"), note, form, off);
  return {
    root,
    update(d) {
      const t = d.net?.tunnel;
      // Without the panel there is nothing to show to the internet.
      root.hidden = !t || !d.net.web;
      if (root.hidden) return;
      const failure = TUNNEL_FAILURE[t.detail] ?? t.detail;
      put(note, !t.domain ? "Sterownik może sam połączyć się z Cloudflare i pokazać ten panel pod Twoją domeną. Cloudflare nie widzi poleceń ani stanu, ale podaje stronę, więc musisz mu ufać."
        : t.state === 2 ? `Panel jest dostępny pod adresem https://${t.domain}`
        : failure ? `Nie można połączyć z Cloudflare: ${failure}. Próbuję dalej.`
        : "Łączenie z Cloudflare…");
      form.hidden = Boolean(t.domain);
      off.hidden = !t.domain;
      save.disabled = off.disabled = !d.online;
    },
  };
}

async function linkParts({ name, ip, domain, key }) {
  // Only the hub has this file.
  const { qr } = await import("./qr.js");
  const local = `http://${name}/#${key}`;
  const everywhere = domain && `https://${domain}/#${key}`;
  // A very long domain does not fit into the code.
  const best = everywhere?.length <= 134 ? everywhere : local;
  const copy = (text, label) => {
    const b = h("button", { type: "button" }, label);
    b.addEventListener("click", () => act(b, async () => {
      await navigator.clipboard.writeText(text);
      toast("Skopiowano link.");
    }));
    return b;
  };
  return [
    picture(qr(best)),
    h("div", {},
      h("p", {}, best === local ? "Zeskanuj kod telefonem, który jest w tej samej sieci Wi-Fi." : "Zeskanuj kod telefonem. Link działa z każdego miejsca."),
      h("p.muted.small", {}, "Link jest kluczem do sterownika. Hub go nie zapamiętuje, więc zniknie po odświeżeniu strony."),
      h("div.row", {},
        ...(everywhere ? [copy(everywhere, "Kopiuj link internetowy")] : []),
        copy(local, everywhere ? "Kopiuj link domowy" : "Kopiuj link"),
        ...(ip ? [copy(`http://${ip}/#${key}`, "Kopiuj link z adresem IP")] : [])),
      h("p.muted.small", {}, `Adres w sieci domowej: ${name}. Gdy telefon go nie znajduje, użyj linku z adresem IP.`)),
  ];
}

/** A QR code needs a bright margin, also in the dark theme. */
function picture(modules) {
  const canvas = h("canvas", { role: "img", ariaLabel: "Kod QR z linkiem do panelu" });
  canvas.width = canvas.height = modules.length + 8;
  const c = canvas.getContext("2d");
  c.fillStyle = "#fff";
  c.fillRect(0, 0, canvas.width, canvas.height);
  c.fillStyle = "#000";
  modules.forEach((row, y) => row.forEach((dark, x) => dark && c.fillRect(x + 4, y + 4, 1, 1)));
  return canvas;
}

function factsCard() {
  const list = h("dl.facts");
  const rows = new Map();
  const fact = (name, value) => {
    if (!rows.has(name)) {
      const dd = h("dd");
      rows.set(name, dd);
      list.append(h("dt", {}, name), dd);
    }
    put(rows.get(name), value);
  };
  return {
    root: h("section.card", {}, h("h2", {}, "O sterowniku"), list),
    update(d) {
      for (const e of d.entities) {
        if (e.kind === KIND.binary || e.flags & FLAG.diagnostic) fact(ENTITY[e.name] ?? e.name, show(e));
      }
      fact("Firmware", d.firmware || "brak danych");
      fact("Adres MAC", d.mac || "brak danych");
      fact("Identyfikator", d.id);
    },
  };
}

class DevicePage {
  constructor(device) {
    this.id = device.id;
    this.shape = shape(device);
    const path = `/api/devices/${device.id}`;
    this.name = h("h1");
    this.sub = h("p.muted");
    this.identify = h("button", { type: "button" }, "Mignij diodą");
    const rename = h("button", { type: "button" }, "Zmień nazwę");
    const reboot = h("button", { type: "button" }, "Uruchom ponownie");
    const forget = h("button.danger", { type: "button" }, "Usuń");
    this.online = [this.identify, rename, reboot];
    this.identify.addEventListener("click", () => act(this.identify, () => post(`${path}/identify`)));
    reboot.addEventListener("click", () => act(reboot, async () => {
      await post(`${path}/reboot`);
      toast("Sterownik uruchamia się ponownie.");
    }));
    rename.addEventListener("click", () => this.rename(path, rename));
    forget.addEventListener("click", async () => {
      const ok = await confirm("Usunąć sterownik?", "Hub zapomni jego klucze, a sterownik wróci do ustawień początkowych. Ponowne parowanie wymaga kabla USB.", "Usuń sterownik");
      if (ok) act(forget, async () => {
        const r = await post(`${path}/forget`);
        if (!r.erased) toast("Usunięto z huba. Sterownik był niedostępny, więc trzeba go wyczyścić przez USB.");
      });
    });

    this.parts = [];
    const visible = device.entities.filter((e) => !(e.flags & FLAG.diagnostic));
    const of = (kind, make) => visible.filter((e) => e.kind === kind).map((e) => {
      const p = make(device, e);
      this.parts.push([e.id, p]);
      return p.root;
    });
    this.links = linksRow();
    this.whole = connection.full ? [panelCard(device), wifiCard(device), factsCard()] : [factsCard()];
    const pins = of(KIND.gpio, pinRow);
    this.head = h("div", {}, this.name, this.sub);
    this.root = h("div.device", {},
      h("header.device-head", {}, this.head, h("div.row", {}, this.identify, ...(connection.full ? [rename, reboot, forget] : []))),
      ...(connection.full ? [this.links.root] : []),
      h("div.pair", {}, ...of(KIND.sensor, sensorCard), ...of(KIND.light, lightCard)),
      ...of(KIND.switch, switchCard),
      ...(pins.length ? [h("section.card.live", {}, h("h2", {}, "Piny"), h("div.pins", {}, ...pins))] : []),
      ...(connection.full ? [this.whole[0].root] : []),
      h("div.pair", {}, ...this.whole.slice(connection.full ? 1 : 0).map((p) => p.root)));
  }

  rename(path, button) {
    const input = h("input", { value: this.name.textContent, maxLength: 24, ariaLabel: "Nazwa sterownika" });
    const save = h("button.primary", {}, "Zapisz");
    const cancel = h("button", { type: "button" }, "Anuluj");
    const form = h("form.row", {}, input, save, cancel);
    const close = () => {
      form.replaceWith(this.name);
      button.disabled = false;
      button.focus();
    };
    this.name.replaceWith(form);
    button.disabled = true;
    input.select();
    cancel.addEventListener("click", close);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      act(save, async () => {
        await post(`${path}/name`, { name: input.value });
        close();
      });
    });
  }

  update(d, state) {
    put(this.name, title(d));
    const seen = d.seen ? `Ostatnio widziany ${new Date(d.seen).toLocaleString("pl")}` : "Jeszcze niewidziany";
    put(this.sub, d.online ? `${d.model}, połączony` : d.wakes ? `Śpi, obudzi się około ${clock(d.wakes)}. ${seen}` : `Niedostępny. ${seen}`);
    this.root.classList.toggle("offline", !d.online && !d.wakes);
    if (this.wasOnline !== d.online) for (const b of this.online) b.disabled = !d.online;
    this.wasOnline = d.online;
    if (connection.full) this.links.update(d, state.hub);
    for (const [id, part] of this.parts) part.update(d.entities.find((e) => e.id === id), state.now, d.online, d);
    for (const p of this.whole) p.update(d);
  }
}

/** The page is built again only when the device describes itself differently. */
const shape = (d) => d.entities.map((e) => `${e.id}:${e.kind}:${e.flags}`).join();

let page = null;
let selected = null;
let foundKey = "";

function render(state) {
  if (connection.full) renderHub(state);
  else {
    $("hub").className = "hub";
    put($("hub"), "Połączono bezpośrednio");
    selected = state.devices[0].id;
  }
  renderDevice(state);
}

function renderHub({ hub, devices, found }) {
  const online = devices.filter((d) => d.online).length;
  $("hub").className = "hub";
  const asleep = devices.filter((d) => d.wakes).length;
  put($("hub"), `${online} z ${devices.length} online${asleep ? `, ${asleep} śpi` : ""} · ${BLUETOOTH[hub.bluetooth] ?? "Bluetooth zatrzymany"}`);

  const key = JSON.stringify(found);
  if (key !== foundKey) {
    foundKey = key;
    $("found").replaceChildren(...found.map(foundCard));
  }

  if (!devices.some((d) => d.id === selected)) selected = devices[0]?.id ?? null;
  const list = $("list");
  while (list.children.length > devices.length) list.lastChild.remove();
  devices.forEach((d, i) => {
    let item = list.children[i];
    if (!item) {
      const b = h("button.pick", { type: "button" }, h("span.name"), h("span"), h("span.sub.muted.small"));
      b.addEventListener("click", () => {
        selected = b.dataset.id;
        render(latest);
      });
      item = h("li", {}, b);
      list.append(item);
    }
    const b = item.firstChild;
    b.dataset.id = d.id;
    b.ariaCurrent = d.id === selected;
    const t = d.entities.find((e) => e.unit === UNIT.celsius);
    put(b.children[0], title(d));
    put(b.children[1], (d.online || d.wakes) && t ? show(t) : "");
    const up = d.links.filter((l) => l.up).map((l) => LINK[l.name]);
    put(b.children[2], up.length ? up.join(" + ") : d.wakes ? `śpi do około ${clock(d.wakes)}` : "niedostępny");
  });

}

function renderDevice(state) {
  const device = state.devices.find((d) => d.id === selected);
  if (!device) {
    if (page !== "empty") {
      page = "empty";
      $("device").replaceChildren(h("div.empty", {},
        h("h1", {}, "Podłącz pierwszy sterownik"),
        h("p", {}, "Podłącz ESP32-C6 z firmwarem Watra kablem USB do tego komputera. Pojawi się tutaj i poprosi o sparowanie."),
        h("p.muted", {}, "Parowanie działa tylko przez kabel. Potem sterownik może pracować przez Wi-Fi i Bluetooth.")));
    }
    return;
  }
  if (!(page instanceof DevicePage) || page.id !== device.id || page.shape !== shape(device)) {
    page = new DevicePage(device);
    $("device").replaceChildren(page.root);
  }
  page.update(device, state);
}

function foundCard(f) {
  if (!f.paired) {
    const b = h("button.primary", { type: "button" }, "Sparuj");
    b.addEventListener("click", () => act(b, async () => {
      await post("/api/pair", { port: f.port });
      selected = f.id;
    }));
    return h("section.found", {}, h("h2", {}, "Nowy sterownik na USB"), h("p.small", {}, `Identyfikator ${f.id}`), b);
  }
  const b = h("button.danger", { type: "button" }, "Wyczyść sterownik");
  b.addEventListener("click", async () => {
    if (await confirm("Wyczyścić sterownik?", "Straci nazwę, sieć Wi-Fi i parowanie z poprzednim hubem.", "Wyczyść"))
      act(b, () => post("/api/factory-reset", { port: f.port }));
  });
  return h("section.found", {}, h("h2", {}, "Sterownik innego huba"), h("p.small", {}, `${f.id} jest sparowany gdzie indziej. Możesz go wyczyścić i sparować tutaj.`), b);
}

// Session.

let latest = null;

function showLogin() {
  $("home").hidden = true;
  $("login").hidden = false;
  put($("hub"), connection.full ? "Wymagane logowanie" : "Brak dostępu");
}

$("login-form").addEventListener("submit", (e) => {
  e.preventDefault();
  act(e.submitter, () => connection.login($("key").value));
});

connection.connect({
  state(state) {
    latest = state;
    $("login").hidden = true;
    $("home").hidden = false;
    render(state);
  },
  lost() {
    $("hub").className = "hub bad";
    put($("hub"), `Brak połączenia ${connection.PEER}`);
  },
  locked(e) {
    showLogin();
    if (e) toast(explain(e));
  },
});
