// The connection of the front end to the device that serves it, without a hub.
//
// Same exports as web/connection.js. HTTP and Bluetooth carry only sealed packets of the Watra
// protocol, so neither the network nor another page can read or forge anything. The cryptography
// is the code of the firmware, compiled to WebAssembly.

export const hub = false;
export const PEER = "ze sterownikiem";

const PACKET = { login: 5, proof: 7, refused: 9, ask: 10 };
const MSG = { request: 1, response: 2 };
const OP = {
  info: 1, set: 3, identify: 4, name: 5, "wifi-scan": 6, wifi: 7, reboot: 9, state: 12, tunnel: 13,
  pin: 14, bluetooth: 15, net: 16, setup: 17, reset: 18, history: 19,
};
const STATUS = ["ok", "bad_request", "unsupported", "stale", "failed"];
const POWER_SAVE = 7;
const UNKNOWN = -(2 ** 31);
const STORAGE = "watra-key";
/** The key for the password of Bluetooth. It works only there, and only to use the device. */
const BLUETOOTH_STORAGE = "watra-key-bluetooth";
/** Every new device has this address, so whatever is stored for it can be read by the next one. */
const SHARED = location.hostname === "192.168.4.1";
const PERIOD = 1000;

const fail = (code, more = {}) => Object.assign(new Error(code), { code, ...more });
const random = (n) => crypto.getRandomValues(new Uint8Array(n));

const wasm = (async () => {
  const r = await fetch("/protocol.wasm");
  const { instance } = await WebAssembly.instantiate(await r.arrayBuffer());
  return instance.exports;
})();
// Whoever needs it learns about a failure. Until then it is not an error of its own.
wasm.catch(() => {});

/** Runs one function of the protocol: bytes in, bytes out. Null means refused. */
async function run(name, input) {
  const x = await wasm;
  const at = x.buffer();
  const memory = () => new Uint8Array(x.memory.buffer);
  memory().set(input, at);
  const length = x[name](input.length);
  return length ? memory().slice(at, at + length) : null;
}

const join = (...parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  parts.reduce((at, p) => (out.set(p, at), at + p.length), 0);
  return out;
};
/** `[length][bytes]` for each of them. */
const fields = (...parts) => join(...parts.flatMap((p) => {
  const bytes = typeof p === "string" ? new TextEncoder().encode(p) : p;
  if (bytes.length > 255) throw fail("bad_request");
  return [[bytes.length], bytes];
}));

class Reader {
  constructor(bytes) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.at = 0;
  }
  get empty() {
    return this.at === this.view.byteLength;
  }
  u8() {
    return this.view.getUint8(this.at++);
  }
  i32() {
    this.at += 4;
    return this.view.getInt32(this.at - 4, true);
  }
  bytes(n) {
    this.at += n;
    return new Uint8Array(this.view.buffer, this.view.byteOffset + this.at - n, n);
  }
  text() {
    return new TextDecoder().decode(this.bytes(this.u8()));
  }
}

const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0"));
const unbase64 = (text) => Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));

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
    localStorage.setItem(where, btoa(String.fromCharCode(...bytes)));
  } catch {}
}

// Ways to the device. Each takes one packet and returns the answer.

const http = {
  async exchange(packet) {
    const r = await fetch("/packet", { method: "POST", body: packet, cache: "no-store", signal: AbortSignal.timeout(4000) });
    if (r.status === 403) throw fail("refused");
    if (!r.ok) throw fail("failed");
    return new Uint8Array(await r.arrayBuffer());
  },
};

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
/** Whether the key is the one that only works over Bluetooth. */
let limited = false;
let ready = false;
let last = 0;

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
  [key, ready, limited] = [join(secret, device), false, way !== http];
  if (password) store(limited ? BLUETOOTH_STORAGE : STORAGE, key);
}

async function handshake() {
  ready = false;
  const hello = await run("hello", join(key, random(36)));
  if (!hello || !(await run("answer", await way.exchange(hello)))) throw fail("refused");
  [ready, last] = [true, 0];
}

/** Sends one request. After any failure the session is given up, so a late packet is worthless. */
async function ask(op, args = []) {
  const id = new Uint8Array(8);
  new DataView(id.buffer).setUint32(0, ++last, true);
  const sealed = await run("seal", join([MSG.request], id, [op], args));
  ready = false;
  const plain = await run("open", await way.exchange(sealed));
  if (!plain || plain[0] !== MSG.response || id.some((b, i) => plain[1 + i] !== b)) throw fail("failed");
  ready = true;
  if (plain[9]) throw fail(STATUS[plain[9]] ?? "failed");
  return new Reader(plain.subarray(10));
}

// The device takes requests in order, so they go one by one.
let queue = Promise.resolve();
function exclusive(work) {
  const result = queue.then(work);
  queue = result.catch(() => {});
  return result;
}

let device = null;
let handlers = null;
let timer = null;
let refusals = 0;
let generation = 0;
/** Settings change seldom, so they are not part of every round. */
let rounds = 0;

