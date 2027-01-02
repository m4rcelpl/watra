// One button for one person, who has nothing but a link. It opens a gate, so it has to be quick,
// and it has to say honestly what happened.
//
// The part of the address after # never leaves the phone. It holds the key of this link, and
// stays in the address, so that a bookmark or an icon on the home screen keeps working.

import { translate } from "./language.js";
import { OP, Press, Session, http, line, protect, readInfo, sleep, unbase64 } from "./protocol.js";

const BUTTON = 5;
const [OFF, ON, PRESS] = [0, 1, 2];
const PERIOD = 3000;
/** Phones often lose an answer while they change the network. A press does not wait for that. */
const STUCK = 1500;

const $ = (id) => document.getElementById(id);
const button = $("press");
const exclusive = line();

let link = null;
let session = null;
let value = null;
let revision = null;
let busy = false;
let refusals = 0;
let timer = null;
let quiet = null;
/** Only the newest look at the device goes on. */
let generation = 0;

function read(text) {
  const bytes = unbase64(text);
  if (bytes.length < 67) throw new RangeError();
  return { key: bytes.slice(0, 64), id: bytes[64], pulse: bytes[65] === 1, name: new TextDecoder().decode(bytes.subarray(66)) };
}

function connected(kind, text) {
  $("link").className = `chip ${kind}`;
  $("link").lastElementChild.textContent = text;
}
function say(kind, text) {
  clearTimeout(quiet);
  $("result").className = `result ${kind}`;
  $("result").textContent = text;
  if (kind === "good") quiet = setTimeout(() => ($("result").textContent = ""), 6000);
}
function draw() {
  $("name").textContent = document.title = link.name;
  const on = value === ON;
  button.classList.toggle("on", on);
  // A switch needs to know its state first, or the press would do the opposite of what is shown.
  button.disabled = busy || (!link.pulse && value === null);
  if (link.pulse) button.removeAttribute("aria-pressed");
  else button.ariaPressed = String(on);
  button.textContent = busy ? translate("Wysyłam…") : link.pulse ? translate("Naciśnij") : value === null ? translate("Łączenie…") : on ? translate("Wyłącz") : translate("Włącz");
}

async function open() {
  if (!session.works) await session.open();
  refusals = 0;
}

async function describe() {
  const info = readInfo(await session.ask(OP.info));
  const own = info.entities.find((e) => e.id === link.id);
  if (own) [link.name, link.pulse, revision] = [own.name, own.kind === BUTTON, info.revision];
}

async function look() {
  const mine = ++generation;
  clearTimeout(timer);
  if (document.hidden || busy) return;
  let pause = PERIOD;
  try {
    // In two steps, so that somebody who has already pressed goes first.
    await exclusive(open);
    if (mine !== generation) return;
    const state = await exclusive(async () => {
      await open();
      return session.state();
    });
    if (mine !== generation) return;
    connected("good", translate("Połączono"));
    // By itself, so that a press can go first.
    if (state.revision !== revision) await exclusive(async () => (await open(), await describe()));
    if (mine !== generation) return;
    // Not earlier: a tap does the opposite of the value, so the label has to change with it.
    value = state.values.get(link.id) ?? null;
  } catch (e) {
    if (mine !== generation) return;
    value = null;
    if (e.code === "refused") refusals++;
    // The device also refuses when many call at once, so only several in a row mean anything.
    if (refusals >= 4) {
      connected("bad", translate("Link nie działa"));
      say("bad", translate("Sterownik nie przyjmuje tego linku. Poproś właściciela o nowy."));
      pause = 15000;
    } else {
      connected("bad", e.code === "module" ? translate("Nie udało się wczytać modułu komunikacji.")
        : e.code === "unreachable" ? translate("Cloudflare nie ma teraz połączenia ze sterownikiem.")
        : translate("Brak połączenia, próbuję dalej"));
      pause = 600;
    }
  }
  if (mine !== generation) return;
  draw();
  timer = setTimeout(look, pause);
}

/** Sends one press. Tries again only as long as nothing has left the phone. */
async function send(what, press) {
  http.giveUp(STUCK);
  while (press.left) {
    try {
      await exclusive(async () => {
        await open();
        await session.set(link.id, what, press);
      });
      return "done";
    } catch (e) {
      if (e.sent) return "unknown";
      if (e.code in RESULT && e.code !== "refused") return e.code;
      if (e.code === "refused" && ++refusals >= 4) return "refused";
      await sleep(300);
    }
  }
  return "expired";
}

const RESULT = {
  done: ["good", translate("Gotowe, sterownik potwierdził.")],
  unknown: ["warn", translate("Brak potwierdzenia. Mogło zadziałać, więc sprawdź, zanim naciśniesz znowu.")],
  expired: ["bad", translate("Nie wysłano, więc nic się nie stało. Naciśnij ponownie.")],
  stale: ["bad", translate("Nie wykonano: połączenie było zbyt wolne. Spróbuj ponownie.")],
  failed: ["bad", translate("Sterownik nie mógł tego wykonać.")],
  refused: ["bad", translate("Nie wysłano. Sterownik nie przyjmuje tego linku. Poproś właściciela o nowy.")],
  bad_request: ["bad", translate("Właściciel zmienił ten przycisk. Nic się nie stało, naciśnij ponownie.")],
};

button.addEventListener("click", async () => {
  if (busy) return;
  const what = link.pulse ? PRESS : value === ON ? OFF : ON;
  busy = true;
  $("change-link").disabled = true;
  generation++;
  clearTimeout(timer);
  say("", "");
  draw();
  const result = await protect(() => send(what, new Press()));
  busy = false;
  $("change-link").disabled = false;
  if (result === "done" && !link.pulse) value = what;
  if (result === "bad_request") revision = null;
  say(...RESULT[result]);
  draw();
  look();
});

const standalone = navigator.standalone || matchMedia("(display-mode: standalone)").matches;
const saved = "watra-button";
function activate() {
  generation++;
  clearTimeout(timer);
  $("change-link").hidden = true;
  $("application").open = false;
  button.hidden = true;
  $("activate").hidden = false;
  connected("", translate("Przycisk"));
  $("activate").onsubmit = (event) => {
    event.preventDefault();
    try {
      const url = new URL($("shared").value.trim());
      if (url.origin !== location.origin || url.pathname !== "/przycisk") throw Error();
      read(url.hash.slice(1));
      localStorage.setItem(saved, url.hash.slice(1));
      location.reload();
    } catch (e) {
      say("bad", e instanceof DOMException ? translate("Nie udało się zapisać linku na tym urządzeniu.")
        : translate("Otwórz cały link, który przysłał Ci właściciel."));
    }
  };
}

function start() {
  $("application").dataset.started = "true";
  try {
    // Only an installed app may reuse a link explicitly saved there. A normal visit never changes it.
    link = read(location.hash.slice(1) || (standalone && localStorage.getItem(saved)));
  } catch {
    if (standalone && !location.hash) return activate();
    connected("bad", translate("Link jest niepełny"));
    say("bad", translate("Otwórz cały link, który przysłał Ci właściciel."));
    return;
  }
  if (standalone && !location.hash) {
    $("change-link").hidden = false;
    $("change-link").onclick = activate;
  }
  session = new Session(http, link.key);
  $("hint").hidden = standalone;
  draw();
  look();
  const wake = () => document.hidden || button.hidden || busy || look();
  document.addEventListener("visibilitychange", wake);
  addEventListener("online", wake);
}
addEventListener("hashchange", () => location.reload());
start();
