// The connection of the front end to the device that serves it, without a hub.
//
// Same exports as web/connection.js.

import { translate } from "./language.js";
import {
  OP, Press, Reader, Session, base64, fail, fields, hex, http, join, line, protect, random, readInfo, run, sleep, unbase64, unhex,
} from "./protocol.js";

export const hub = false;
export const PEER = translate("ze sterownikiem");

const PACKET = { login: 5, proof: 7, refused: 9, ask: 10 };
const POWER_SAVE = 7;
const UNKNOWN = -(2 ** 31);
const STORAGE = "watra-key";
/** The key for the password of Bluetooth. It works only there, and only to use the device. */
const BLUETOOTH_STORAGE = "watra-key-bluetooth";
/** Every new device has this address, so whatever is stored for it can be read by the next one. */
const SHARED = location.hostname === "192.168.4.1";
const PERIOD = 1000;
/** After a failure the pause grows from here. */
const [RETRY, RETRY_MOST] = [300, 2000];

// The key: our secret and the public key of the device, 32 bytes each. The device gives it for
// the PIN, once. Private windows may refuse to store it, then it lasts until the page is closed.
// The key for a first setup always does: the device forgets it soon, and a page that is opened
// again has to ask whether the device is still new.

function load(where) {
  try {
    const bytes = unbase64(localStorage.getItem(where));
    return bytes.length === 64 ? bytes : null;
  } catch {
    return null;
  }
}
function store(where, bytes) {
  if (SHARED) return;
  try {
    localStorage.setItem(where, base64(bytes));
  } catch {}
}

const uuid = (n) => `77617472-610${n}-4b1d-8e5a-2f0c9d3ab7e1`;
/** Every browser and phone takes a piece of this size. */
const PIECE = 180;
const [FIRST, LAST, SEQUENCE] = [0x80, 0x40, 0x3f];

class Bluetooth {
  constructor(peer) {
    this.peer = peer;
    this.parts = [];
    this.waiting = null;
  }
  async open() {
    if (this.peer.gatt.connected && this.rx) return;
    const service = await (await this.peer.gatt.connect()).getPrimaryService(uuid(1));
    this.rx = await service.getCharacteristic(uuid(2));
    const tx = await service.getCharacteristic(uuid(3));
    tx.addEventListener("characteristicvaluechanged", (e) => this.piece(e.target.value));
    await tx.startNotifications();
  }
  piece(view) {
    const head = view.getUint8(0);
    if (head & FIRST) this.parts = [];
    // A piece got lost, so the whole packet is.
    if ((head & SEQUENCE) !== this.parts.length) return;
    this.parts.push(new Uint8Array(view.buffer, view.byteOffset + 1, view.byteLength - 1).slice());
    if (head & LAST) this.waiting?.(join(...this.parts));
  }
  async exchange(packet) {
    await this.open();
    const answer = new Promise((done, failed) => {
      this.waiting = done;
      setTimeout(() => failed(fail("silent")), 4000);
    });
    // Nobody may be listening yet when it fails.
    answer.catch(() => {});
    const count = Math.ceil(packet.length / PIECE);
    for (let i = 0; i < count; i++) {
      const head = i | (i ? 0 : FIRST) | (i + 1 === count ? LAST : 0);
      await this.rx.writeValueWithoutResponse(join([head], packet.subarray(i * PIECE, (i + 1) * PIECE)));
    }
    return answer;
  }
}

/** Browsers allow it only on a page with HTTPS, and Safari never. */
export const canBluetooth = Boolean(navigator.bluetooth);

let way = http;
let key = null;
let session = null;
/** Whether the key is the one that only works over Bluetooth. */
let limited = false;

/** Proves that we know the password and leaves a new key of ours in the device. */
async function register(password) {
  const [secret, number] = [random(32), random(4)];
  const point = await run("login", join(random(32), new TextEncoder().encode(password)));
  const ask = async (kind, body) => {
    const a = await way.exchange(join([kind], number, body));
    if (a[0] === PACKET.refused) throw fail("wrong_pin", { seconds: new Reader(a.subarray(1)).i32() });
    return a.subarray(5);
  };
  const proof = await run("prove", join(secret, await ask(PACKET.login, point)));
  if (!proof) throw fail("refused");
  const device = await run("finish", await ask(PACKET.proof, proof));
  // It did not know the password: this is somebody else.
  if (!device) throw fail("impostor");
  [key, limited] = [join(secret, device), way !== http];
  session = new Session(way, key);
  if (password) store(limited ? BLUETOOTH_STORAGE : STORAGE, key);
}

