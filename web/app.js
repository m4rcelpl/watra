// Watra front end. Plain modules, no build step, no libraries.
//
// The state comes whole after every change. A device describes itself with a list of
// entities, so a new kind of controller needs no change here.
//
// The hub serves this page, and so does a device alone. They differ in connection.js.

import { english, locale, translate } from "./language.js";
import { Chart } from "./chart.js";
import * as connection from "./connection.js";

const KIND = { sensor: 0, binary: 1, light: 2, gpio: 3, switch: 4, button: 5 };
const UNIT = { celsius: 1, dbm: 2, bytes: 3, seconds: 4 };
const FLAG = { diagnostic: 1, analog: 2, start: 4, used: 8 };
const PIN = { off: 0, input: 1, pullUp: 2, pullDown: 3, output: 4, analog: 5 };
/** What presses a button. A switch takes 0 and 1. */
const PRESS = 2;
/** The same number on every board. The owner may give this name to a control too. */
const POWER_SAVE = 7;
/** Every control has a number from here on. */
const CONTROLS = 200;

const ENTITY = {
  chip_temperature: translate("Temperatura układu"),
  rgb: translate("Dioda RGB"),
  led: translate("Dioda na płytce"),
  boot_button: translate("Przycisk BOOT"),
  wifi_rssi: translate("Sygnał Wi-Fi"),
  heap_free: translate("Wolna pamięć"),
  uptime: translate("Czas pracy"),
  power_save: translate("Oszczędzanie energii"),
};
const LINK = { usb: "USB", wifi: "Wi-Fi", ble: "Bluetooth" };
const BLUETOOTH = {
  on: translate("Bluetooth włączony"),
  off: translate("Bluetooth wyłączony"),
  unauthorized: translate("Bluetooth bez zgody systemu"),
  unsupported: translate("Bluetooth niedostępny"),
  not_built: translate("Bluetooth nieskonfigurowany"),
  starting: translate("Bluetooth czeka na zgodę systemu"),
};
const ERROR = {
  offline: translate("Sterownik jest niedostępny."),
  asleep: translate("Sterownik śpi. Spróbuj po wybudzeniu."),
  timeout: translate("Sterownik nie odpowiedział na czas."),
  bad_request: translate("Sterownik odrzucił te dane."),
  unsupported: translate("Ten sterownik tego nie potrafi."),
  wrong_key: translate("Klucz jest nieprawidłowy."),
  refused: translate("Sterownik nie przyjmuje teraz logowania. Jeśli nie ma jeszcze PIN-u, ustaw go w hubie."),
  impostor: translate("To nie jest Twój sterownik. Nie podawaj tu żadnych haseł."),
  silent: translate("Sterownik nie odpowiada przez Bluetooth. Czy Bluetooth dla telefonów jest włączony?"),
  late: (english ? `No connection to the ${connection.PEER}.` : `Brak połączenia ${connection.PEER}.`),
  module: translate("Nie udało się wczytać modułu komunikacji."),
  unreachable: translate("Cloudflare nie ma teraz połączenia ze sterownikiem."),
  unsure: translate("Brak potwierdzenia. Mogło zadziałać, więc sprawdź, zanim spróbujesz znowu."),
  expired: translate("Nie wysłano, więc nic się nie stało. Spróbuj ponownie."),
  stale: translate("Nie wykonano: połączenie było zbyt wolne. Spróbuj ponownie."),
  failed: translate("Sterownik nie mógł tego wykonać ani zapisać. Nic się nie zmieniło, spróbuj ponownie."),
  no_tool: translate("Brakuje programu espflash. Zainstaluj go poleceniem: cargo install espflash."),
  no_firmware: translate("Brakuje plików instalatora. Uruchom tools/build-installer.sh na komputerze z hubem."),
  probe_failed: translate("Nie udało się rozpoznać układu. Odłącz i podłącz płytkę ponownie, trzymając przycisk BOOT."),
  wrong_chip: translate("Watra wymaga ESP32-C6 z co najmniej 4 MB pamięci flash."),
  boot_failed: translate("Oprogramowanie wgrane, ale Watra nie odpowiedziała. Podłącz płytkę ponownie i sprawdź stan w panelu."),
  flash_failed: translate("Nie udało się wgrać. Przytrzymaj BOOT, naciśnij RESET, puść BOOT i spróbuj ponownie."),
  wrong_token: translate("To nie jest token tunelu Cloudflare."),
  already_paired: translate("Sterownik jest już sparowany z innym hubem."),
  not_signed: translate("To nie jest wydanie podpisane Twoim kluczem, albo plik jest uszkodzony."),
  other_model: translate("To wydanie jest dla innego sterownika."),
  old_release: translate("To wydanie nie jest nowsze od tego, które działa."),
  too_big: translate("To wydanie nie mieści się w pamięci sterownika."),
  busy: translate("Sterownik jest teraz zajęty. Spróbuj za chwilę."),
  on_trial: translate("Poprzednia aktualizacja czeka jeszcze na potwierdzenie."),
  out_of_turn: translate("Na sterowniku działa już inna wersja."),
  download_restarted: translate("Sterownik uruchomił się ponownie i nadal działa na poprzedniej wersji. Pobierz plik .watra dla tego modelu z watra.cc i wybierz go w panelu."),
  download_memory: translate("Sterownikowi zabrakło pamięci RAM podczas pobierania. Obecna wersja nadal działa. Pobierz z watra.cc plik .watra dla swojego modelu. W domowej sieci Wi-Fi kliknij „Wybierz plik wydania”."),
  download_failed: translate("Sterownik nie dokończył pobierania lub zapisu. Spróbuj ponownie albo pobierz plik .watra dla tego modelu z watra.cc i wybierz go w panelu."),
  staged_file_lost: translate("Przygotowany plik nie jest już dostępny. Wybierz go ponownie."),
  damaged: translate("Wydanie dotarło uszkodzone. Działa poprzednia wersja, spróbuj ponownie."),
  went_back: translate("Nowa wersja się nie sprawdziła, więc wróciła poprzednia."),
  lost: translate("Sterownik przestał odpowiadać. Jeśli nowa wersja nie działa, w ciągu 10 minut wróci poprzednia."),
  updating: translate("Trwa już inna aktualizacja. Zaczekaj, aż się skończy."),
  no_release: translate("Nie ma nowszego wydania dla tego sterownika."),
};
const WIFI_FAILURE = {
  NoAccessPointFound: translate("nie znaleziono sieci"),
  AuthenticationExpired: translate("złe hasło lub słaby sygnał"),
  FourWayHandshakeTimeout: translate("złe hasło"),
  HandshakeTimeout: translate("złe hasło"),
  Timeout: translate("przekroczono czas"),
  NoAddress: translate("sieć nie przydzieliła adresu"),
  RadioFailed: translate("Wi-Fi w sterowniku nie uruchomiło się"),
  NotSaved: translate("sterownik nie mógł zapisać ustawień"),
};

const TUNNEL_FAILURE = {
  NoConnection: translate("brak połączenia z Cloudflare"),
  Timeout: translate("Cloudflare nie odpowiada"),
  Lost: translate("połączenie zostało przerwane"),
  TlsClosed: translate("Cloudflare zakończył połączenie"),
  Http2GoAway: translate("Cloudflare zakończył połączenie"),
  TlsCertificate: translate("to nie jest serwer Cloudflare"),
  TlsSignature: translate("to nie jest serwer Cloudflare"),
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
  if (e instanceof TypeError || e.name === "TimeoutError") return (english ? `No connection to the ${connection.PEER}.` : `Brak połączenia ${connection.PEER}.`);
  if (e.code === "wrong_pin") return e.seconds ? (english ? `Too many failed attempts. Try again in ${duration(e.seconds)}.` : `Za dużo błędnych prób. Spróbuj za ${duration(e.seconds)}.`) : translate("To nie jest właściwe hasło.");
  return "code" in e ? ERROR[e.code] ?? translate("Coś poszło nie tak. Spróbuj ponownie.") : e.message;
}
async function post(path, body = {}) {
  try {
    return await connection.request(path, body);
  } catch (e) {
    if (e.code === "login") showLogin();
    throw new Error(explain(e));
  }
}
/** Buttons that wait for an answer, and whether they can be used after it. */
const waiting = new Map();
function enable(button, can) {
  if (waiting.has(button)) waiting.set(button, can);
  else button.disabled = !can;
}
/** Runs an action of a button: blocks it meanwhile and shows an error. */
async function act(button, action) {
  waiting.set(button, !button.disabled);
  button.disabled = true;
  try {
    await action();
  } catch (e) {
    toast(explain(e));
  } finally {
    button.disabled = !waiting.get(button);
    waiting.delete(button);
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

const COMMON = ["qwerty", "asdfgh", "zxcvbn", "password", "haslo", "hasło", "102030", "123654", "147258", "147852", "159357", "159753"];
/** The same rule as in the device, `is_good_password`, to say it before anything is sent. */
function checkPassword(text, what) {
  const codes = [...text].map((c) => c.codePointAt(0));
  // 890123 is a row as well.
  const next = (a, b) => b === a + 1 || (a === 57 && b === 48);
  const row = [codes, [...codes].reverse()].some((all) => all.slice(1).every((c, i) => next(all[i], c)));
  const common = COMMON.some((c) => text.toLowerCase().includes(c));
  if (codes.length < 6 || new Set(codes).size < 4 || row || common)
    throw new Error(english ? `${what} must have at least 6 characters, 4 of them different. Avoid consecutive digits and common patterns such as 102030.`
      : `${what}: co najmniej 6 znaków, w tym 4 różne, bez kolejnych cyfr i łatwych wzorów, jak 102030.`);
  if (new TextEncoder().encode(text).length > 64) throw new Error(english ? `${what} is too long.` : `${what}: za długie.`);
}
function checkWifi(password) {
  if (password && password.length < 8) throw new Error(translate("Hasło Wi-Fi ma co najmniej 8 znaków."));
}
/** A labelled input of a form. */
const field = (text, name, props = {}) => h("label", {}, text, h("input", { name, autocomplete: "off", spellcheck: false, autocapitalize: "off", ...props }));
const secret = (text, name, props = {}) => field(text, name, { type: "password", autocomplete: "new-password", maxLength: 63, ...props });
/** Most PINs have only digits, so a phone shows its big digits at once. Letters are allowed too, and its
 *  keyboard for digits has none, so one tap brings the whole one. */
function digits(input, button) {
  const show = (letters) => {
    input.inputMode = letters ? "text" : "numeric";
    button.textContent = letters ? translate("PIN z samych cyfr") : translate("PIN z literami");
  };
  button.addEventListener("click", () => {
    show(input.inputMode === "numeric");
    // A phone changes the keyboard only for a new focus.
    input.blur();
    input.focus();
  });
  show(false);
}
function pinField(text, name, props = {}) {
  const label = secret(text, name, { className: "digits", ...props });
  const button = h("button.quiet.letters", { type: "button" });
  digits(label.querySelector("input"), button);
  return h("div.pin-field", {}, label, button);
}

const number = (v, digits = 0) => v.toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits });

