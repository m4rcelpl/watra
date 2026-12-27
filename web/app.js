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
  wrong_key: "Klucz jest nieprawidłowy.",
  refused: "Sterownik nie przyjmuje teraz logowania. Jeśli nie ma jeszcze PIN-u, ustaw go w hubie.",
  impostor: "To nie jest Twój sterownik. Nie podawaj tu żadnych haseł.",
  silent: "Sterownik nie odpowiada przez Bluetooth. Czy Bluetooth dla telefonów jest włączony?",
  no_tool: "Brakuje programu espflash. Zainstaluj go poleceniem: cargo install espflash.",
  no_firmware: "Brakuje zbudowanego firmware'u. Uruchom: cd firmware && cargo build --release.",
  flash_failed: "Nie udało się wgrać. Przytrzymaj BOOT, naciśnij RESET, puść BOOT i spróbuj ponownie.",
  wrong_token: "To nie jest token tunelu Cloudflare.",
  already_paired: "Sterownik jest już sparowany z innym hubem.",
};
const WIFI_FAILURE = {
  NoAccessPointFound: "nie znaleziono sieci",
  AuthenticationExpired: "złe hasło lub słaby sygnał",
  FourWayHandshakeTimeout: "złe hasło",
  HandshakeTimeout: "złe hasło",
  Timeout: "przekroczono czas",
  NoAddress: "sieć nie przydzieliła adresu",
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
  if (e.code === "wrong_pin") return e.seconds ? `Za dużo błędnych prób. Spróbuj za ${duration(e.seconds)}.` : "To nie jest właściwe hasło.";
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

/** The same rule as in the device, to say it before anything is sent. */
function checkPassword(text, what) {
  const steps = [...text].slice(1).map((c, i) => c.charCodeAt(0) - text.charCodeAt(i));
  const pattern = Math.abs(steps[0]) <= 1 && steps.every((s) => s === steps[0]);
  if (text.length < 6 || pattern) throw new Error(`${what}: co najmniej 6 znaków, bez powtórzeń i kolejnych cyfr.`);
}
function checkWifi(password) {
  if (password && password.length < 8) throw new Error("Hasło Wi-Fi ma co najmniej 8 znaków.");
}
/** A labelled input of a form. */
const field = (text, name, props = {}) => h("label", {}, text, h("input", { name, autocomplete: "off", spellcheck: false, autocapitalize: "off", ...props }));
const secret = (text, name, props = {}) => field(text, name, { type: "password", autocomplete: "new-password", maxLength: 63, ...props });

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
  const local = !connection.hub && !device.limited && !device.new && entity.name === "chip_temperature";
  const chart = new Chart(ENTITY[entity.name] ?? entity.name, (v) => `${number(v, 1)} °C`);
  const range = h("select", { ariaLabel: "Zakres historii temperatury" },
    h("option", { value: 60 }, "Ostatnia godzina"), h("option", { value: 1440 }, "24 godziny"),
    h("option", { value: 10080 }, "7 dni"));
  const note = h("p.muted.small");
  const retry = h("button", { hidden: true }, "Spróbuj ponownie");
  let version = 0;
  let previous = 0;
  async function load() {
    const mine = ++version;
    retry.hidden = true;
    chart.span = Number(range.value) * 60000;
    note.textContent = "Pobieranie historii…";
    try {
      const points = await connection.measurements(device.id, entity.id, Number(range.value), () => mine === version);
      if (mine !== version) return;
      chart.set(points.map(([t, v, restart]) => [t, v / 100, restart]));
      note.textContent = points.some((p, i) => i && p[2])
        ? "Po restarcie wcześniejsze daty są przybliżone i pomijają czas bez zasilania."
        : "Jeden pomiar na minutę. Czas według zegara przeglądarki.";
    } catch {
      if (mine !== version) return;
      retry.hidden = false;
      note.textContent = "Nie udało się pobrać historii.";
      chart.set([]);
    }
  }
  retry.addEventListener("click", load);
  range.addEventListener("change", load);
  if (local || connection.hub) load();
  return {
    root: h("section.card.live", {}, h("h2", {}, ENTITY[entity.name] ?? entity.name), value,
      ...(local ? [range, note, retry] : []), chart.root),
    update(e, now, online, d) {
      if (local && online && previous && now - previous > 90000) load();
      if (online) previous = now;
      const saving = d.entities.some((x) => x.name === "power_save" && x.value);
      chart.gap = local ? 90000 : saving ? 400_000 : 30_000;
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
  const ssid = h("input", { name: "ssid", required: true, maxLength: 32, autocomplete: "off", spellcheck: false });
  const password = h("input", { name: "password", type: "password", maxLength: 63, autocomplete: "off" });
  const save = h("button.primary", {}, "Połącz");
  const form = h("form.wifi-form", {},
    h("label", {}, "Nazwa sieci (2,4 GHz)"), ssid,
    h("label", {}, "Hasło"), password,
    h("div.row", {}, save));
  form.children[0].htmlFor = ssid.id = `ssid-${device.id}`;
  form.children[2].htmlFor = password.id = `password-${device.id}`;
  const list = networkList((name) => {
    ssid.value = name;
    password.focus();
  });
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
      checkWifi(password.value);
      await post(`${path}/wifi`, { ssid: ssid.value, password: password.value });
      form.reset();
      toast("Sterownik sprawdza połączenie. Zapisze sieć, gdy się uda.");
    });
  });
  const failed = h("p", { role: "status" });
  return {
    root: h("section.card", {}, h("h2", {}, "Sieć Wi-Fi"), status, failed, list.root, form, h("div.row", {}, scan, forget)),
    update(d) {
      const n = d.net;
      put(status, !n || n.state === 0 ? "Sieć nie jest ustawiona."
        : n.trying ? `Sprawdzam połączenie z „${n.ssid}”…`
        : n.state === 2 ? `Połączono z „${n.ssid}”, adres ${n.ip}.`
        : n.state === 3 ? `Nie można połączyć z „${n.ssid}”: ${WIFI_FAILURE[n.detail] ?? n.detail}. Próbuję dalej.`
        : `Łączenie z „${n.ssid}”…`);
      failed.hidden = !n?.failed?.ssid;
      if (!failed.hidden) put(failed, `Nie udało się połączyć z „${n.failed.ssid}”: ${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}. Nic nie zostało zmienione.`);
      // Without the hub nobody could reach a device without a network.
      forget.hidden = !connection.hub || !n || n.state === 0;
      scan.disabled = save.disabled = forget.disabled = !d.online;
      list.update(d.scan);
      if (d.scan) scan.textContent = "Szukaj ponownie";
    },
  };
}