const exclusive = line();

let device = null;
let handlers = null;
let timer = null;
let refusals = 0;
let failures = 0;
let generation = 0;
/** Settings change seldom, so they are not part of every round. */
let rounds = 0;

/** A new session, if the last one is over. */
async function open() {
  if (!session.works) await session.open();
}

async function describe() {
  const info = readInfo(await session.ask(OP.info));
  // Only the hub may change this one: a sleeping device has no panel.
  info.entities = info.entities.filter((e) => e.id !== POWER_SAVE);
  device = {
    links: [], net: null, scan: null, ...device,
    id: hex(await run("identify", key.subarray(32))).join(""),
    ...info, online: true, seen: null, wakes: null, power_save: null, limited,
  };
}

async function settings() {
  const r = await session.ask(OP.net);
  const net = { state: r.u8(), ip: r.bytes(4).join("."), ssid: r.text(), detail: r.text(), web: r.u8() !== 0 };
  net.tunnel = { state: r.u8(), domain: r.text(), detail: r.text() };
  [net.bluetooth, net.trying] = [r.u8() !== 0, r.u8() !== 0];
  net.failed = { ssid: r.text(), detail: r.text() };
  device.net = net;
  device.scan = r.empty ? null : Array.from({ length: r.u8() }, () => (
    { rssi: (r.u8() << 24) >> 24, secured: r.u8() !== 0, ssid: r.text() }));
  if (!limited && !device.new) await updates();
}

/** The steps of an update, and why the device refuses one. */
const STEP = { begin: 1, write: 2, install: 3, confirm: 4, check: 5, daily: 6, download: 7, verify: 8 };
const REFUSAL = ["not_signed", "other_model", "old_release", "too_big", "busy", "on_trial", "out_of_turn", "damaged", "failed"];
/** The signed beginning of a file, and the pieces of the image after it. */
const [HEAD, CHUNK] = [128, 1024];
/** How long an update may stand still, for example while the phone sleeps. */
const STILL = 10 * 60_000;
/** The device takes the old firmware back after 10 minutes. */
const TRIAL = 12 * 60_000;
const u32 = (...numbers) => new Uint8Array(new Uint32Array(numbers).buffer);

/** The update that this page brings, or how it ended. */
let job = null;

/** Asks about updates, or takes one step. A refusal is an error with the `report`. */
async function updates(...args) {
  const r = await session.ask(OP.update, ...args);
  const refusal = r.u8();
  const report = { left: r.u16(), running: r.u32(), coming: r.u32(), received: r.u32() };
  const online = r.empty ? null : { daily: Boolean(r.u8()), state: r.u8(), number: r.u32(), size: r.u32() };
  report.online = online;
  device.update = { running: report.running, left: report.left, offer: online?.number || null, online };
  if (job?.step === "ready" && (report.coming !== job.number || report.received !== job.size)) {
    job = { ...job, step: "failed", error: "staged_file_lost" };
  }
  if (refusal) throw fail(REFUSAL[refusal - 1] ?? "failed", { report });
  return report;
}

/** One step between the other requests, so that a button still works meanwhile. */
const take = (...args) => exclusive(async () => {
  await openAgain();
  return updates(...args);
});

/** Sends the file. After every break the device says where to go on. */
async function send(number, bytes) {
  const begin = [join([STEP.begin], bytes.subarray(0, HEAD))];
  const image = bytes.subarray(HEAD);
  const hash = bytes.slice(32, 64);
  // Only the local HTTP server streams batches. The tunnel and Bluetooth take single packets.
  let batch = location.protocol === "http:" ? 16 : 1;
  let args = begin;
  let moved = Date.now();
  while (Date.now() - moved < STILL) {
    try {
      const r = await take(...args);
      if (args[0][0] === STEP.verify) return hash;
      if (r.coming !== number || r.received > image.length) throw fail("updating", { report: r });
      if (r.received !== job.received) moved = Date.now();
      job.received = r.received;
      job.part = r.received / image.length;
      if (r.received === image.length) {
        job.step = "verify";
        args = [join([STEP.verify], u32(number), hash)];
        show();
      } else {
        const full = Math.floor((image.length - r.received) / CHUNK);
        const count = way === http ? Math.max(1, Math.min(batch, full)) : 1;
        args = Array.from({ length: count }, (_, i) => {
          const at = r.received + i * CHUNK;
          return join([STEP.write], u32(number, at), image.subarray(at, at + CHUNK));
        });
      }
    } catch (e) {
      if (e.report && e.code !== "busy" && !(e.code === "out_of_turn" && args[0][0] === STEP.write)) throw e;
      // Shorten the next batch on a slow link. A refusal inside a batch needs a single retry
      // at the confirmed offset so we can see the original reason.
      if (args.length > 1 && e.code !== "busy") batch = e.report ? 1 : batch / 2;
      if (e.code === "unsupported" || e.code === "bad_request") throw e;
      // Repeating BEGIN resumes this exact signed file even if a reply was lost.
      if (e.code !== "busy" && args[0][0] !== STEP.verify) args = begin;
      await sleep(500);
    }
  }
  throw fail("lost");
}