async function describe() {
  const r = await ask(OP.info);
  const [name, model, firmware] = [r.text(), r.text(), r.text()];
  const mac = hex(r.bytes(6)).join(":").toUpperCase();
  const entities = Array.from({ length: r.u8() }, () => (
    { id: r.u8(), kind: r.u8(), unit: r.u8(), flags: r.u8(), name: r.text(), value: null }));
  // Only the hub may change this one: a sleeping device has no panel.
  const visible = entities.filter((e) => e.id !== POWER_SAVE);
  device = {
    links: [], net: null, scan: null, ...device,
    id: hex(await run("identify", key.subarray(32))).join(""),
    name, model, firmware, mac, online: true, seen: null, wakes: null, power_save: null,
    entities: visible, limited,
  };
}

async function settings() {
  const r = await ask(OP.net);
  const net = { state: r.u8(), ip: r.bytes(4).join("."), ssid: r.text(), detail: r.text(), web: r.u8() !== 0 };
  net.tunnel = { state: r.u8(), domain: r.text(), detail: r.text() };
  [net.bluetooth, net.trying] = [r.u8() !== 0, r.u8() !== 0];
  net.failed = { ssid: r.text(), detail: r.text() };
  device.net = net;
  device.scan = r.empty ? null : Array.from({ length: r.u8() }, () => (
    { rssi: (r.u8() << 24) >> 24, secured: r.u8() !== 0, ssid: r.text() }));
}

async function refresh() {
  if (!ready) {
    await handshake();
    await describe();
    rounds = 0;
  }
  const r = await ask(OP.state);
  for (let n = r.u8(); n > 0; n--) {
    const [id, value] = [r.u8(), r.i32()];
    const e = device.entities.find((x) => x.id === id);
    if (e) e.value = value === UNKNOWN ? null : value;
  }
  if (rounds++ % 3 === 0 || device.net?.trying) await settings();
  [device.online, device.seen] = [true, Date.now()];
}

function show() {
  handlers.state({ now: Date.now(), devices: [device], found: [] });
}

async function tick(mine) {
  clearTimeout(timer);
  // Nobody looks, so let the radio rest.
  if (mine !== generation || document.hidden) return;
  let pause = PERIOD;
  try {
    await exclusive(refresh);
    refusals = 0;
    if (mine === generation) show();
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
      return again();
    }
    pause = refused ? 300 + Math.random() * 300 : 2000;
    // Without a description there is nothing to show yet.
    if (device?.entities) {
      device.online = false;
      show();
    }
    if (!refusals) handlers.lost();
  }
  if (mine === generation) timer = setTimeout(tick, pause, mine);
}
const again = () => tick(++generation);

/** Asks who is there. A new device lets everybody in, any other one wants the PIN. */
async function begin() {
  const mine = ++generation;
  [ready, refusals] = [false, 0];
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
    if (e.code) return handlers.locked(e);
    handlers.lost();
    timer = setTimeout(begin, 2000);
  }
}

document.addEventListener("visibilitychange", () => {
  if (handlers && key && !document.hidden) again();
});

export function connect(h) {
  handlers = h;
  if ("serviceWorker" in navigator) navigator.serviceWorker.register("/offline.js").catch(() => {});
  key = load(STORAGE);
  if (key) again();
  else begin();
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
  ready = false;
  if (!key) [key, limited] = [load(BLUETOOTH_STORAGE), true];
  if (key) again();
  else handlers.locked();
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

function set({ entity, value }) {
  const args = new DataView(new ArrayBuffer(5));
  args.setUint8(0, entity);
  args.setInt32(1, value, true);
  return new Uint8Array(args.buffer);
}

const ARGS = {
  set,
  tunnel,
  name: (b) => fields(b.name),
  wifi: (b) => fields(b.ssid, b.password),
  pin: (b) => fields(b.pin),
  bluetooth: (b) => fields(b.password),
  setup: (b) => fields(b.name, b.ssid, b.password, b.pin, b.bluetooth),
};

export async function request(path, body) {
  const what = path.split("/").at(-1);
  await exclusive(async () => {
    // Not repeated by itself: a lost answer does not mean that nothing happened.
    if (!ready) throw fail("offline");
    await ask(OP[what], ARGS[what]?.(body));
    if (what === "name") device.name = body.name;
    rounds = 0;
  });
  again();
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
      if (!ready || device?.id !== id || !active()) throw fail("offline");
      return ask(OP.history, args);
    });
    const end = r.i32() >>> 0;
    const next = r.i32() >>> 0;
    if (!end || (cursor && cursor !== end) || next >= end || (next && r.empty)) throw fail("failed");
    while (!r.empty && age < minutes) {
      const v = r.u8() | (r.u8() << 8);
      if (v !== 65535) points.push([now - age * 60000, (v & 32767) - 10000, !!(v & 32768)]);
      age++;
    }
    cursor = next;
  } while (cursor && age < minutes);
  return points.reverse();
}