/** The networks that a device hears. Calls `pick` with the name of the chosen one. */
function networkList(pick) {
  const root = h("div.networks", { hidden: true });
  let shown;
  return {
    root,
    update(found) {
      const key = JSON.stringify(found);
      if (key === shown) return;
      shown = key;
      root.hidden = !found;
      if (!found) return;
      root.replaceChildren(...(found.length ? found.map((ap) => {
        const b = h("button", { type: "button" }, h("span", {}, ap.ssid), h("span.muted.small", {}, `${ap.secured ? "" : "otwarta, "}${ap.rssi} dBm`));
        b.addEventListener("click", () => pick(ap.ssid));
        return b;
      }) : [h("p.muted", {}, "Nie znaleziono żadnej sieci.")]));
    },
  };
}

/** A password that the device keeps: shows whether there is one, sets and changes it. */
function passwordPart({ path, name, label, set, change, saved, off }) {
  const input = secret(label, "password", { required: true });
  const save = h("button", {});
  const remove = h("button.danger", { type: "button" }, off ?? "");
  const form = h("form.lines", {}, input, h("div.row", {}, save, remove));
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      checkPassword(form.password.value, label);
      await post(path, { [name]: form.password.value });
      form.reset();
      toast(saved);
    });
  });
  remove.addEventListener("click", () => act(remove, () => post(path, { [name]: "" })));
  return {
    root: form,
    update(on, online) {
      put(save, on ? change : set);
      remove.hidden = !off || !on;
      save.disabled = remove.disabled = !online;
    },
  };
}