/** Keeps the new firmware when everything works that worked before. */
async function prove(number, before) {
  // It restarts a moment after its answer. Until then the old one still talks.
  await sleep(3000);
  const start = Date.now();
  while (Date.now() - start < TRIAL) {
    let r = null;
    try {
      r = await take();
      if (r.running === number && r.left && (await exclusive(async () => (await settings(), works()))).every((on, i) => on || !before[i]))
        r = await take(join([STEP.confirm], u32(number)));
    } catch (e) {
      if (e.report && e.code !== "busy") throw e;
    }
    // INSTALL clears the transfer before rebooting. A staged image never started a trial.
    if (r && r.running !== number) throw fail(r.coming === number ? "failed" : "went_back");
    if (r && !r.left) return;
    await sleep(1000);
  }
  throw fail("lost");
}
/** Whether Wi-Fi works, and the way from the internet. */
const works = () => [device.net?.state === 2, device.net?.tunnel.state === 2];

async function download(number) {
  await take(join([STEP.download], u32(number)));
  let moved = Date.now();
  while (Date.now() - moved < STILL) {
    await sleep(600);
    let r;
    try {
      r = await take();
    } catch (e) {
      if (e.report || e.code === "refused") throw e;
      continue;
    }
    // A restart can win the race with the reply to INSTALL.
    if (r.running === number) return;
    if (r.online?.state === 0) throw fail("download_restarted");
    if (r.online?.state === 7) throw fail("download_failed");
    if (r.online?.state === 9) throw fail("download_memory");
    if (r.online?.number !== number || ![4, 5, 6].includes(r.online.state)) throw fail("failed");
    const part = r.coming === number ? r.received / r.online.size : 0;
    if (part > job.part) moved = Date.now();
    job.part = part;
    if (r.online.state !== 6) continue;
    if (job.part !== 1) throw fail("updating");
    try {
      await take(join([STEP.install], u32(number)));
      return;
    } catch (e) {
      if (e.report && e.code !== "busy") throw e;
    }
  }
  throw fail("lost");
}

/** Brings a release from a file. How it goes is part of the state, so this returns at once. */
export async function update(id, file) {
  if (job && !job.over) throw fail("updating");
  if (typeof file === "number") return runUpdate(file, () => download(file));
  const bytes = new Uint8Array(await file.arrayBuffer());
  // The device checks the signature. This only keeps the number of some other file off the screen.
  if (bytes.length <= HEAD || new TextDecoder().decode(bytes.subarray(0, 8)) !== "WATRAFW1") throw fail("not_signed");
  const [number, size] = [24, 28].map((at) => new DataView(bytes.buffer).getUint32(at, true));
  // The device would wait for the rest of half a file.
  if (size !== bytes.length - HEAD) throw fail("not_signed");
  if (job && !job.over) throw fail("updating");
  return runUpdate(number, () => send(number, bytes), size);
}

export function installFile() {
  if (job?.step !== "ready") throw fail("staged_file_lost");
  const { number, hash } = job;
  return runUpdate(number, async () => {
    try {
      await take(join([STEP.install], u32(number), hash));
    } catch (e) {
      if (e.code === "out_of_turn") throw fail("staged_file_lost");
      // A restart may cut off the reply. Check the running version without retrying INSTALL.
      if (e.report || e.code === "unsupported" || e.code === "bad_request") throw e;
    }
  }, 0, "install");
}

async function runUpdate(number, transfer, size = 0, step = "send") {
  job = { number, size, received: 0, part: 0, step, error: null, over: false };
  show();
  // A phone that falls asleep only makes a pause, but a long one.
  let awake;
  protect(async () => {
    awake = await navigator.wakeLock?.request("screen").catch(() => null);
    if (size) {
      job.hash = await transfer();
      job.step = "ready";
      return;
    }
    // Check the previous connections just before installation, even after a long pause.
    const before = await exclusive(async () => (await openAgain(), await settings(), works()));
    await transfer();
    job.step = "check";
    show();
    await prove(number, before);
    job.step = "done";
    dispatchEvent(new Event("watra-update"));
  }).catch((e) => ([job.step, job.error] = ["failed", e.code ?? "failed"])).finally(() => {
    job.over = true;
    awake?.release();
    show();
    rounds = 0;
    again();
  });
}