function duration(s) {
  const [d, hours, m] = [Math.floor(s / 86400), Math.floor(s / 3600) % 24, Math.floor(s / 60) % 60];
  if (d) return `${d} d ${hours} h`;
  if (hours) return `${hours} h ${m} min`;
  return m ? `${m} min` : `${s} s`;
}

function show(entity) {
  const v = entity.value;
  if (v === null) return translate("brak danych");
  if (entity.kind === KIND.binary) return v ? translate("wciśnięty") : translate("zwolniony");
  switch (entity.unit) {
    case UNIT.celsius: return `${number(v / 100, 1)} °C`;
    case UNIT.dbm: return `${v} dBm`;
    case UNIT.bytes: return `${number(v / 1024)} KB`;
    case UNIT.seconds: return duration(v);
    default: return number(v);
  }
}
const clock = (t) => new Date(t).toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
const title = (d) => d.name || `${d.model || translate("Sterownik")} ${d.id}`;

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
  const range = h("select", { ariaLabel: translate("Zakres historii temperatury") },
    h("option", { value: 60 }, translate("Ostatnia godzina")), h("option", { value: 1440 }, translate("24 godziny")),
    h("option", { value: 10080 }, translate("7 dni")));
  const note = h("p.muted.small");
  const retry = h("button", { hidden: true }, translate("Spróbuj ponownie"));
  let version = 0;
  let previous = 0;
  let wanted = false;
  async function load() {
    wanted = false;
    const mine = ++version;
    retry.hidden = true;
    chart.span = Number(range.value) * 60000;
    note.textContent = translate("Pobieranie historii…");
    try {
      const points = await connection.measurements(device.id, entity.id, Number(range.value), () => mine === version);
      if (mine !== version) return;
      chart.set(points.map(([t, v, restart]) => [t, v / 100, restart]));
      note.textContent = points.some((p, i) => i && p[2])
        ? translate("Po restarcie wcześniejsze daty są przybliżone i pomijają czas bez zasilania.")
        : translate("Jeden pomiar na minutę. Czas według zegara przeglądarki.");
    } catch {
      if (mine !== version) return;
      retry.hidden = false;
      note.textContent = translate("Nie udało się pobrać historii.");
      chart.set([]);
    }
  }
  retry.addEventListener("click", load);
  range.addEventListener("change", load);
  const root = h("section.card.live", {}, h("h2", {}, ENTITY[entity.name] ?? entity.name), value,
    ...(local ? [range, note, retry] : []), chart.root);
  // A week of measurements takes a while, and a button on the same page must not wait for it.
  if (local || connection.hub) {
    const seen = new IntersectionObserver(([e]) => {
      if (!e.isIntersecting) return;
      seen.disconnect();
      // The hub has the history itself, also of a device that sleeps.
      if (connection.hub) load();
      else wanted = true;
    });
    seen.observe(root);
  }
  return {
    root,
    update(e, now, online, d) {
      if (wanted && online) load();
      if (local && online && previous && now - previous > 90000) load();
      if (online) previous = now;
      const saving = d.entities.some((x) => x.id === POWER_SAVE && x.value);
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
        h("div.row.between", {}, h("span.switch", {}, power), h("label.row", {}, translate("Kolor"), color)),
        h("label", {}, translate("Jasność"), level))),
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

/** The switch for saving energy. The other ones are controls of the owner. */
function powerCard(device, entity) {
  const control = h("input", { type: "checkbox", role: "switch", ariaLabel: ENTITY[entity.name] ?? entity.name });
  const note = h("p.small", { role: "status" });
  control.addEventListener("change", () => act(control, () =>
    post(`/api/devices/${device.id}/set`, { entity: entity.id, value: control.checked ? 1 : 0 })));
  return {
    root: h("section.card", {},
      h("div.row.between", {}, h("h2", {}, ENTITY[entity.name] ?? entity.name), h("span.switch", {}, control)),
      h("p.muted.small", {}, translate("Sterownik śpi i budzi się co 5 minut na kilka sekund, żeby wysłać dane. We śnie dioda, wyjścia, przyciski i linki nie działają, a po każdym wybudzeniu piny wracają do trybu „Wyłączony”.")),
      note),
    update(e, _, _online, d) {
      // The hub keeps a change of this one for a sleeping device.
      const waiting = d.power_save !== null;
      if (!control.disabled) control.checked = Boolean(waiting ? d.power_save : e.value);
      note.hidden = !waiting;
      if (waiting) put(note, (english ? `Power saving will turn ${d.power_save ? "on" : "off"} on the next connection${d.wakes ? `, around ${clock(d.wakes)}` : ""}.` : `${d.power_save ? "Włączy" : "Wyłączy"} się przy najbliższym połączeniu ze sterownikiem${d.wakes ? `, około ${clock(d.wakes)}` : ""}.`));
    },
  };
}

/** A button or a switch that the owner made out of a pin. */
function controlCard(device, entity) {
  const pulse = entity.kind === KIND.button;
  const press = h("button.press", { type: "button", disabled: true }, translate("Łączenie…"));
  const name = h("h2");
  const state = h("p.small.muted", { role: "status" });
  const manage = device.limited ? null : managePart(device, entity);
  let on = false;
  let done = 0;
  press.addEventListener("click", () => act(press, async () => {
    await post(`/api/devices/${device.id}/set`, { entity: entity.id, value: pulse ? PRESS : on ? 0 : 1 });
    done = Date.now();
    put(state, translate("Gotowe, sterownik potwierdził."));
  }));
  return {
    root: h("section.card.control", {}, name, press, state, ...(manage ? [manage.root] : [])),
    update(e, _, online) {
      on = e.value === 1;
      put(name, e.name);
      put(press, pulse ? translate("Naciśnij") : e.value === null ? translate("Łączenie…") : on ? translate("Wyłącz") : translate("Włącz"));
      press.classList.toggle("on", on);
      if (!pulse) press.ariaPressed = String(on);
      // A switch needs to know its state, or a tap would do the opposite of what it says.
      enable(press, online && (pulse || e.value !== null));
      if (Date.now() - done > 4000) put(state, !online ? translate("Brak połączenia") : on ? translate("Włączone") : pulse ? "" : translate("Wyłączone"));
    },
  };
}

const PULSES = [[500, translate("Impuls pół sekundy, jak dzwonek: brama, domofon")], [1000, translate("Impuls 1 sekunda")], [3000, translate("Impuls 3 sekundy")], [10000, translate("Impuls 10 sekund")], [0, translate("Przełącznik: włącz i wyłącz")]];

/** Makes a control, or changes `old`. Calls `done` with its number. */
function controlForm(device, old, done) {
  const name = field(translate("Nazwa"), "name", { required: true, maxLength: 24, placeholder: translate("Brama"), value: old?.name ?? "" });
  const free = device.entities.filter((e) => e.kind === KIND.gpio && !(e.flags & (FLAG.start | FLAG.used)));
  const pin = h("select", { name: "pin", required: true }, h("option", { value: "" }, translate("Wybierz pin")), ...free.map((e) => h("option", { value: e.id }, ENTITY[e.name] ?? e.name)));
  const choices = old && !PULSES.some(([ms]) => ms === old.pulse) ? [[old.pulse, (english ? `${number(old.pulse / 1000, 1)} s pulse` : `Impuls ${number(old.pulse / 1000, 1)} s`)], ...PULSES] : PULSES;
  const pulse = h("select", { name: "pulse" }, ...choices.map(([ms, text]) => h("option", { value: ms, selected: ms === (old?.pulse ?? 500) }, text)));
  const inverted = h("select", { name: "inverted" },
    h("option", { value: 1, selected: old?.inverted ?? true }, translate("Stan niski (większość gotowych modułów)")),
    h("option", { value: 0, selected: !(old?.inverted ?? true) }, translate("Stan wysoki")));
  const save = h("button.primary", {}, old ? translate("Zapisz zmiany") : translate("Dodaj przycisk"));
  // The light on the board has no relay that could be the other way round, and the device knows it.
  const isLed = () => device.entities.find((e) => e.id === (old?.pin ?? Number(pin.value)))?.name === "led";
  const relay = h("div.lines", { hidden: isLed() },
    h("label", {}, translate("Przekaźnik załącza"), inverted),
    h("p.small.muted", {}, translate("Po zapisaniu przekaźnik ma zostać wyłączony. Jeśli od razu się załączy, wybierz drugi stan. Sprawdź to, zanim podłączysz bramę.")));
  pin.addEventListener("change", () => (relay.hidden = isLed()));
  const form = h("form.lines", {}, name,
    ...(old ? [] : [h("label", {}, (english ? `Relay pin${free.some((e) => e.name === "led") ? " or LED" : ""}` : `Pin, do którego podłączony jest przekaźnik${free.some((e) => e.name === "led") ? ", albo dioda" : ""}`), pin)]),
    h("label", {}, translate("Działanie"), pulse),
    relay,
    h("div.row", {}, save));
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      const value = { id: old?.id ?? 0, pin: old?.pin ?? Number(pin.value), name: form.elements.name.value.trim(), pulse: Number(pulse.value), inverted: inverted.value === "1" };
      if (!value.name) throw new Error(translate("Podaj nazwę."));
      // The device counts bytes, and Polish letters take two.
      if (new TextEncoder().encode(value.name).length > 24) throw new Error(translate("Ta nazwa jest za długa."));
      await post(`/api/devices/${device.id}/control`, value);
      done();
    });
  });
  return form;
}

/** The place for a new control. Without any, it says what they are for. */
function addPart(device, count) {
  const box = h("div");
  const add = h(count ? "button" : "button.primary", { type: "button" }, translate("Dodaj przycisk"));
  add.addEventListener("click", () => {
    add.hidden = true;
    const form = controlForm(device, null, () => toast(translate("Dodano. Naciśnij go na próbę, a potem udostępnij domownikom.")));
    box.append(form);
    form.elements.name.focus();
  });
  if (count >= 6) return h("p.muted.small", {}, translate("To już największa liczba przycisków: 6."));
  if (count) return h("div.add", {}, add, box);
  return h("section.card.add", {}, h("h2", {}, translate("Przyciski")),
    h("p", {}, translate("Podłącz przekaźnik i zrób z niego przycisk, na przykład „Brama”. Przycisk ma też własną stronę, którą możesz wysłać rodzinie. Kto ma ten link, nie widzi reszty panelu.")), add, box);
}

