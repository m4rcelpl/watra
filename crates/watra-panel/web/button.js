// One button for one person, who has nothing but a link. It opens a gate, so it has to be quick,
// and it has to say honestly what happened.
//
// The part of the address after # never leaves the phone. It holds the key of this link, and
// stays in the address, so that a bookmark or an icon on the home screen keeps working.

import { OP, Session, http, keepPage, line, readInfo, sleep, unbase64 } from "./protocol.js";

const BUTTON = 5;
const [OFF, ON, PRESS] = [0, 1, 2];
const PERIOD = 3000;
/** Somebody who pressed and saw nothing for this long does not expect the gate to move any more. */
const PATIENCE = 5000;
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
let kept = false;
let timer = null;
let quiet = null;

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
  button.textContent = busy ? "Wysyłam…" : link.pulse ? "Naciśnij" : value === null ? "Łączenie…" : on ? "Wyłącz" : "Włącz";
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
  clearTimeout(timer);
  if (document.hidden) return;
  let pause = PERIOD;
  try {
    // In two steps, so that somebody who has already pressed goes first.
    await exclusive(open);
    const state = await exclusive(async () => {
      await open();
      return session.state();
    });
    value = state.values.get(link.id) ?? null;
    connected("good", "Połączono");
    // By itself, so that a press can go first.
    if (state.revision !== revision) await exclusive(async () => (await open(), await describe()));
    if (!kept) {
      kept = true;
      keepPage();
    }
  } catch (e) {
    value = null;
    if (e.code === "refused") refusals++;
    // The device also refuses when many call at once, so only several in a row mean anything.
    if (refusals >= 4) {
      connected("bad", "Link nie działa");
      say("bad", "Sterownik nie przyjmuje tego linku. Poproś właściciela o nowy.");
      pause = 15000;
    } else {
      connected("bad", "Brak połączenia, próbuję dalej");
      pause = 600;
    }
  }
  draw();
  clearTimeout(timer);
  timer = setTimeout(look, pause);
}

/** Sends one press. Repeats it only as long as the device cannot have done it yet. */
async function send(what) {
  const until = Date.now() + PATIENCE;
  http.giveUp(STUCK);
  while (Date.now() < until && !document.hidden) {
    let sent = false;
    try {
      const done = await exclusive(async () => {
        await open();
        // It took too long to get here, or the person has put the phone away.
        if (Date.now() >= until || document.hidden) return false;
        sent = true;
        await session.set(link.id, what);
        return true;
      });
      if (done) return "done";
    } catch (e) {
      if (e.answered) return e.code;
      if (e.code === "refused") {
        // The device does nothing that it refuses: it has forgotten the session.
        if (!sent && ++refusals >= 4) return "refused";
      } else if (sent) return "unknown";
      await sleep(300);
    }
  }
  return "late";
}

const RESULT = {
  done: ["good", "Gotowe, sterownik potwierdził."],
  unknown: ["warn", "Brak potwierdzenia. Mogło zadziałać, więc sprawdź, zanim naciśniesz znowu."],
  late: ["bad", "Nie wysłano: brak połączenia. Spróbuj ponownie."],
  stale: ["bad", "Nie wykonano: połączenie było zbyt wolne. Spróbuj ponownie."],
  refused: ["bad", "Nie wysłano. Sterownik nie przyjmuje tego linku. Poproś właściciela o nowy."],
  bad_request: ["bad", "Właściciel zmienił ten przycisk. Nic się nie stało, naciśnij ponownie."],
};

button.addEventListener("click", async () => {
  if (busy) return;
  const what = link.pulse ? PRESS : value === ON ? OFF : ON;
  busy = true;
  clearTimeout(timer);
  say("", "");
  draw();
  const result = await send(what);
  busy = false;
  if (result === "done" && !link.pulse) value = what;
  if (result === "bad_request") revision = null;
  say(...(RESULT[result] ?? ["bad", "Sterownik nie mógł tego wykonać."]));
  draw();
  look();
});

function start() {
  try {
    link = read(location.hash.slice(1));
  } catch {
    connected("bad", "Link jest niepełny");
    say("bad", "Otwórz cały link, który przysłał Ci właściciel.");
    return;
  }
  session = new Session(http, link.key);
  $("hint").hidden = navigator.standalone || matchMedia("(display-mode: standalone)").matches;
  draw();
  look();
  const wake = () => document.hidden || busy || look();
  document.addEventListener("visibilitychange", wake);
  addEventListener("online", wake);
}
addEventListener("hashchange", () => location.reload());
start();