/** The page that the device serves by itself, for phones without the hub. */
function panelCard(device) {
  const note = h("p");
  const link = h("div.panel-link", { hidden: true });
  const pin = passwordPart({
    path: `/api/devices/${device.id}/pin`, name: "pin", label: "PIN", set: "Ustaw PIN i włącz panel", change: "Zmień PIN",
    saved: "PIN zapisany. Inne telefony muszą zalogować się od nowa.", off: connection.hub ? "Wyłącz panel" : null,
  });
  const tunnel = tunnelPart(device);
  let shown;
  return {
    root: h("section.card", {}, h("h2", {}, connection.hub ? "Panel na telefonie" : "Dostęp do panelu"), note, link, pin.root, tunnel.root),
    update(d) {
      // Older firmware says nothing about a panel.
      this.root.hidden = d.net?.web == null;
      const on = Boolean(d.net?.web);
      put(note, on ? "Sterownik pokazuje swój panel sam, bez huba. Telefon podaje PIN tylko raz."
        : "Sterownik może sam pokazywać swój panel, bez huba. Otworzy go ten, kto zna PIN.");
      pin.update(on, d.online);
      tunnel.update(d);
      const domain = d.net?.tunnel?.domain;
      const address = domain ? `https://${domain}/` : d.net?.state === 2 ? `http://${d.net.ip}/` : null;
      link.hidden = !on || !address || !connection.hub;
      if (link.hidden || shown === address) return;
      shown = address;
      linkParts(address, d).then((parts) => link.replaceChildren(...parts));
    },
  };
}