async function refresh() {
  await open();
  if (!device?.entities) await describe();
  let state = await session.state();
  if (state.revision !== device.revision) {
    await describe();
    state = await session.state();
  }
  for (const e of device.entities) {
    const value = state.values.get(e.id) ?? UNKNOWN;
    e.value = value === UNKNOWN ? null : value;
  }
  [device.online, device.seen] = [true, Date.now()];
}

function show() {
  const update = device.update && { ...device.update, job };
  handlers.state({ now: Date.now(), devices: [{ ...device, update }], found: [] });
}

async function tick(mine) {
  clearTimeout(timer);
  // Nobody looks, so let the radio rest.
  if (mine !== generation || document.hidden) return;
  let pause = PERIOD;
  try {
    await exclusive(refresh);
    [refusals, failures] = [0, 0];
    if (mine === generation) show();
    // What can be used comes first, the settings after that.
    if (rounds++ % 3 === 0 || device.net?.trying) {
      await exclusive(settings);
      if (mine === generation) show();
    }
  } catch (e) {
    if (mine !== generation) return;
    // The device takes a few handshakes a second, so one refusal says nothing about the key. Over
    // Bluetooth it says nothing at all instead of refusing.
    const refused = e.code === "refused" || e.code === "silent";
    refusals = refused ? refusals + 1 : 0;
    if (refusals >= (e.code === "silent" ? 2 : 4)) {
      // The PIN has changed, but the password of Bluetooth may still be the same.
      const other = way !== http && !limited && load(BLUETOOTH_STORAGE);
      if (!other) return begin();
      [key, limited, refusals] = [other, true, 0];
      session = new Session(way, key);
      return again();
    }
    pause = refused ? 300 + Math.random() * 300 : Math.min(RETRY * 2 ** failures++, RETRY_MOST);
    // Without a description there is nothing to show yet.
    if (device?.entities) {
      device.online = false;
      show();
    }
    if (!refusals) handlers.lost(e);
  }
  if (mine === generation) timer = setTimeout(tick, pause, mine);
}
const again = () => tick(++generation);

/** Asks who is there. A new device lets everybody in, any other one wants the PIN. */
async function begin() {
  const mine = ++generation;
  refusals = 0;
  try {
    const about = await exclusive(() => way.exchange(new Uint8Array([PACKET.ask])));
    if (mine !== generation) return;
    // A new device is only on its own network. Anywhere else somebody pretends to be one.
    if (about[5] && way === http && location.protocol === "http:") {
      await exclusive(() => register(""));
      device = { new: true };
      return again();
    }
    handlers.locked();
  } catch (e) {
    if (mine !== generation) return;
    // Bluetooth is off for phones, or this is not a device of ours.
    if (e.code && !["late", "unreachable"].includes(e.code)) return handlers.locked(e);
    handlers.lost(e);
    timer = setTimeout(begin, 2000);
  }
}

const wake = () => {
  if (handlers && key && !document.hidden) again();
};
document.addEventListener("visibilitychange", wake);
addEventListener("online", wake);

export function connect(h) {
  document.getElementById("application").dataset.started = "true";
  handlers = h;
  key = load(STORAGE);
  if (!key) return begin();
  session = new Session(way, key);
  again();
}

/** The PIN, or over Bluetooth its own password. */
export async function login(password) {
  await exclusive(() => register(password));
  [device, refusals] = [null, 0];
  again();
}

/** From now on everything goes over Bluetooth. The browser asks which device. */
export async function useBluetooth() {
  const peer = await navigator.bluetooth.requestDevice({ filters: [{ services: [uuid(1)] }] });
  way = new Bluetooth(peer);
  if (!key) [key, limited] = [load(BLUETOOTH_STORAGE), true];
  if (!key) return handlers.locked();
  session = new Session(way, key);
  again();
}
export const overBluetooth = () => way !== http;

