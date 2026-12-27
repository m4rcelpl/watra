// The connection of the front end to the device that serves it, without a hub.
//
// Same exports as web/connection.js. HTTP carries only sealed packets of the Watra protocol,
// so neither the network nor another page can read or forge anything. The cryptography is
// the code of the firmware, compiled to WebAssembly.

export const full = false;
export const PEER = "ze sterownikiem";

const MSG = { request: 1, response: 2 };
const OP = { info: 1, set: 3, identify: 4, state: 12 };
const STATUS = ["ok", "bad_request", "unsupported", "stale", "failed"];
const POWER_SAVE = 7;
const UNKNOWN = -(2 ** 31);
const STORAGE = "watra-key";
const PERIOD = 1000;

const fail = (code) => Object.assign(new Error(code), { code });

const wasm = (async () => {
  const r = await fetch("/protocol.wasm");
  const { instance } = await WebAssembly.instantiate(await r.arrayBuffer());
  return instance.exports;
})();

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

class Reader {
  constructor(bytes) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.at = 0;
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

// The key: our secret and the public key of the device, 32 bytes each.

function decodeKey(text) {
  const base64 = text.trim().split("#").at(-1).replaceAll("-", "+").replaceAll("_", "/");
  try {
    const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
    return bytes.length === 64 ? bytes : null;
  } catch {
    return null;
  }
}

// Private windows may refuse to store anything. The panel works there until it is closed.
function load() {
  try {
    return localStorage.getItem(STORAGE);
  } catch {
    return null;
  }
}
function store(text) {
  try {
    if (text) localStorage.setItem(STORAGE, text);
    else localStorage.removeItem(STORAGE);
  } catch {}
}

let key = null;
let ready = false;
let last = 0;

async function exchange(packet) {
  const r = await fetch("/packet", { method: "POST", body: packet, cache: "no-store", signal: AbortSignal.timeout(4000) });
  if (r.status === 403) throw fail("refused");
  if (!r.ok) throw fail("failed");
  return new Uint8Array(await r.arrayBuffer());
}

async function handshake() {
  ready = false;
  const hello = await run("hello", join(key, crypto.getRandomValues(new Uint8Array(36))));
  if (!hello || !(await run("answer", await exchange(hello)))) throw fail("refused");
  [ready, last] = [true, 0];
}

/** Sends one request. After any failure the session is given up, so a late packet is worthless. */
async function ask(op, args = []) {
  const id = new Uint8Array(8);
  new DataView(id.buffer).setUint32(0, ++last, true);
  const sealed = await run("seal", join([MSG.request], id, [op], args));
  ready = false;
  const plain = await run("open", await exchange(sealed));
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

async function describe() {
  const r = await ask(OP.info);
  const [name, model, firmware] = [r.text(), r.text(), r.text()];
  const mac = hex(r.bytes(6)).join(":").toUpperCase();
  const entities = Array.from({ length: r.u8() }, () => (
    { id: r.u8(), kind: r.u8(), unit: r.u8(), flags: r.u8(), name: r.text(), value: null }));
  device = {
    id: hex(await run("identify", key.subarray(32))).join(""),
    name, model, firmware, mac, online: true, seen: null, wakes: null, power_save: null,
    links: [], net: null, scan: null,
    // Only the hub may change this one.
    entities: entities.filter((e) => e.id !== POWER_SAVE),
  };
}

async function refresh() {
  if (!ready) {
    await handshake();
    await describe();
  }
  const r = await ask(OP.state);
  for (let n = r.u8(); n > 0; n--) {
    const [id, value] = [r.u8(), r.i32()];
    const e = device.entities.find((x) => x.id === id);
    if (e) e.value = value === UNKNOWN ? null : value;
  }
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
    // The device takes a few handshakes a second, so one refusal says nothing about the key.
    refusals = e.code === "refused" ? refusals + 1 : 0;
    if (refusals >= 4) return handlers.locked();
    pause = refusals ? 300 + Math.random() * 300 : 2000;
    if (device) {
      device.online = false;
      show();
    }
    if (!refusals) handlers.lost();
  }
  if (mine === generation) timer = setTimeout(tick, pause, mine);
}
const again = () => tick(++generation);

document.addEventListener("visibilitychange", () => {
  if (handlers && key && !document.hidden) again();
});

export function connect(h) {
  handlers = h;
  const link = location.hash.slice(1);
  if (link) {
    // Out of the address bar and the history at once.
    history.replaceState(null, "", "/");
    if (decodeKey(link)) store(link);
  }
  key = decodeKey(link) ?? decodeKey(load() ?? "");
  if (key) again();
  else handlers.locked();
}

export async function login(text) {
  const fresh = decodeKey(text);
  if (!fresh) throw fail("wrong_key");
  store(text.trim().split("#").at(-1));
  [key, ready, device, refusals] = [fresh, false, null, 0];
  again();
}

export async function request(path, body) {
  const what = path.split("/").at(-1);
  await exclusive(async () => {
    // Not repeated by itself: a lost answer does not mean that nothing happened.
    if (!ready) throw fail("offline");
    if (what === "identify") return ask(OP.identify);
    const args = new DataView(new ArrayBuffer(5));
    args.setUint8(0, body.entity);
    args.setInt32(1, body.value, true);
    return ask(OP.set, new Uint8Array(args.buffer));
  });
  again();
}

/** The device remembers no measurements, so the chart starts now. */
export const measurements = async () => [];