/** Phones over Bluetooth, with a password of its own. */
function bluetoothCard(device) {
  const note = h("p");
  const part = passwordPart({
    path: `/api/devices/${device.id}/bluetooth`, name: "password", label: "Hasło Bluetooth", set: "Włącz Bluetooth", change: "Zmień hasło",
    saved: "Hasło Bluetooth zapisane.", off: "Wyłącz Bluetooth",
  });
  return {
    root: h("section.card", {}, h("h2", {}, "Bluetooth dla telefonu"), note,
      h("p.muted.small", {}, "Działa w Chrome na Androidzie i komputerze, ze strony otwartej przez HTTPS, czyli po włączeniu dostępu z internetu. Otwarta raz działa potem bez sieci. Safari na iPhonie nie obsługuje Bluetooth."), part.root),
    update(d) {
      this.root.hidden = d.net?.bluetooth == null;
      const on = Boolean(d.net?.bluetooth);
      put(note, on ? "Włączony. Telefon może sterować bez sieci Wi-Fi i bez internetu." : "Wyłączony. Możesz sterować z telefonu także wtedy, gdy nie działa sieć.");
      part.update(on, d.online);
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
  const form = h("form.lines", {},
    h("label", {}, "Domena", domain),
    h("label", {}, "Token tunelu z Cloudflare", token),
    h("p.muted.small", {}, "Token trafia tylko do sterownika. Hub go nie zapamiętuje."),
    h("div.row", {}, save));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    act(save, async () => {
      await post(path, { domain: domain.value, token: token.value });
      token.value = "";
      toast("Zapisano. Sterownik łączy się z Cloudflare.");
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

async function linkParts(address, d) {
  // Only the hub has this file.
  const { qr } = await import("./qr.js");
  return [
    picture(qr(address)),
    h("div", {},
      h("a", { href: address, target: "_blank", rel: "noreferrer" }, address),
      h("p", {}, address.startsWith("https") ? "Zeskanuj kod telefonem. Adres działa z każdego miejsca." : "Zeskanuj kod telefonem, który jest w tej samej sieci Wi-Fi."),
      h("p.muted.small", {}, `W sieci domowej działa też http://watra-${d.id}.local.`)),
  ];
}

/** A QR code needs a bright margin, also in the dark theme. */
function picture(modules) {
  const canvas = h("canvas", { role: "img", ariaLabel: "Kod QR z adresem panelu" });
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
    const reset = h("button.danger", { type: "button" }, "Ustawienia fabryczne");
    this.online = [this.identify, rename, reboot, reset];
    this.identify.addEventListener("click", () => act(this.identify, () => post(`${path}/identify`)));
    reboot.addEventListener("click", () => act(reboot, async () => {
      await post(`${path}/reboot`);
      toast("Sterownik uruchamia się ponownie.");
    }));
    rename.addEventListener("click", () => this.rename(path, rename));
    forget.addEventListener("click", async () => {
      const ok = await confirm("Usunąć sterownik z huba?", "Sterownik z ustawionym PIN-em działa dalej samodzielnie. Bez PIN-u wróci do ustawień fabrycznych. Ponowne dodanie wymaga kabla USB.", "Usuń z huba");
      if (ok) act(forget, async () => {
        const r = await post(`${path}/forget`);
        if (!r.erased) toast("Usunięto z huba. Sterownik był niedostępny, więc trzeba go wyczyścić przez USB.");
      });
    });

    reset.addEventListener("click", async () => {
      const ok = await confirm("Przywrócić ustawienia fabryczne?", "Sterownik zapomni nazwę, sieć, PIN, telefony i hub. Potem utworzy własną sieć Wi-Fi i będzie czekał na konfigurację.", "Przywróć");
      if (ok) act(reset, async () => {
        await post(`${path}/reset`);
        toast(`Sterownik uruchamia się od nowa. ${SETUP_HINT}`);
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
    // Who came with the password of Bluetooth may use the device, but not change it.
    this.whole = device.limited ? [factsCard()] : [panelCard(device), bluetoothCard(device), wifiCard(device), factsCard()];
    const settings = device.limited ? [] : [rename, reboot, reset, ...(connection.hub ? [forget] : [])];
    const pins = of(KIND.gpio, pinRow);
    this.head = h("div", {}, this.name, this.sub);
    this.root = h("div.device", {},
      h("header.device-head", {}, this.head, h("div.row", {}, this.identify, ...settings)),
      ...(device.limited ? [h("p.muted", {}, "Hasło Bluetooth pozwala tylko sterować. Ustawienia zmienia telefon zalogowany PIN-em.")] : []),
      ...(connection.hub ? [this.links.root] : []),
      h("div.pair", {}, ...of(KIND.sensor, sensorCard), ...of(KIND.light, lightCard)),
      ...of(KIND.switch, switchCard),
      ...(pins.length ? [h("section.card.live", {}, h("h2", {}, "Piny"), h("div.pins", {}, ...pins))] : []),
      h("div.pair.even", {}, ...this.whole.map((p) => p.root)));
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
    if (connection.hub) this.links.update(d, state.hub);
    for (const [id, part] of this.parts) part.update(d.entities.find((e) => e.id === id), state.now, d.online, d);
    for (const p of this.whole) p.update(d);
  }
}

const SETUP_HINT = "Połącz telefon z siecią Wi-Fi, której nazwa zaczyna się od „Watra-”, i otwórz http://192.168.4.1.";

/** Everything that a new device needs. Without `required` every part may stay empty. */
function setupFields(required) {
  const name = field("Nazwa sterownika", "name", { maxLength: 24, placeholder: "Brama" });
  const ssid = field("Sieć Wi-Fi (2,4 GHz)", "ssid", { maxLength: 32, required });
  const password = secret("Hasło sieci", "password");
  const pin = secret("PIN do panelu, co najmniej 6 znaków", "pin", { required });
  const bluetooth = secret("Hasło Bluetooth, jeśli chcesz go używać", "bluetooth");
  return {
    all: [name, ssid, password, pin, bluetooth],
    read(form) {
      const value = Object.fromEntries(["name", "ssid", "password", "pin", "bluetooth"].map((k) => [k, form[k].value]));
      checkWifi(value.password);
      if (value.pin) checkPassword(value.pin, "PIN");
      if (value.bluetooth) checkPassword(value.bluetooth, "Hasło Bluetooth");
      return value;
    },
  };
}

/** The first page of a new device, on the network that it makes itself. */
class SetupPage {
  constructor(device) {
    const path = `/api/devices/${device.id}`;
    const fields = setupFields(true);
    this.status = h("p", { role: "status" });
    this.save = h("button.primary", {}, "Sprawdź i zapisz");
    this.scan = h("button", { type: "button" }, "Szukaj sieci");
    this.list = networkList((name) => {
      this.form.ssid.value = name;
      this.form.password.focus();
    });
    const [name, ssid, ...rest] = fields.all;
    this.form = h("form.card.lines", {}, name, ssid, h("div.row", {}, this.scan), this.list.root, ...rest, h("div.row", {}, this.save));
    this.done = h("section.card.lines", { hidden: true });
    const search = () => act(this.scan, () => post(`${path}/wifi-scan`));
    this.scan.addEventListener("click", search);
    this.form.addEventListener("submit", (e) => {
      e.preventDefault();
      act(this.save, async () => {
        await post(`${path}/setup`, fields.read(this.form));
      });
    });
    this.root = h("div.device.setup", {},
      h("h1", {}, "Nowy sterownik"),
      h("p", {}, "Podaj sieć domową i ustal PIN. Sterownik zapisze wszystko dopiero wtedy, gdy uda mu się połączyć."),
      this.status, this.form, this.done);
    search();
  }

  update(d) {
    this.list.update(d.scan);
    const n = d.net;
    this.form.hidden = Boolean(n?.web);
    this.done.hidden = !n?.web;
    this.status.hidden = !n?.trying && !n?.failed?.ssid;
    if (n?.trying) put(this.status, "Sprawdzam połączenie z siecią. Sieć sterownika może na chwilę zniknąć, zostań na tej stronie.");
    else if (n?.failed?.ssid) put(this.status, `Nie udało się połączyć z „${n.failed.ssid}”: ${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}. Nic nie zostało zapisane.`);
    this.save.disabled = n?.trying || !d.online;
    if (!n?.web || this.done.childElementCount) return;
    this.done.append(
      h("h2", {}, "Gotowe, sterownik jest w sieci"),
      h("p", {}, `Połącz telefon z siecią „${n.ssid}”, otwórz ten adres i podaj PIN:`),
      h("a.big", { href: `http://${n.ip}/` }, `http://${n.ip}/`),
      h("p.muted.small", {}, `Działa też http://watra-${d.id}.local/. Zapisz adres, bo ta sieć zniknie za dwie minuty.`));
  }
}

/** The page is built again only when the device describes itself differently. */
const shape = (d) => [d.limited, ...d.entities.map((e) => `${e.id}:${e.kind}:${e.flags}`)].join();

let page = null;
let selected = null;
let foundKey = "";

function render(state) {
  if (connection.hub) renderHub(state);
  else {
    $("hub").className = "hub";
    put($("hub"), connection.overBluetooth() ? "Połączono przez Bluetooth" : "Połączono bezpośrednio");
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
        h("p", {}, "Podłącz ESP32-C6 kablem USB do tego komputera. Pojawi się tutaj, także nowe, prosto z pudełka, i stąd wgrasz na nie Watrę."),
        h("p.muted", {}, "Sterownik działa potem sam. Do huba dodasz go, jeśli chcesz.")));
    }
    return;
  }
  if (device.new) {
    if (!(page instanceof SetupPage)) {
      page = new SetupPage(device);
      $("device").replaceChildren(page.root);
    }
    return page.update(device);
  }
  if (!(page instanceof DevicePage) || page.id !== device.id || page.shape !== shape(device)) {
    page = new DevicePage(device);
    $("device").replaceChildren(page.root);
  }
  page.update(device, state);
}

function foundCard(f) {
  if (f.flashing) return h("section.found", {}, h("h2", {}, "Wgrywam oprogramowanie"), h("p.small", { role: "status" }, "Trwa to kilkanaście sekund. Nie odłączaj kabla."));
  const pair = h("button.primary", { type: "button" }, "Dodaj do huba");
  pair.addEventListener("click", () => act(pair, async () => {
    await post("/api/pair", { port: f.port });
    selected = f.id;
  }));
  const erase = h("button.danger", { type: "button" }, "Wyczyść sterownik");
  erase.addEventListener("click", async () => {
    if (await confirm("Wyczyścić sterownik?", "Straci wszystkie ustawienia i parowanie z poprzednim hubem.", "Wyczyść"))
      act(erase, () => post("/api/factory-reset", { port: f.port }));
  });
  if (!f.firmware) return h("section.found", {}, h("h2", {}, "Nowe ESP na USB"), h("p.small", {}, `Na ${f.name} nie ma jeszcze Watry.`), flashForm(f, true));
  if (f.paired) return h("section.found", {}, h("h2", {}, "Sterownik innego huba"), h("p.small", {}, `${f.id} jest sparowany gdzie indziej. Możesz go wyczyścić i użyć tutaj.`), erase);
  return h("section.found", {},
    h("h2", {}, f.new ? "Sterownik czeka na konfigurację" : "Sterownik działa samodzielnie"),
    h("p.small", {}, f.new ? `Połącz telefon z siecią Wi-Fi „Watra-${f.id}” i otwórz http://192.168.4.1. Możesz też dodać go do huba i ustawić tutaj.`
      : `${f.id} jest ustawiony i nie potrzebuje huba. Możesz go dodać, żeby widzieć go także tutaj.`),
    pair, flashForm(f, f.new));
}

/** Writes our firmware. The settings are optional: the device asks for them on its own page later. */
function flashForm(f, settings) {
  const fields = setupFields(false);
  const save = h(f.firmware ? "button" : "button.primary", {}, f.firmware ? "Wgraj oprogramowanie ponownie" : "Wgraj Watrę");
  const form = h("form.lines", {},
    ...(settings ? [h("details", {}, h("summary", {}, "Ustaw od razu sieć i PIN"), h("div.lines", {}, ...fields.all))] : []), save);
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      const value = settings ? fields.read(form) : {};
      if (value.password && !value.ssid) throw new Error("Podaj nazwę sieci.");
      const r = await post("/api/flash", { port: f.port, ...value });
      if (r.id) selected = r.id;
      toast(!r.id ? `Wgrano. ${SETUP_HINT}`
        : r.failed ? `Wgrano, ale nie udało się połączyć z siecią: ${WIFI_FAILURE[r.failed] ?? r.failed}. Sieć nie została zapisana.`
        : "Wgrano, ustawienia zapisane.");
    });
  });
  return form;
}

// Session.

let latest = null;

function showLogin() {
  $("home").hidden = true;
  $("login").hidden = false;
  put($("hub"), connection.hub ? "Wymagane logowanie" : "Podaj PIN");
  if (!connection.hub) {
    const radio = connection.overBluetooth();
    put($("key-label"), radio ? "Hasło Bluetooth" : "PIN");
    put($("login-hint"), radio ? "Hasło Bluetooth ustala się w panelu sterownika. Telefon zapamięta dostęp."
      : "PIN ustala się przy pierwszej konfiguracji. Telefon zapamięta dostęp.");
  }
}

// Only the page of a device has this button.
const radio = $("bluetooth");
if (radio && connection.canBluetooth) {
  radio.hidden = false;
  radio.addEventListener("click", () => act(radio, async () => {
    try {
      await connection.useBluetooth();
      radio.hidden = true;
    } catch (e) {
      // Closing the list of devices is no error.
      if (e.name !== "NotFoundError") throw e;
    }
  }));
}

$("login-form").addEventListener("submit", (e) => {
  e.preventDefault();
  act(e.submitter, async () => {
    await connection.login($("key").value);
    e.target.reset();
  });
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