/** The links to a control, and its settings. */
function managePart(device, entity) {
  const path = `/api/devices/${device.id}`;
  const id = `control-${entity.id}`;
  const body = h("div.body");
  const root = h("details.manage", { open: view.open.has(id) }, h("summary", {}, translate("Udostępnij lub zmień")), body);
  async function load() {
    body.replaceChildren(h("p.muted", {}, translate("Wczytuję…")));
    let all;
    try {
      all = await post(`${path}/controls`);
    } catch (e) {
      const retry = h("button", { type: "button" }, translate("Spróbuj ponownie"));
      retry.addEventListener("click", load);
      return body.replaceChildren(h("p", {}, e.message), retry);
    }
    const own = all.controls.find((c) => c.id === entity.id);
    if (!own) return;
    const links = all.links.filter((l) => l.control === entity.id);
    const who = field(translate("Dla kogo"), "who", { required: true, maxLength: 24, placeholder: translate("Mama") });
    const make = h("button.primary", {}, translate("Utwórz link"));
    const form = h("form.lines", {}, who, h("div.row", {}, make));
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      act(make, async () => {
        const name = form.elements.who.value.trim();
        if (!name) throw new Error(translate("Podaj, dla kogo jest ten link."));
        if (new TextEncoder().encode(name).length > 24) throw new Error(translate("Ta nazwa jest za długa."));
        const { key } = await post(`${path}/share`, { control: entity.id, name, home: !fromInternet() });
        showLink(device.id, own, name, key);
        load();
      });
    });
    const remove = h("button.danger", { type: "button" }, translate("Usuń przycisk"));
    remove.addEventListener("click", async () => {
      if (await confirm((english ? `Delete “${own.name}”?` : `Usunąć „${own.name}”?`), translate("Pin zostanie wyłączony. Przycisk zniknie z Apple Home, a wszystkie linki do niego przestaną działać."), translate("Usuń przycisk")))
        act(remove, () => post(`${path}/control-remove`, { id: entity.id }));
    });
    const domain = latest.devices.find((d) => d.id === device.id)?.net?.tunnel?.domain;
    body.replaceChildren(
      h("h3", {}, translate("Linki dla innych")),
      ...(fromInternet() ? [] : [h("p.note", {}, translate("Link utworzony tutaj działa tylko w domowej sieci Wi-Fi. "),
        ...(domain ? [translate("Żeby działał wszędzie, utwórz go w panelu pod adresem "), h("a", { href: `https://${domain}/`, target: "_blank", rel: "noreferrer" }, domain), "."]
          : [translate("Żeby działał wszędzie, włącz najpierw dostęp z internetu w Ustawieniach.")]))]),
      h("p.muted.small", {}, translate("Link otwiera stronę tylko z tym przyciskiem, bez PIN-u. Każdej osobie daj osobny, wtedy cofniesz go bez kłopotu dla reszty. Zmiana PIN-u nie cofa linków.")),
      h("ul.shares", {}, ...links.map((l) => {
        const end = h("button.danger", { type: "button", ariaLabel: (english ? `Revoke link for ${l.name}` : `Cofnij link: ${l.name}`) }, translate("Cofnij"));
        end.addEventListener("click", async () => {
          if (!(await confirm((english ? `Revoke the link for “${l.name}”?` : `Cofnąć link „${l.name}”?`), translate("Przestanie działać od razu. Nowy możesz utworzyć w każdej chwili."), translate("Cofnij link")))) return;
          act(end, async () => {
            await post(`${path}/unshare`, { id: l.id });
            load();
          });
        });
        return h("li.row.between", {}, h("span", {}, l.name), end);
      })),
      form,
      applePart(device, own, all.controls),
      h("h3", {}, translate("Ustawienia przycisku")),
      controlForm(device, own, () => {
        toast(translate("Zapisano."));
        load();
      }),
      h("div.row", {}, remove));
  }
  root.addEventListener("toggle", () => {
    remember(id, root.open);
    if (!root.open) body.replaceChildren();
    else if (!body.childElementCount) load();
  });
  // The page was built again with this part open.
  if (root.open) load();
  return { root };
}

/** A control in the Home app of Apple. The device takes one of them. */
function applePart(device, own, controls) {
  const path = `/api/devices/${device.id}`;
  const root = h("div.lines", { hidden: true });
  const ask = () => post(`${path}/apple`);
  let known;
  const button = (kind, text, question, control) => {
    const b = h(kind, { type: "button" }, text);
    b.addEventListener("click", () => act(b, async () => {
      // Another part of this page, or a phone that has just paired, may have changed it.
      const now = await ask();
      if (!same(now, known)) return show(now);
      if (!question || (await confirm(...question, text))) await show(await post(`${path}/apple-set`, { control }));
    }));
    return b;
  };
  const same = (a, b) => a.control === b.control && a.code === b.code;
  const watch = (a) => setTimeout(async () => {
    if (!root.isConnected || known !== a) return;
    // Without an answer it stays as it is.
    const now = await ask().catch(() => a);
    // A button may have changed it meanwhile, or is about to.
    if (known !== a) return;
    if (same(now, a) || root.querySelector("button:disabled")) watch(a);
    else show(now);
  }, 4000);
  async function show(a) {
    known = a;
    root.hidden = false;
    const parts = [h("h3", {}, "Apple Home")];
    const again = translate("W aplikacji Dom usuń najpierw stare akcesorium, jeśli jeszcze tam jest.");
    if (a.control !== own.id) {
      const other = a.control && (controls.find((c) => c.id === a.control)?.name ?? translate("inny przycisk"));
      parts.push(h("p.muted.small", {}, translate("Przycisk pojawi się w aplikacji Dom na iPhonie i zadziała przez Siri. Kto jest w Twoim domu w Apple Home, użyje go bez PIN-u.")),
        ...(other ? [h("p.note", {}, (english ? `Apple Home currently shows “${other}”. Only one button can be shared at a time.` : `W Apple Home jest teraz „${other}”. Sterownik może tam pokazać jeden przycisk naraz.`))] : []),
        h("div.row", {}, button("button", other ? translate("Pokaż ten zamiast tamtego") : translate("Dodaj do Apple Home"),
          other && [(english ? `Replace “${other}” with “${own.name}”?` : `Zamienić „${other}” na „${own.name}”?`), (english ? `“${other}” will stop working in Apple Home. ${again}` : `„${other}” przestanie działać w Apple Home. ${again}`)], own.id)));
    } else if (a.code) {
      const code = h("div.code");
      parts.push(h("p", {}, translate("Na iPhonie w tej samej sieci Wi-Fi otwórz "), h("b", {}, translate("Dom → + → Dodaj akcesorium")), translate(" i zeskanuj kod. Możesz też wybrać "), h("b", {}, translate("Więcej opcji")), translate(", a potem "), h("b", {}, own.name), translate(" i wpisać:")),
        // The way the iPhone writes it.
        h("p", {}, h("b", {}, a.code.replace(/-/g, "").replace(/^.{4}/, "$&-"))), code,
        h("p.muted.small", {}, (english ? `iPhone will warn you that the accessory is uncertified. Choose “Add Anyway”. ${again}` : `iPhone ostrzeże, że akcesorium nie ma certyfikatu. Wybierz „Dodaj mimo to”. ${again}`)),
        h("div.row", {}, button("button", translate("Anuluj dodawanie"), null, 0)));
      try {
        const { qr } = await import("./qr.js");
        code.append(picture(qr(a.link)));
      } catch {
        // The code to type is still there.
      }
      if (known !== a) return;
      // Until the phone is in.
      watch(a);
    } else {
      parts.push(h("p", {}, translate("Ten przycisk jest w Apple Home. Domowników dodajesz i usuwasz w aplikacji Dom.")),
        h("div.row", {}, button("button.danger", translate("Usuń z Apple Home"), [(english ? `Remove “${own.name}” from Apple Home?` : `Usunąć „${own.name}” z Apple Home?`), translate("Przestanie tam działać od razu, u wszystkich. W aplikacji Dom usuń też akcesorium.")], 0)));
    }
    root.replaceChildren(...parts);
  }
  // Older firmware does not know it, and then there is nothing to see.
  ask().then(show, () => {});
  return root;
}

/** Whether we talk to the device through the domain of this page. Only then the domain is known to
 *  lead there: a mistyped or a former one may belong to somebody else, who could read the key out of
 *  the link. Over Bluetooth the page itself comes from the phone. */
const fromInternet = () => !connection.hub && !connection.overBluetooth() && location.protocol === "https:";

/** Shows a new link. Nobody can show it again: the device knows only half of its key. */
async function showLink(id, control, who, key) {
  const d = latest.devices.find((x) => x.id === id);
  const bytes = [...key.match(/../g).map((b) => parseInt(b, 16)), control.id, control.pulse ? 1 : 0, ...new TextEncoder().encode(control.name)];
  const secret = btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  const url = `${fromInternet() ? location.origin : `http://watra-${id}.local`}/przycisk#${secret}`;
  const text = h("input", { readOnly: true, value: url, ariaLabel: "Link" });
  const copy = h("button", { type: "button" }, translate("Kopiuj link"));
  copy.addEventListener("click", () => act(copy, async () => {
    try {
      // Only a page with HTTPS has it.
      await navigator.clipboard.writeText(url);
    } catch {
      text.select();
      // Safari on a phone selects nothing without it.
      text.setSelectionRange(0, url.length);
      if (!document.execCommand("copy")) throw new Error(translate("Zaznacz link i skopiuj go ręcznie."));
    }
    copy.textContent = translate("Skopiowano");
  }));
  const send = h("button.primary", { type: "button", hidden: !navigator.share }, translate("Wyślij…"));
  send.addEventListener("click", () => navigator.share({ title: control.name, url }).catch(() => {}));
  const close = h("button", { type: "button" }, translate("Gotowe"));
  const dialog = h("dialog.share", { ariaLabel: (english ? `Link for ${who}` : `Link: ${who}`) },
    h("h2", {}, english ? `“${control.name}” for ${who}` : `„${control.name}” dla: ${who}`),
    h("p", {}, translate("Wyślij ten link albo pokaż kod do zeskanowania. Zobaczysz go tylko teraz.")),
    ...(fromInternet() ? [] : [h("p.note", {}, translate("Ten link działa tylko w domowej sieci Wi-Fi. Otwieraj go tylko tam."))]),
    ...(d.net && !d.net.web ? [h("p.note", {}, translate("Strona zacznie działać, gdy ustawisz PIN w Ustawieniach."))] : []),
    h("div.code"), text, h("div.row", {}, send, copy, close),
    h("p.muted.small", {}, translate("Link działa jak klucz: kto go ma, ten może użyć przycisku. Cofniesz go w panelu w każdej chwili.")));
  close.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
  try {
    const { qr } = await import("./qr.js");
    dialog.querySelector(".code").append(picture(qr(url)));
  } catch {
    // Too long for the code. The link itself is still there.
  }
}