/** Reads the token of Cloudflare: base64 of JSON. People copy it with the command around it. */
function tunnel({ domain, token }) {
  if (!token) return [];
  try {
    const t = JSON.parse(new TextDecoder().decode(unbase64(token.trim().split(/\s+/).at(-1))));
    const id = t.t.replaceAll("-", "").match(/../g).map((b) => parseInt(b, 16));
    if (id.length !== 16) throw new Error();
    const name = domain.trim().toLowerCase().replace(/^https:\/\//, "").replace(/\/$/, "");
    return join(fields(name, t.a, unbase64(t.s)), id);
  } catch {
    throw fail("wrong_token");
  }
}

const ARGS = {
  tunnel,
  name: (b) => fields(b.name),
  wifi: (b) => fields(b.ssid, b.password),
  pin: (b) => fields(b.pin),
  bluetooth: (b) => fields(b.password),
  setup: (b) => fields(b.name, b.ssid, b.password, b.pin, b.bluetooth),
  control: (b) => join([b.id, b.pin, b.inverted ? 1 : 0, b.pulse & 255, b.pulse >> 8], fields(b.name)),
  "control-remove": (b) => [b.id],
  unshare: (b) => unhex(b.id),
  "apple-set": (b) => [b.control],
};
/** Those that have another name here than in the protocol. */
const SAME = { "control-remove": "control", unshare: "share", "apple-set": "apple" };
/** Those that only ask, so they change nothing. */
const READS = ["controls", "apple"];

function readControls(r) {
  const controls = Array.from({ length: r.u8() }, () => (
    { id: r.u8(), pin: r.u8(), inverted: r.u8() !== 0, pulse: r.u16(), name: r.text() }));
  const links = Array.from({ length: r.u8() }, () => ({ id: hex(r.bytes(4)).join(""), control: r.u8(), name: r.text() }));
  return { controls, links };
}

/** Makes a key for one more person. The device learns only the public half. A link without HTTPS can be read
 *  on the way, so its key works only at home. */
async function share({ control, name, home }) {
  const secret = random(32);
  await session.ask(OP.share, join(await run("public", secret), [control], fields(name), home ? [1] : []));
  return { key: hex(join(secret, key.subarray(32))).join("") };
}

/** The device takes a few handshakes a second, so one refusal may be only bad luck. */
async function openAgain() {
  try {
    await open();
  } catch (e) {
    if (e.code !== "refused") throw e;
    await sleep(300);
    await open();
  }
}

export const request = (path, body) => protect(() => perform(path, body));

async function perform(path, body) {
  const what = path.split("/").at(-1);
  const press = new Press();
  const result = await exclusive(async () => {
    if (!session || !device) throw fail("offline");
    try {
      await openAgain();
    } catch (e) {
      throw e.code === "refused" ? fail("offline") : e;
    }
    // Never repeated by itself: a lost answer does not mean that nothing happened.
    try {
      if (what === "set") return void (await session.set(body.entity, body.value, press));
      if (what === "share") return await share(body);
      if (what === "update-check") {
        await updates([STEP.check]);
        if (job?.over) job = null;
        return;
      }
      if (what === "update-daily") return void (await updates([STEP.daily, Number(body.on)]));
      if (what === "update-keep") return void (await updates(join([STEP.confirm], u32(device.update.running))));
      const answer = await session.ask(OP[SAME[what] ?? what], ARGS[what]?.(body));
      if (what === "controls") return readControls(answer);
      if (SAME[what] === "apple" || what === "apple")
        return { control: answer.u8(), people: answer.u8(), code: answer.text(), link: answer.text() };
    } catch (e) {
      throw e.sent && !READS.includes(what) ? fail("unsure") : e;
    }
    rounds = 0;
  });
  if (!READS.includes(what)) again();
  return result;
}

/** Each page runs separately so commands and state updates can get through. */
export async function measurements(id, entity, minutes = 60, active = () => true) {
  if (limited || entity !== 1 || device?.new) return [];
  let cursor = 0;
  let age = 0;
  const points = [];
  const now = Date.now();
  do {
    const args = new Uint8Array(4);
    new DataView(args.buffer).setUint32(0, cursor, true);
    const r = await exclusive(() => {
      if (!session?.works || device?.id !== id || !active()) throw fail("offline");
      return session.ask(OP.history, args);
    });
    const end = r.i32() >>> 0;
    const next = r.i32() >>> 0;
    if (!end || (cursor && cursor !== end) || next >= end || (next && r.empty)) throw fail("failed");
    while (!r.empty && age < minutes) {
      const v = r.u16();
      if (v !== 65535) points.push([now - age * 60000, (v & 32767) - 10000, !!(v & 32768)]);
      age++;
    }
    cursor = next;
  } while (cursor && age < minutes);
  return points.reverse();
}