function pinRow(device, entity) {
  const path = `/api/devices/${device.id}/set`;
  const options = [
    [PIN.off, translate("Wyłączony")],
    [PIN.input, translate("Wejście")],
    [PIN.pullUp, translate("Wejście, pull-up")],
    [PIN.pullDown, translate("Wejście, pull-down")],
    [PIN.output, translate("Wyjście")],
  ];
  if (entity.flags & FLAG.analog) options.push([PIN.analog, translate("Pomiar napięcia")]);
  const mode = h("select", { ariaLabel: (english ? `${entity.name} mode` : `Tryb ${entity.name}`) }, ...options.map(([value, text]) => h("option", { value }, text)));
  const level = h("input", { type: "checkbox", role: "switch", ariaLabel: (english ? `${entity.name} state` : `Stan ${entity.name}`) });
  const output = h("span.switch", {}, level);
  const text = h("span");
  const set = (m, l) => post(path, { entity: entity.id, value: m | (l << 8) });
  mode.addEventListener("change", () => act(mode, () => set(Number(mode.value), 0)));
  level.addEventListener("change", () => act(level, () => set(PIN.output, level.checked ? 1 : 0)));
  return {
    root: entity.flags & FLAG.used
      ? h("div.pin.used", {}, h("b", {}, entity.name), h("span.muted.small", {}, translate("Steruje nim Twój przycisk")))
      : h("div.pin", {}, h("b", {}, entity.name), mode, h("span.value", {}, output, text)),
    update(e, _, online) {
      const m = (e.value ?? 0) & 0xff;
      const l = ((e.value ?? 0) >> 8) & 0xffff;
      if (!mode.disabled || !online) sync(mode, "value", String(m));
      for (const c of [mode, level]) enable(c, online);
      output.hidden = m !== PIN.output;
      if (m === PIN.output) sync(level, "checked", l === 1);
      put(text, m === PIN.analog ? `${number(l / 1000, 2)} V` : m === PIN.off || m === PIN.output ? "" : l ? translate("wysoki") : translate("niski"));
    },
  };
}

function linksRow() {
  const parts = {};
  const root = h("div.links", { ariaLabel: translate("Połączenia") });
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
        let state = l.active ? translate("W użyciu") : l.up ? translate("W rezerwie, gotowe") : translate("Brak połączenia");
        if (d.wakes) state = translate("Uśpione");
        else if (!l.up && l.name === "wifi" && d.net?.state === 0) state = translate("Sieć nieustawiona");
        else if (!l.up && l.name === "ble" && hub.bluetooth !== "on") state = BLUETOOTH[hub.bluetooth] ?? state;
        put(p.state, state);
      }
    },
  };
}

function wifiCard(device) {
  const path = `/api/devices/${device.id}`;
  const status = h("p");
  const scan = h("button", { type: "button" }, translate("Szukaj sieci"));
  const forget = h("button.danger", { type: "button" }, translate("Usuń sieć"));
  const ssid = h("input", { name: "ssid", required: true, maxLength: 32, autocomplete: "off", spellcheck: false });
  const password = h("input", { name: "password", type: "password", maxLength: 63, autocomplete: "off" });
  const save = h("button.primary", {}, translate("Połącz"));
  const form = h("form.wifi-form", {},
    h("label", {}, translate("Nazwa sieci (2,4 GHz)")), ssid,
    h("label", {}, translate("Hasło")), password,
    h("div.row", {}, save));
  form.children[0].htmlFor = ssid.id = `ssid-${device.id}`;
  form.children[2].htmlFor = password.id = `password-${device.id}`;
  const list = networkList((name) => {
    ssid.value = name;
    password.focus();
  });
  scan.addEventListener("click", () => act(scan, async () => {
    await post(`${path}/wifi-scan`);
    scan.textContent = translate("Szukam…");
  }));
  forget.addEventListener("click", async () => {
    if (await confirm(translate("Usunąć sieć ze sterownika?"), translate("Sterownik straci połączenie Wi-Fi i zapomni hasło. Pozostanie USB i Bluetooth."), translate("Usuń sieć")))
      act(forget, () => post(`${path}/wifi-clear`));
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      checkWifi(password.value);
      await post(`${path}/wifi`, { ssid: ssid.value, password: password.value });
      form.reset();
      toast(translate("Sterownik sprawdza połączenie. Zapisze sieć, gdy się uda."));
    });
  });
  const failed = h("p", { role: "status" });
  const part = setting("wifi", "Wi-Fi", status, failed, h("div.row", {}, scan, forget), list.root, form);
  return {
    root: part.root,
    update(d) {
      const n = d.net;
      part.status(...ways(d).wifi);
      put(status, !n ? translate("Sprawdzam…") : n.state === 0 ? translate("Sieć nie jest ustawiona.")
        : n.trying ? (english ? `Testing connection to “${n.ssid}”…` : `Sprawdzam połączenie z „${n.ssid}”…`)
        : n.state === 2 ? (english ? `Connected to “${n.ssid}” at ${n.ip}.` : `Połączono z „${n.ssid}”, adres ${n.ip}.`)
        : n.state === 3 ? (english ? `Could not connect to “${n.ssid}” (${WIFI_FAILURE[n.detail] ?? n.detail}). Retrying.` : `Nie można połączyć z „${n.ssid}”: ${WIFI_FAILURE[n.detail] ?? n.detail}. Próbuję dalej.`)
        : (english ? `Connecting to “${n.ssid}”…` : `Łączenie z „${n.ssid}”…`));
      failed.hidden = !n?.failed?.ssid;
      if (!failed.hidden) put(failed, (english ? `Could not connect to “${n.failed.ssid}” (${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}). Nothing changed.` : `Nie udało się połączyć z „${n.failed.ssid}”: ${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}. Nic nie zostało zmienione.`));
      // Without the hub nobody could reach a device without a network.
      forget.hidden = !connection.hub || !n || n.state === 0;
      for (const b of [scan, save, forget]) enable(b, d.online);
      list.update(d.scan);
      if (d.scan) scan.textContent = translate("Szukaj ponownie");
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
        const b = h("button", { type: "button" }, h("span", {}, ap.ssid), h("span.muted.small", {}, (english ? `${ap.secured ? "" : "open, "}${ap.rssi} dBm` : `${ap.secured ? "" : "otwarta, "}${ap.rssi} dBm`)));
        b.addEventListener("click", () => pick(ap.ssid));
        return b;
      }) : [h("p.muted", {}, translate("Nie znaleziono żadnej sieci."))]));
    },
  };
}

/** A password that the device keeps: shows whether there is one, sets and changes it. */
function passwordPart({ path, name, label, set, change, saved, off, make = secret }) {
  const input = make(label, "password", { required: true });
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
      for (const b of [save, remove]) enable(b, online);
    },
  };
}

/** What stays open while the page is built again. */
const view = { tab: "use", open: new Set() };
const remember = (id, open) => view.open[open ? "add" : "delete"](id);

/** One part of the settings: how it is doing in one line, and the rest after a tap. */
function setting(id, name, ...children) {
  const dot = h("span.dot", { hidden: true });
  const text = h("span.muted.small");
  const root = h("details.card.setting", { open: view.open.has(id) },
    h("summary", {}, dot, h("b", {}, name), text), h("div.body", {}, ...children));
  root.id = `setting-${id}`;
  root.addEventListener("toggle", () => remember(id, root.open));
  return {
    root,
    status(kind, words) {
      dot.hidden = false;
      dot.className = `dot ${kind}`;
      put(text, words);
    },
  };
}

/** How the ways to the device are doing: the kind of the dot, and a few words. */
function ways(d) {
  const n = d.net;
  const all = { wifi: ["busy", translate("sprawdzam")], internet: ["busy", translate("sprawdzam")], bluetooth: ["busy", translate("sprawdzam")] };
  if (!n) return all;
  const { domain, state, detail } = n.tunnel ?? {};
  all.wifi = n.trying ? ["busy", translate("sprawdzam")] : [["off", translate("brak")], ["busy", translate("łączy się")], ["good", translate("połączono")], ["bad", translate("brak sieci")]][n.state] ?? ["busy", translate("łączy się")];
  all.internet = !domain ? ["off", translate("wyłączony")] : state === 2 ? ["good", translate("działa")] : detail ? ["bad", translate("nie działa")] : ["busy", translate("łączy się")];
  all.bluetooth = n.bluetooth ? ["good", translate("włączony")] : ["off", translate("wyłączony")];
  if (!d.online) for (const k of Object.keys(all)) all[k] = ["off", translate("nie wiadomo")];
  return all;
}

/** The same at the top of the page. A tap leads to the settings of that way. */
function waysRow(go) {
  const parts = Object.entries({ wifi: "Wi-Fi", internet: "Internet", bluetooth: "Bluetooth" }).map(([id, name]) => {
    const [dot, words] = [h("span.dot"), h("span.muted.small")];
    const b = h("button.way", { type: "button" }, dot, h("b", {}, name), words);
    b.addEventListener("click", () => go(id));
    return { id, dot, words, b };
  });
  return {
    root: h("div.ways", {}, ...parts.map((p) => p.b)),
    update(d) {
      const all = ways(d);
      for (const { id, dot, words } of parts) {
        dot.className = `dot ${all[id][0]}`;
        put(words, all[id][1]);
      }
      // Older firmware has none of this.
      this.root.hidden = Boolean(d.net) && d.net.tunnel == null;
    },
  };
}

/** Where the panel is, at home and from the internet. What would not open is no link. */
function addressCard() {
  const row = (name) => {
    const value = h("dd");
    return { value, root: h("div", {}, h("dt", {}, name), value), shown: null };
  };
  const [home, internet] = [row(translate("W domu")), row(translate("Z internetu"))];
  // The state comes every second, and a new link would end the long press that copies it.
  const draw = (r, url, text, note = "") => {
    const key = [url, text, note].join(" ");
    if (r.shown === key) return;
    r.shown = key;
    r.value.replaceChildren(url ? h("a", { href: url }, text) : h("span", {}, text), h("span.muted.small", {}, note));
  };
  return {
    root: h("dl.card.addresses", {}, home.root, internet.root),
    update(d) {
      const n = d.net;
      const { wifi, internet: tunnel } = ways(d);
      if (!d.online || n?.state !== 2) draw(home, null, wifi[1]);
      else if (n.web) draw(home, `http://${n.ip}/`, n.ip, `watra-${d.id}.local`);
      else draw(home, null, n.ip, translate("panel wyłączony"));
      const domain = n?.tunnel?.domain;
      const works = d.online && n?.web && n.tunnel?.state === 2;
      if (domain) draw(internet, works ? `https://${domain}/` : null, domain, works ? "" : n.web ? tunnel[1] : translate("panel wyłączony"));
      else draw(internet, null, tunnel[1]);
      // Older firmware has no tunnel.
      internet.root.hidden = Boolean(n) && n.tunnel == null;
    },
  };
}

/** The page that the device serves by itself, for phones without the hub. */
function panelCard(device) {
  const note = h("p");
  const link = h("div.panel-link", { hidden: true });
  const pin = passwordPart({
    path: `/api/devices/${device.id}/pin`, name: "pin", label: connection.hub ? "PIN" : translate("Nowy PIN"), set: translate("Ustaw PIN i włącz panel"), change: translate("Zmień PIN"),
    saved: translate("PIN zapisany. Inne telefony muszą zalogować się od nowa."), off: connection.hub ? translate("Wyłącz panel") : null, make: pinField,
  });
  const part = setting("panel", connection.hub ? translate("Panel na telefonie") : translate("PIN do panelu"), note, link, pin.root,
    h("p.muted.small", {}, translate("Zmiana PIN-u wylogowuje inne telefony. Linki do przycisków działają dalej, cofasz je osobno przy każdym przycisku.")));
  let shown;
  return {
    root: part.root,
    update(d) {
      // Older firmware says nothing about a panel.
      this.root.hidden = Boolean(d.net) && d.net.web == null;
      const on = Boolean(d.net?.web);
      if (d.net) part.status(on ? "good" : "off", on ? translate("ustawiony") : translate("wyłączony"));
      put(note, on ? translate("Sterownik pokazuje swój panel sam, bez huba. Telefon podaje PIN tylko raz.")
        : translate("Sterownik może sam pokazywać swój panel, bez huba. Otworzy go ten, kto zna PIN."));
      pin.update(on, d.online);
      const domain = d.net?.tunnel?.domain;
      const home = d.net?.state === 2 ? `http://${d.net.ip}/` : null;
      link.hidden = !on || !(home || domain) || !connection.hub;
      if (link.hidden || shown === `${home} ${domain}`) return;
      shown = `${home} ${domain}`;
      linkParts(home, domain, d).then((parts) => link.replaceChildren(...parts));
    },
  };
}

/** Phones over Bluetooth, with a password of its own. */
function bluetoothCard(device) {
  const note = h("p");
  const password = passwordPart({
    path: `/api/devices/${device.id}/bluetooth`, name: "password", label: translate("Hasło Bluetooth"), set: translate("Włącz Bluetooth"), change: translate("Zmień hasło"),
    saved: translate("Hasło Bluetooth zapisane."), off: translate("Wyłącz Bluetooth"),
  });
  const part = setting("bluetooth", translate("Bluetooth dla telefonu"), note,
    h("p.muted.small", {}, translate("Działa w Chrome na Androidzie i komputerze, ze strony otwartej przez HTTPS, czyli po włączeniu dostępu z internetu. Otwarta raz działa potem bez sieci. Safari na iPhonie nie obsługuje Bluetooth.")), password.root);
  return {
    root: part.root,
    update(d) {
      this.root.hidden = Boolean(d.net) && d.net.bluetooth == null;
      const on = Boolean(d.net?.bluetooth);
      part.status(...ways(d).bluetooth);
      put(note, on ? translate("Włączony. Telefon może sterować bez sieci Wi-Fi i bez internetu.") : translate("Wyłączony. Możesz sterować z telefonu także wtedy, gdy nie działa sieć."));
      password.update(on, d.online);
    },
  };
}

/** The same panel from the internet, through Cloudflare Tunnel. */
function tunnelCard(device) {
  const path = `/api/devices/${device.id}/tunnel`;
  const domain = field(translate("Domena panelu"), "domain", { required: true, maxLength: 100, placeholder: english ? "gate.example.com" : "brama.example.com", inputMode: "url" });
  const token = field(translate("Token albo całe polecenie z Cloudflare"), "token", { type: "password", required: true });
  const save = h("button.primary", {}, translate("Zapisz i połącz"));
  const cancel = h("button", { type: "button" }, translate("Anuluj"));
  const form = h("form.lines", {}, domain, token,
    h("p.muted.small", {}, translate("Token trafia tylko do sterownika, w zaszyfrowanej sesji.")), h("div.row", {}, save, cancel));
  const outside = (href, text) => h("a", { href, target: "_blank", rel: "noreferrer" }, text);
  const guide = h("div.body", {},
    h("p", {}, translate("Po włączeniu otworzysz panel i przyciski z każdego miejsca, pod własną domeną. Potrzebujesz bezpłatnego konta Cloudflare z dodaną domeną.")),
    h("ol.steps", {},
      h("li", {}, translate("Otwórz "), outside("https://dash.cloudflare.com/?to=/:account/tunnels", translate("Networking → Tunnels w Cloudflare")), translate(" i wybierz "), h("b", {}, "Create a tunnel"), translate(". Nazwa jest dowolna.")),
      h("li", {}, translate("Cloudflare pokaże polecenie instalacji. Skopiuj je w całości i wklej poniżej jako token. Niczego nie instaluj.")),
      h("li", {}, translate("W tunelu, w zakładce "), h("b", {}, "Routes"), translate(", wybierz "), h("b", {}, "Add route → Published application"), translate(". Podaj poddomenę, na przykład „brama”, a jako Service URL wpisz "), h("code", {}, "http://localhost"), "."),
      h("li", {}, translate("Wpisz poniżej tę samą domenę i zapisz. Zielona kropka znaczy, że sterownik połączył się z Cloudflare."))),
    h("p.muted.small", {}, translate("Cloudflare nie widzi poleceń ani stanu, ale podaje stronę, więc musisz mu ufać. Wybierz dłuższy PIN.")));
  const status = h("p", { role: "status" });
  const open = h("a.button", { target: "_blank", rel: "noreferrer" }, translate("Otwórz i sprawdź"));
  const change = h("button", { type: "button" }, translate("Zmień domenę lub token"));
  const off = h("button.danger", { type: "button" }, translate("Wyłącz"));
  const running = h("div.body", {}, status, h("div.row", {}, open, change, off));
  const first = h("p.note", {}, translate("Najpierw ustaw PIN. Bez niego panel nie może być dostępny z internetu."));
  const part = setting("internet", translate("Dostęp z internetu"), first, running, guide, form);
  let editing = false;
  let now = device;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    act(save, async () => {
      await post(path, { domain: form.elements.domain.value, token: form.elements.token.value });
      form.reset();
      editing = false;
      toast(translate("Zapisano. Sterownik łączy się z Cloudflare, to trwa kilkanaście sekund."));
    });
  });
  change.addEventListener("click", () => {
    editing = true;
    form.elements.domain.value = now.net.tunnel.domain;
    draw(now);
    form.elements.token.focus();
  });
  cancel.addEventListener("click", () => {
    editing = false;
    draw(now);
  });
  off.addEventListener("click", async () => {
    if (await confirm(translate("Wyłączyć dostęp z internetu?"), translate("Panel i linki będą działać tylko w domowej sieci. Żeby włączyć go znowu, trzeba podać token."), translate("Wyłącz")))
      act(off, () => post(path, { domain: "", token: "" }));
  });
  function draw(d) {
    now = d;
    const t = d.net?.tunnel;
    part.root.hidden = Boolean(d.net) && !t;
    part.status(...ways(d).internet);
    // Without the panel there is nothing to show to the internet.
    first.hidden = !d.net || d.net.web;
    const [ready, set] = [Boolean(t && d.net.web), Boolean(t?.domain)];
    running.hidden = !ready || !set;
    guide.hidden = !ready || (set && !editing);
    form.hidden = guide.hidden;
    cancel.hidden = !set;
    for (const b of [save, off, change]) enable(b, d.online);
    if (running.hidden) return;
    open.href = `https://${t.domain}/`;
    open.hidden = t.state !== 2;
    put(status, t.state === 2 ? (english ? `Connected to Cloudflare. Open https://${t.domain}` : `Połączono z Cloudflare. Panel ma adres https://${t.domain}`)
      : t.detail ? (english ? `Could not connect to Cloudflare (${TUNNEL_FAILURE[t.detail] ?? t.detail}). Retrying.` : `Nie można połączyć z Cloudflare: ${TUNNEL_FAILURE[t.detail] ?? t.detail}. Próbuję dalej.`)
      : translate("Łączenie z Cloudflare…"));
  }
  return { root: part.root, update: draw };
}

/** Finds the board among others, and explains its light. */
function lightPart(device) {
  const show = h("button", { type: "button" }, translate("Zaświeć diodę"));
  show.addEventListener("click", () => act(show, async () => {
    await post(`/api/devices/${device.id}/identify`);
    toast(translate("Dioda świeci mocno na biało przez 5 sekund."));
  }));
  const legend = [
    ["good", translate("Zielona"), translate("wszystko działa")],
    ["good blink", translate("Miga na zielono"), translate("uruchamia się albo łączy z siecią")],
    ["warn", translate("Żółta"), translate("działa w domu, ale nie z internetu")],
    ["bad", translate("Czerwona"), translate("nie może połączyć się z siecią Wi-Fi")],
    ["blue blink", translate("Miga na niebiesko"), translate("czeka na pierwszą konfigurację")],
    ["bad blink", translate("Szybko miga na czerwono"), translate("trzymasz BOOT, zaraz skasuje ustawienia")],
  ];
  return {
    root: setting("light", translate("Dioda na płytce"), h("p", {}, translate("Na co dzień świeci słabo, żeby nie przeszkadzać w nocy. Tutaj zapalisz ją mocno na biało, żeby znaleźć płytkę.")), h("div.row", {}, show),
      h("ul.legend", {}, ...legend.map(([kind, name, what]) => h("li", {}, h(`span.dot.${kind.replace(" ", ".")}`), h("span", {}, h("b", {}, name), `: ${what}`))))).root,
    update(d) {
      enable(show, d.online);
    },
  };
}

async function linkParts(home, domain, d) {
  // Seldom needed, so it does not make the page slower for everybody.
  const { qr } = await import("./qr.js");
  const open = (href) => h("a", { href, target: "_blank", rel: "noreferrer" }, href);
  const parts = home ? [open(home),
    h("p", {}, translate("Zeskanuj kod telefonem, który jest w tej samej sieci Wi-Fi.")),
    h("p.muted.small", {}, english ? `At home, you can also use http://watra-${d.id}.local.` : `W sieci domowej działa też http://watra-${d.id}.local.`)] : [];
  // The hub cannot know whose domain this is. A mistyped or a former one may belong to somebody who waits
  // for the PIN, so it gets no code to scan without looking.
  if (domain) parts.push(h("p", {}, translate("Z internetu: "), open(`https://${domain}/`)),
    h("p.muted.small", {}, translate("Zanim podasz tam PIN, sprawdź literę po literze, czy to Twoja domena.")));
  return [...(home ? [picture(qr(home))] : []), h("div", {}, ...parts)];
}

/** A QR code needs a bright margin, also in the dark theme. */
function picture(modules) {
  const canvas = h("canvas", { role: "img", ariaLabel: translate("Kod QR") });
  canvas.width = canvas.height = modules.length + 8;
  const c = canvas.getContext("2d");
  c.fillStyle = "#fff";
  c.fillRect(0, 0, canvas.width, canvas.height);
  c.fillStyle = "#000";
  modules.forEach((row, y) => row.forEach((dark, x) => dark && c.fillRect(x + 4, y + 4, 1, 1)));
  return canvas;
}

/** New firmware. The device itself checks who signed it. */
function updateCard(device) {
  const path = `/api/devices/${device.id}`;
  const note = h("p", { role: "status" });
  const bar = h("progress", { max: 1, hidden: true, ariaLabel: translate("Postęp aktualizacji") });
  const start = h("button.primary", { type: "button" }, connection.hub ? translate("Zaktualizuj") : translate("Wybierz plik wydania"));
  const file = h("input", { type: "file", hidden: true });
  const activate = h("button.primary", { type: "button", hidden: true }, translate("Zainstaluj"));
  const keep = h("button.primary", { type: "button" }, translate("Zostaw nową wersję"));
  const back = h("button", { type: "button" }, translate("Wróć do poprzedniej"));
  const hint = h("p.muted.small", {}, translate("Podczas aktualizacji możesz dalej sterować. Na końcu sterownik uruchomi się ponownie i wyłączy przekaźniki. Jeśli nowa wersja się nie sprawdzi, sam wróci do poprzedniej."));
  const check = h("button", { type: "button" }, translate("Sprawdź teraz"));
  const install = h("button.primary", { type: "button" }, translate("Pobierz i zainstaluj"));
  const daily = h("input", { type: "checkbox", role: "switch", ariaLabel: translate("Sprawdzaj codziennie") });
  const network = h("div", { hidden: true },
    h("div.row", {}, install, check),
    h("div.row", {}, h("label.switch", {}, daily), translate("Sprawdzaj codziennie na watra.cc")));
  const part = setting("update", translate("Aktualizacja"), note, bar, network, h("div.row", {}, activate, start, keep, back), file, hint);
  check.addEventListener("click", () => act(check, () => post(`${path}/update-check`)));
  daily.addEventListener("change", () => act(daily, () => post(`${path}/update-daily`, { on: daily.checked })));
  install.addEventListener("click", async () => {
    const { offer } = now.update;
    if (offer && await confirm(english ? `Install release ${offer}?` : `Zainstalować wydanie ${offer}?`, translate("Zostaw stronę otwartą do końca aktualizacji. Sterownik uruchomi się ponownie i wyłączy przekaźniki."), translate("Zainstaluj"))) run(offer);
  });
  let now = device;
  const run = (from) => act(start, async () => {
    try {
      await connection.update(device.id, from);
    } catch (e) {
      throw new Error(explain(e));
    }
  });
  start.addEventListener("click", async () => {
    if (!connection.hub) return file.click();
    const { offer } = now.update;
    if (await confirm((english ? `Install release ${offer}?` : `Zainstalować wydanie ${offer}?`), translate("Na końcu sterownik uruchomi się ponownie i wyłączy przekaźniki. Jeśli coś pójdzie źle, wróci do obecnej wersji."), translate("Zainstaluj"))) run(offer);
  });
  file.addEventListener("change", () => {
    const [chosen] = file.files;
    if (chosen) run(chosen);
    // So that the same file can be chosen again.
    file.value = "";
  });
  activate.addEventListener("click", () => act(activate, () => connection.installFile()));
  keep.addEventListener("click", () => act(keep, () => post(`${path}/update-keep`)));
  back.addEventListener("click", () => act(back, () => post(`${path}/reboot`)));

  function describe({ running, left, offer, job, online }) {
    const what = running ? (english ? `release ${running}` : `wydanie ${running}`) : translate("wersja bez numeru wydania");
    const installed = running ? `Zainstalowana wersja ${running}` : `Działa ${what}`;
    if (job?.step === "send") {
      const percent = Math.floor(job.part * 100);
      if (!connection.hub && job.size) {
        const sent = Math.ceil(job.received / 1024);
        const total = Math.ceil(job.size / 1024);
        return ["busy", english ? `sending, ${percent}%` : `wysyłam, ${percent}%`, english
          ? `Release ${job.number} · The controller has saved ${sent} of ${total} KiB. Keep this page open.`
          : `Wydanie ${job.number} · Sterownik zapisał ${sent} z ${total} KiB. Zostaw stronę otwartą.`];
      }
      if (!connection.hub) return ["busy", english ? `downloading, ${percent}%` : `pobieranie, ${percent}%`, english
        ? `The controller is downloading release ${job.number} from watra.cc (${percent}%). Keep this page open.`
        : `Sterownik pobiera wydanie ${job.number} z watra.cc (${percent}%). Zostaw tę stronę otwartą.`];
      return ["busy", english ? `sending, ${percent}%` : `wysyłam, ${percent}%`, english
        ? `Sending release ${job.number} (${percent}%).`
        : `Wysyłam wydanie ${job.number}: ${percent}%.`];
    }
    if (job?.step === "verify") return ["busy", translate("weryfikacja"), translate("Sterownik sprawdza integralność pliku…")];
    if (job?.step === "ready") return ["good", translate("gotowe do instalacji"), english
      ? `Release ${job.number} is ready to install. The controller verified the signature and the entire file. Installation will restart the controller and turn off the relays. Keep this page open.`
      : `Wydanie ${job.number} jest gotowe do instalacji. Sterownik potwierdził podpis i integralność pliku. Instalacja uruchomi sterownik ponownie i wyłączy przekaźniki. Zostaw stronę otwartą.`];
    if (job?.step === "install") return ["busy", translate("instalacja"), english ? `Installing release ${job.number}…` : `Instaluję wydanie ${job.number}…`];
    if (job?.step === "check") return ["busy", translate("sprawdzam nową wersję"), (english ? `Release ${job.number} is starting a trial run. It will be kept once all previous connections return.` : `Wydanie ${job.number} uruchamia się na próbę. Zostanie, gdy wróci wszystko, co działało przedtem.`)];
    if (left) return ["busy", translate("nowa wersja na próbie"), (english ? `Running ${what} on trial. Unless you keep it, the previous version will return in ${duration(left)}.` : `${installed} na próbę. Jeśli jej nie zostawisz, za ${duration(left)} wróci poprzednia.`)];
    if (job?.step === "failed") return ["bad", translate("nie udała się"), (english ? `Update to release ${job.number} failed. ${ERROR[job.error] ?? "Something went wrong."}` : `Aktualizacja do wydania ${job.number} nie udała się. ${ERROR[job.error] ?? "Coś poszło nie tak."}`)];
    if (job?.step === "done") return ["good", what, (english ? `Now running ${what}.${connection.hub ? "" : " Reload this page to load the new panel."}` : `${installed}.${connection.hub ? "" : " Odśwież stronę, żeby wczytać nowy panel."}`)];
    if (online?.state === 1) return ["busy", translate("sprawdzam"), translate("Sprawdzam dostępność aktualizacji na watra.cc…")];
    if (online?.state === 7) return ["bad", translate("brak odpowiedzi"), translate("Nie udało się pobrać aktualizacji z watra.cc. Spróbuj ponownie później.")];
    if (online?.state === 9) return ["bad", translate("Brak wolnej pamięci RAM"), ERROR.download_memory];
    if (online?.state === 8) return ["good", what, english ? `Running ${what}. watra.cc has no release for this controller yet.` : `${installed}. Na watra.cc nie ma jeszcze wydania dla tego sterownika.`];
    if (online?.state === 2) return ["good", what, english ? `Running ${what}. You have the latest version.` : `${installed}. Masz najnowszą wersję.`];
    if (online?.number) return ["good", english ? `release ${offer} available` : `gotowe wydanie ${offer}`, english ? `Running ${what}. Release ${offer} is available (${Math.ceil(online.size / 1024)} KiB).` : `${installed}. Dostępne wydanie ${offer} (${Math.ceil(online.size / 1024)} KiB).`];
    if (offer) return ["good", (english ? `release ${offer} available` : `gotowe wydanie ${offer}`), (english ? `Running ${what}. You can install release ${offer}.` : `${installed}. Możesz zainstalować wydanie ${offer}.`)];
    return ["good", what, (english ? `Running ${what}.${connection.hub ? " No newer release on this computer." : ""}` : `${installed}${connection.hub ? ". Na tym komputerze nie ma nowszej wersji." : ""}`)];
  }
  return {
    root: part.root,
    update(d) {
      now = d;
      const u = d.update;
      const busy = ["send", "verify", "install", "check"].includes(u?.job?.step);
      const ready = u?.job?.step === "ready";
      // Also while somebody checks: without the internet for a moment, good firmware would go back.
      const trial = Boolean(u?.left) && u.job?.step !== "send";
      const [kind, short, long] = u ? describe(u) : ["off", d.firmware ? translate("tylko kablem") : translate("nie wiadomo"), translate("Ten firmware nie przyjmuje aktualizacji przez sieć. Wgraj nowszy raz, przez kabel USB.")];
      part.status(d.online || busy ? kind : "off", d.online || busy ? short : translate("nie wiadomo"));
      put(note, long);
      bar.hidden = u?.job?.step !== "send";
      if (!bar.hidden) bar.value = u.job.part;
      start.hidden = !u || busy || trial || (connection.hub && !u.offer);
      activate.hidden = !ready || trial;
      hint.hidden = ready;
      if (!connection.hub) {
        start.classList.toggle("primary", !ready);
        put(start, ready ? translate("Wybierz inny plik") : translate("Wybierz plik wydania"));
      }
      network.hidden = !u?.online || busy || trial || ready;
      install.hidden = !u?.online?.number || [7, 9].includes(u.online.state);
      daily.checked = Boolean(u?.online?.daily);
      for (const b of [daily, install, check]) enable(b, d.online && ![1, 4, 5].includes(u?.online?.state));
      keep.hidden = back.hidden = !trial;
      for (const b of [start, activate, keep, back]) enable(b, d.online);
    },
  };
}

function factsCard(...actions) {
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
    root: setting("about", translate("O sterowniku"), list, h("div.row", {}, ...actions)).root,
    update(d) {
      for (const e of d.entities) {
        if (e.kind === KIND.binary || e.flags & FLAG.diagnostic) fact(ENTITY[e.name] ?? e.name, show(e));
      }
      fact("Firmware", d.firmware || translate("brak danych"));
      fact(translate("Adres MAC"), d.mac || translate("brak danych"));
      fact(translate("Identyfikator"), d.id);
    },
  };
}

const TABS = { use: translate("Sterowanie"), pins: translate("Piny"), settings: translate("Ustawienia") };

class DevicePage {
  constructor(device) {
    this.id = device.id;
    this.shape = shape(device);
    const path = `/api/devices/${device.id}`;
    this.name = h("h1");
    this.sub = h("p.muted.small");
    const rename = h("button", { type: "button" }, translate("Zmień nazwę"));
    const reboot = h("button", { type: "button" }, translate("Uruchom ponownie"));
    const forget = h("button.danger", { type: "button" }, translate("Usuń z huba"));
    const reset = h("button.danger", { type: "button" }, translate("Ustawienia fabryczne"));
    this.online = [rename, reboot, reset];
    reboot.addEventListener("click", () => act(reboot, async () => {
      await post(`${path}/reboot`);
      toast(translate("Sterownik uruchamia się ponownie."));
    }));
    rename.addEventListener("click", () => {
      scrollTo({ top: 0 });
      this.rename(path, rename);
    });
    forget.addEventListener("click", async () => {
      const ok = await confirm(translate("Usunąć sterownik z huba?"), translate("Sterownik z ustawionym PIN-em działa dalej samodzielnie. Bez PIN-u wróci do ustawień fabrycznych. Ponowne dodanie wymaga kabla USB."), translate("Usuń z huba"));
      if (ok) act(forget, async () => {
        const r = await post(`${path}/forget`);
        if (!r.erased) toast(translate("Usunięto z huba. Sterownik był niedostępny, więc trzeba go wyczyścić przez USB."));
      });
    });

    reset.addEventListener("click", async () => {
      const ok = await confirm(translate("Przywrócić ustawienia fabryczne?"), translate("Sterownik zapomni nazwę, sieć, PIN, telefony, przyciski, linki i hub. Potem utworzy własną sieć Wi-Fi i będzie czekał na konfigurację."), translate("Przywróć"));
      if (ok) act(reset, async () => {
        await post(`${path}/reset`);
        toast((english ? `Controller restarting. ${SETUP_HINT}` : `Sterownik uruchamia się od nowa. ${SETUP_HINT}`));
      });
    });

    this.parts = [];
    const visible = device.entities.filter((e) => !(e.flags & FLAG.diagnostic));
    const of = (want, make) => visible.filter(want).map((e) => {
      const p = make(device, e);
      this.parts.push([e.id, p]);
      return p.root;
    });
    const kind = (k) => (e) => e.kind === k;
    this.links = linksRow();
    this.ways = waysRow((id) => {
      remember(id, true);
      const part = this.root.querySelector(`#setting-${id}`);
      part.open = true;
      this.choose("settings");
      part.scrollIntoView({ block: "start" });
    });
    this.addresses = addressCard();
    // Who came with the password of Bluetooth may use the device, but not change it.
    const actions = device.limited ? [] : [rename, reboot, reset, ...(connection.hub ? [forget] : [])];
    this.whole = [
      ...(device.limited ? [] : [tunnelCard(device), wifiCard(device), panelCard(device), bluetoothCard(device)]),
      lightPart(device), ...(device.limited ? [] : [updateCard(device)]), factsCard(...actions),
    ];
    const controls = of((e) => e.id >= CONTROLS, controlCard);
    // The light on the board is no pin that somebody could measure or wire up.
    const pins = of((e) => e.kind === KIND.gpio && e.name !== "led", pinRow);
    this.panels = {
      use: [
        h("div.controls", {}, ...controls),
        ...(device.limited ? [] : [addPart(device, controls.length)]),
        h("div.pair", {}, ...of(kind(KIND.sensor), sensorCard), ...of(kind(KIND.light), lightCard)),
      ],
      pins: [h("section.card.live", {},
        h("p.muted.small", {}, translate("Tu sprawdzisz pojedyncze piny. Do codziennego użycia zrób z pinu przycisk w zakładce Sterowanie.")), h("div.pins", {}, ...pins))],
      settings: [
        ...(device.limited ? [h("p.muted", {}, translate("Hasło Bluetooth pozwala tylko sterować. Ustawienia zmienia telefon zalogowany PIN-em."))] : []),
        ...of((e) => e.id === POWER_SAVE, powerCard), ...this.whole.map((p) => p.root),
      ],
    };
    const tabs = h("div.tabs", { role: "tablist", ariaLabel: translate("Części panelu") });
    for (const [id, text] of Object.entries(TABS)) {
      this.panels[id] = h("div.panel", { id: `panel-${id}`, role: "tabpanel" }, ...this.panels[id]);
      this.panels[id].setAttribute("aria-labelledby", `tab-${id}`);
      const tab = h("button", { id: `tab-${id}`, type: "button", role: "tab" }, text);
      tab.setAttribute("aria-controls", `panel-${id}`);
      tab.addEventListener("click", () => this.choose(id));
      tabs.append(tab);
    }
    tabs.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
      const ids = Object.keys(TABS);
      if (!step) return;
      this.choose(ids[(ids.indexOf(view.tab) + step + ids.length) % ids.length]);
      this.tabs.children[ids.indexOf(view.tab)].focus();
    });
    this.tabs = tabs;
    this.head = h("div", {}, this.name, this.sub);
    this.root = h("div.device", {},
      h("header.device-head", {}, this.head),
      // The hub already shows its own links to the device here.
      ...(connection.hub ? [this.links.root] : device.limited ? [] : [this.ways.root]),
      ...(device.limited ? [] : [this.addresses.root]),
      tabs, ...Object.values(this.panels));
    this.choose(view.tab);
  }

  choose(id) {
    view.tab = id;
    for (const tab of this.tabs.children) {
      const chosen = tab.id === `tab-${id}`;
      tab.ariaSelected = String(chosen);
      tab.tabIndex = chosen ? 0 : -1;
    }
    for (const [name, panel] of Object.entries(this.panels)) panel.hidden = name !== id;
  }

  rename(path, button) {
    const input = h("input", { value: this.name.textContent, maxLength: 24, ariaLabel: translate("Nazwa sterownika") });
    const save = h("button.primary", {}, translate("Zapisz"));
    const cancel = h("button", { type: "button" }, translate("Anuluj"));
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
    const seen = d.seen ? (english ? `Last seen ${new Date(d.seen).toLocaleString("en")}` : `Ostatnio widziany ${new Date(d.seen).toLocaleString(locale)}`) : translate("Jeszcze niewidziany");
    put(this.sub, d.online ? (connection.hub ? (english ? `${d.model}, connected` : `${d.model}, połączony`) : "") : d.wakes ? (english ? `Asleep until about ${clock(d.wakes)}. ${seen}` : `Śpi, obudzi się około ${clock(d.wakes)}. ${seen}`) : (english ? `Offline. ${seen}` : `Niedostępny. ${seen}`));
    this.sub.hidden = !this.sub.textContent;
    this.root.classList.toggle("offline", !d.online && !d.wakes);
    if (this.wasOnline !== d.online) for (const b of this.online) enable(b, d.online);
    this.wasOnline = d.online;
    if (connection.hub) this.links.update(d, state.hub);
    this.ways.update(d);
    this.addresses.update(d);
    for (const [id, part] of this.parts) part.update(d.entities.find((e) => e.id === id), state.now, d.online, d);
    for (const p of this.whole) p.update(d);
  }
}

const SETUP_HINT = translate("Połącz telefon z siecią Wi-Fi, której nazwa zaczyna się od „Watra-”, i otwórz http://192.168.4.1.");

/** Everything that a new device needs. Without `required` every part may stay empty. */
function setupFields(required) {
  const name = field(translate("Nazwa sterownika"), "name", { maxLength: 24, placeholder: translate("Brama") });
  const ssid = field(translate("Sieć Wi-Fi (2,4 GHz)"), "ssid", { maxLength: 32, required });
  const password = secret(translate("Hasło sieci"), "password");
  const pin = pinField(translate("PIN do panelu, co najmniej 6 znaków"), "pin", { required });
  const bluetooth = secret(translate("Hasło Bluetooth, jeśli chcesz go używać"), "bluetooth");
  return {
    all: [name, ssid, password, pin, bluetooth],
    read(form) {
      const value = Object.fromEntries(["name", "ssid", "password", "pin", "bluetooth"].map((k) => [k, form[k].value]));
      checkWifi(value.password);
      if (value.pin) checkPassword(value.pin, "PIN");
      if (value.bluetooth) checkPassword(value.bluetooth, translate("Hasło Bluetooth"));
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
    this.save = h("button.primary", {}, translate("Sprawdź i zapisz"));
    this.scan = h("button.quiet", { type: "button" }, translate("Szukaj sieci"));
    this.list = networkList((name) => {
      this.form.ssid.value = name;
      this.form.password.focus();
    });
    const [name, ssid, ...rest] = fields.all;
    this.form = h("form.card.lines", {}, name, h("div.ssid", {}, ssid, this.scan), this.list.root, ...rest, this.save);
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
      h("header.intro", {},
        h("p.kicker", {}, translate("Pierwsza konfiguracja")),
        h("h1", {}, translate("Nowy "), h("span", {}, translate("sterownik"))),
        h("p.muted", {}, translate("Wybierz domową sieć Wi-Fi i ustal PIN. Sterownik zapisze ustawienia po połączeniu z siecią."))),
      h("div.panel", {}, this.status, this.form, this.done));
    search();
  }

  update(d) {
    this.list.update(d.scan);
    const n = d.net;
    this.form.hidden = Boolean(n?.web);
    this.done.hidden = !n?.web;
    this.status.hidden = !n?.trying && !n?.failed?.ssid;
    if (n?.trying) put(this.status, translate("Sprawdzam połączenie z siecią. Sieć sterownika może na chwilę zniknąć, zostań na tej stronie."));
    else if (n?.failed?.ssid) put(this.status, (english ? `Could not connect to “${n.failed.ssid}” (${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}). Nothing saved.` : `Nie udało się połączyć z „${n.failed.ssid}”: ${WIFI_FAILURE[n.failed.detail] ?? n.failed.detail}. Nic nie zostało zapisane.`));
    enable(this.save, !n?.trying && d.online);
    if (!n?.web || this.done.childElementCount) return;
    if (location.hostname === "127.0.0.1" && n.ip === location.hostname) {
      this.done.append(h("h2", {}, translate("Gotowe, sterownik jest w sieci")),
        h("a.big", { href: location.origin }, translate("Otwórz panel symulatora")));
      return;
    }
    this.done.append(
      h("h2", {}, translate("Gotowe, sterownik jest w sieci")),
      h("p", {}, (english ? `Connect your phone to “${n.ssid}”, open this address and enter your PIN.` : `Połącz telefon z siecią „${n.ssid}”, otwórz ten adres i podaj PIN:`)),
      h("a.big", { href: `http://${n.ip}/` }, `http://${n.ip}/`),
      h("p.muted.small", {}, (english ? `You can also use http://watra-${d.id}.local/. Save the address. This setup network will disappear in two minutes.` : `Działa też http://watra-${d.id}.local/. Zapisz adres, bo ta sieć zniknie za dwie minuty.`)));
  }
}

/** The page is built again only when the device describes itself differently. */
const shape = (d) => [d.limited, ...d.entities.map((e) => `${e.id}:${e.kind}:${e.flags}`)].join();

let page = null;
let selected = null;
const cards = new Map();

function render(state) {
  if (connection.hub) renderHub(state);
  else {
    $("hub").className = "hub";
    const online = state.devices[0].online;
    if (online) $("hub").classList.add("good");
    put($("hub"), !online ? translate("Łączę ponownie…") : connection.overBluetooth() ? translate("Połączono przez Bluetooth") : translate("Połączono"));
    selected = state.devices[0].id;
  }
  renderDevice(state);
}

function renderHub({ hub, devices, found }) {
  const online = devices.filter((d) => d.online).length;
  $("hub").className = "hub";
  const asleep = devices.filter((d) => d.wakes).length;
  put($("hub"), (english ? `${online} of ${devices.length} online${asleep ? `, ${asleep} asleep` : ""} · ${BLUETOOTH[hub.bluetooth] ?? "Bluetooth stopped"}` : `${online} z ${devices.length} online${asleep ? `, ${asleep} śpi` : ""} · ${BLUETOOTH[hub.bluetooth] ?? "Bluetooth zatrzymany"}`));

  // Only what changed is drawn again. Somebody may be filling in the form of another board.
  for (const name of cards.keys()) if (!found.some((f) => f.name === name)) cards.delete(name);
  for (const f of found) {
    const key = installs(f) ? "install" : JSON.stringify(f);
    if (cards.get(f.name)?.key !== key) cards.set(f.name, { key, ...(installs(f) ? installCard(f) : { root: foundCard(f) }) });
    cards.get(f.name).update?.(f);
  }
  const roots = found.map((f) => cards.get(f.name).root);
  const shown = $("found").children;
  if (shown.length !== roots.length || roots.some((r, i) => r !== shown[i])) $("found").replaceChildren(...roots);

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
    const update = d.update?.job?.step === "send" ? translate(" · aktualizuję") : d.update?.offer ? translate(" · nowe wydanie") : "";
    put(b.children[2], up.length ? up.join(" + ") + update : d.wakes ? (english ? `asleep until about ${clock(d.wakes)}` : `śpi do około ${clock(d.wakes)}`) : translate("niedostępny"));
  });
}

function renderDevice(state) {
  const device = state.devices.find((d) => d.id === selected);
  if (!device) {
    if (page !== "empty") {
      page = "empty";
      $("device").replaceChildren(h("div.empty", {},
        h("h1", {}, translate("Podłącz pierwszy sterownik")),
        h("p", {}, translate("Podłącz ESP32-C6 kablem USB do komputera, na którym działa hub. Pojawi się tutaj, także nowe, prosto z pudełka, i stąd wgrasz na nie Watrę.")),
        h("p.muted", {}, translate("Po instalacji hub sparuje sterownik przez USB. Wi-Fi i PIN możesz ustawić później."))));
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

const INSTALL = [["check", translate("Sprawdzenie układu")], ["write", translate("Zapis Watry")], ["verify", translate("Sprawdzenie zapisu")], ["restart", translate("Uruchomienie")], ["setup", translate("Parowanie z hubem")], ["wifi", translate("Połączenie z Wi-Fi")]];

/** Whether somebody started an installation. The hub also takes a port for a moment to look at the chip. */
const installs = (f) => f.flashing && f.stage !== "probe";

/** Where an installation is. The hub knows it, so a page that was reloaded shows the same. */
function installCard(f) {
  // For screen readers, which do not notice a mark that moves down a list.
  const status = h("p.unseen", { role: "status" });
  const bar = h("progress", { max: 1, ariaLabel: translate("Postęp instalacji") });
  const part = h("span.small");
  const steps = INSTALL.map(([, text]) => h("li", {}, text));
  return {
    root: h("section.found", {}, h("h2", {}, translate("Instaluję Watrę")), h("ol.steps", {}, ...steps), h("div.meter", {}, bar, part), status, h("p.small", {}, (english ? `${f.name} · Keep the cable connected.` : `${f.name} · Nie odłączaj kabla.`))),
    update(now) {
      const at = INSTALL.findIndex(([id]) => id === now.stage);
      steps.forEach((s, i) => {
        s.className = i < at ? "done" : "";
        s.ariaCurrent = i === at ? "step" : null;
      });
      // Without Wi-Fi in the form there is no such step.
      steps.at(-1).hidden = now.stage !== "wifi";
      put(status, INSTALL[at]?.[1] ?? "");
      if (now.part == null) bar.removeAttribute("value");
      else bar.value = now.part;
      put(part, now.part == null ? "" : `${Math.round(now.part * 100)}%`);
    },
  };
}

function foundCard(f) {
  if (f.flashing || (!f.firmware && !f.hardware))
    return h("section.found", {}, h("h2", { role: "status" }, translate("Rozpoznaję układ")), h("p.small", {}, (english ? `${f.name} · Keep the cable connected.` : `${f.name} · Nie odłączaj kabla.`)));
  const pair = h("button.primary", { type: "button" }, translate("Dodaj do huba"));
  pair.addEventListener("click", () => act(pair, async () => {
    await post("/api/pair", { port: f.port });
    selected = f.id;
  }));
  const erase = h("button.danger", { type: "button" }, translate("Wyczyść sterownik"));
  erase.addEventListener("click", async () => {
    if (await confirm(translate("Wyczyścić sterownik?"), translate("Straci wszystkie ustawienia i parowanie z poprzednim hubem."), translate("Wyczyść")))
      act(erase, () => post("/api/factory-reset", { port: f.port }));
  });
  if (!f.firmware) {
    const { chip, mb, compatible, error } = f.hardware;
    const title = compatible ? translate("ESP32-C6 · do 160 MHz") : chip?.toUpperCase() ?? translate("Nieznany układ");
    return h("section.found", {}, h("h2", {}, title),
      h("p.small", {}, mb ? `${mb} MB flash · ${f.name}` : f.name),
      ...(f.failed ? [h("p.note", { role: "status" }, (english ? `Last installation failed. ${ERROR[f.failed] ?? f.failed}` : `Ostatnia instalacja nie udała się. ${ERROR[f.failed] ?? f.failed}`))] : []),
      compatible ? flashForm(f, true) : h("p", { role: "status" }, ERROR[error ?? "wrong_chip"]));
  }
  if (f.paired) return h("section.found", {}, h("h2", {}, translate("Sterownik innego huba")), h("p.small", {}, (english ? `${f.id} is paired elsewhere. Erase it to use it here.` : `${f.id} jest sparowany gdzie indziej. Możesz go wyczyścić i użyć tutaj.`)), erase);
  return h("section.found", {},
    h("h2", {}, f.new ? translate("Sterownik czeka na konfigurację") : translate("Sterownik działa samodzielnie")),
    h("p.small", {}, f.new ? (english ? `Connect your phone to “Watra-${f.id}” over Wi-Fi and open http://192.168.4.1. You can also add it to the hub and set it up here.` : `Połącz telefon z siecią Wi-Fi „Watra-${f.id}” i otwórz http://192.168.4.1. Możesz też dodać go do huba i ustawić tutaj.`)
      : (english ? `${f.id} is configured and works independently. Add it to the hub to see it here too.` : `${f.id} jest ustawiony i nie potrzebuje huba. Możesz go dodać, żeby widzieć go także tutaj.`)),
    pair, flashForm(f, f.new));
}

/** Writes our firmware. The settings are optional: the device asks for them on its own page later. */
function flashForm(f, settings) {
  const fields = setupFields(false);
  const model = h("select", { required: true },
    h("option", { value: "", disabled: true, selected: true }, translate("Wybierz model płytki")),
    ...latest.hub.boards.map(({ id, model }) => h("option", { value: id }, id === "esp32c6" ? translate("Standardowy ESP32-C6 (RGB na GPIO15)") : model)));
  const save = h(f.firmware ? "button" : "button.primary", { disabled: true }, f.firmware ? translate("Wgraj oprogramowanie ponownie") : translate("Zainstaluj Watrę"));
  model.addEventListener("change", () => enable(save, Boolean(model.value)));
  const form = h("form.lines", {},
    h("label", {}, translate("Model płytki"), model),
    ...(settings ? [h("details", {}, h("summary", {}, translate("Ustaw od razu sieć i PIN")), h("div.lines", {}, ...fields.all))] : []), save);
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    act(save, async () => {
      const value = settings ? fields.read(form) : {};
      if (value.password && !value.ssid) throw new Error(translate("Podaj nazwę sieci."));
      const board = model.value;
      if (!board || !await confirm((english ? `Install Watra on ${model.selectedOptions[0].textContent}?` : `Zainstalować Watrę na ${model.selectedOptions[0].textContent}?`),
        (english ? `Installing on ${f.name} will overwrite the firmware and may erase data. Check the board model. Watra will pair with the hub on startup.` : `Instalacja na ${f.name} nadpisze obecne oprogramowanie i może usunąć dane. Sprawdź model płytki. Po uruchomieniu Watra sparuje sterownik z hubem.`), translate("Zainstaluj"))) return;
      const r = await post("/api/flash", { port: f.port, board, ...value });
      if (r.id) selected = r.id;
      toast(!r.id ? translate("Watra uruchomiona. Zachowano dotychczasowe parowanie.")
        : r.failed ? (english ? `Installed, but network connection failed (${WIFI_FAILURE[r.failed] ?? r.failed}). Network not saved.` : `Wgrano, ale nie udało się połączyć z siecią: ${WIFI_FAILURE[r.failed] ?? r.failed}. Sieć nie została zapisana.`)
        : translate("Watra uruchomiona. Sterownik sparowany z hubem."));
    });
  });
  return form;
}

// Session.

let latest = null;

function showLogin() {
  if (radio) radio.hidden = !connection.canBluetooth || connection.overBluetooth();
  $("home").hidden = true;
  $("login").hidden = false;
  $("hub").className = "hub";
  put($("hub"), connection.hub ? translate("Wymagane logowanie") : translate("Logowanie"));
  if (!connection.hub) {
    const radio = connection.overBluetooth();
    put($("login-title"), radio ? translate("Podaj hasło Bluetooth") : translate("Podaj PIN sterownika"));
    put($("key-label"), radio ? translate("Hasło Bluetooth") : "PIN");
    $("key").classList.toggle("digits", !radio);
    $("letters").hidden = radio;
    if (radio) $("key").inputMode = "text";
    put($("login-hint"), radio ? translate("Hasło Bluetooth ustala się w panelu sterownika. Telefon zapamięta dostęp.")
      : translate("PIN ustala się przy pierwszej konfiguracji. Telefon zapamięta dostęp."));
  }
}

// Only the page of a device asks for a PIN.
if ($("letters")) digits($("key"), $("letters"));

// Only the page of a device has this button.
const radio = $("bluetooth");
if (radio) {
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
    // The other way is only of interest while this one does not work.
    if (radio) radio.hidden = !connection.canBluetooth || connection.overBluetooth() || state.devices[0].online;
    render(state);
  },
  lost(e) {
    if (radio) radio.hidden = !connection.canBluetooth || connection.overBluetooth();
    $("hub").className = "hub bad";
    if (e?.code === "module" || e?.code === "unreachable") return put($("hub"), explain(e));
    if (!navigator.onLine) return put($("hub"), english ? "Device offline" : "Brak sieci w telefonie");
    put($("hub"), (english ? `No connection to the ${connection.PEER}` : `Brak połączenia ${connection.PEER}`));
  },
  locked(e) {
    showLogin();
    if (e) toast(explain(e));
  },
});
