// The protocol of Watra for the pages that a device serves by itself.
//
// HTTP and Bluetooth carry only sealed packets, so neither the network nor another page can read
// or forge anything. The cryptography is the code of the firmware, compiled to WebAssembly.

const MAX_PACKET = 1200;
const MSG = { request: 1, response: 2 };
export const OP = {
  info: 1, set: 3, identify: 4, name: 5, "wifi-scan": 6, wifi: 7, reboot: 9, state: 12, tunnel: 13,
  pin: 14, bluetooth: 15, net: 16, setup: 17, reset: 18, history: 19, control: 20, share: 21, controls: 22, update: 23,
  apple: 24,
};
const STATUS = ["ok", "bad_request", "unsupported", "stale", "failed"];
/** The device forgets a session after 10 s of silence. Before that a new one is the faster way. */
const QUIET = 7500;
/** Somebody who pressed and saw nothing for this long expects nothing any more. The device takes at
 *  most 6 s. */
const PATIENCE = 5000;

export const fail = (code, more = {}) => Object.assign(new Error(code), { code, ...more });
export const random = (n) => crypto.getRandomValues(new Uint8Array(n));

let wasm = null;
/** Asked for once. A bad moment of the network must not last until somebody reloads the page. */
const load = () => (wasm ??= (async () => {
  const r = await fetch("/protocol.bin");
  if (!r.ok) throw fail(r.status >= 502 ? "unreachable" : "module");
  const { instance } = await WebAssembly.instantiate(await r.arrayBuffer());
  return instance.exports;
})().catch((e) => {
  wasm = null;
  if (e.code === "module" || e instanceof WebAssembly.CompileError || e instanceof WebAssembly.LinkError) {
    dispatchEvent(new Event("watra-damaged"));
    throw fail("module");
  }
  throw e;
}));
// Whoever needs it learns about a failure. Until then it is not an error of its own.
load().catch(() => {});

/** Runs one function of the protocol: bytes in, bytes out. Null means refused. */
export async function run(name, input) {
  // Longer than any packet of ours, the login page of a hotel for example. It would not fit.
  if (input.length > MAX_PACKET) return null;
  const x = await load();
  const at = x.buffer();
  const memory = () => new Uint8Array(x.memory.buffer);
  memory().set(input, at);
  const length = x[name](input.length);
  return length ? memory().slice(at, at + length) : null;
}

export const join = (...parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  parts.reduce((at, p) => (out.set(p, at), at + p.length), 0);
  return out;
};
/** `[length][bytes]` for each of them. */
export const fields = (...parts) => join(...parts.flatMap((p) => {
  const bytes = typeof p === "string" ? new TextEncoder().encode(p) : p;
  if (bytes.length > 255) throw fail("bad_request");
  return [[bytes.length], bytes];
}));

export class Reader {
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
  u16() {
    return this.u8() | (this.u8() << 8);
  }
  i32() {
    this.at += 4;
    return this.view.getInt32(this.at - 4, true);
  }
  u32() {
    return this.i32() >>> 0;
  }
  bytes(n) {
    this.at += n;
    return new Uint8Array(this.view.buffer, this.view.byteOffset + this.at - n, n);
  }
  text() {
    return new TextDecoder().decode(this.bytes(this.u8()));
  }
}

export const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0"));
export const unhex = (text) => Uint8Array.from(text.match(/../g) ?? [], (b) => parseInt(b, 16));
export const base64 = (bytes) => btoa(String.fromCharCode(...bytes));
export const unbase64 = (text) => Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));

/** Takes one packet to the device and returns the answer. */
export const http = {
  async exchange(packet, batch = false) {
    const stop = new AbortController();
    this.current = { stop, since: Date.now() };
    const timer = setTimeout(() => stop.abort(fail("late")), 4000);
    try {
      const r = await fetch(batch ? "/packets" : "/packet", { method: "POST", body: packet, cache: "no-store", signal: stop.signal });
      if (r.status === 403) throw fail("refused");
      // Cloudflare answers for a device that it cannot reach.
      if (r.status >= 502) throw fail("unreachable");
      if (!r.ok) throw fail("failed");
      return new Uint8Array(await r.arrayBuffer());
    } finally {
      clearTimeout(timer);
      this.current = null;
    }
  },
  /** Does not wait any longer for an answer that is already late by this much. */
  giveUp(after) {
    if (this.current && Date.now() - this.current.since > after) this.current.stop.abort(fail("late"));
  },
};

/** Entities, and what the device calls itself. */
export function readInfo(r) {
  const [name, model, firmware] = [r.text(), r.text(), r.text()];
  const mac = hex(r.bytes(6)).join(":").toUpperCase();
  const entities = Array.from({ length: r.u8() }, () => (
    { id: r.u8(), kind: r.u8(), unit: r.u8(), flags: r.u8(), name: r.text(), value: null }));
  return { name, model, firmware, mac, entities, revision: r.u8() };
}

let hides = 0;
document.addEventListener("visibilitychange", () => (hides += document.hidden));

/** Somebody pressed just now. It is worthless when the time is over, or the page was put away. */
export class Press {
  constructor() {
    [this.end, this.hides] = [Date.now() + PATIENCE, hides];
  }
  get left() {
    return document.hidden || this.hides !== hides ? 0 : Math.max(0, this.end - Date.now());
  }
}

export class Session {
  /** `key` is our secret and the public key of the device, 32 bytes each. */
  constructor(way, key) {
    [this.way, this.key] = [way, key];
    this.close();
  }

  close() {
    this.ready = false;
  }
  /** Whether the device still knows this session. */
  get works() {
    return this.ready && Date.now() - this.heard < QUIET;
  }

  async open() {
    this.close();
    const hello = await run("hello", join(this.key, random(36)));
    if (!hello) throw fail("refused");
    const clock = await run("answer", await this.way.exchange(hello));
    if (!clock) throw fail("refused");
    [this.ready, this.last] = [true, 0];
    this.sync(new Reader(clock).i32());
  }

  /** What the clock of the device says now, a little too early rather than too late. */
  get clock() {
    return this.device + Date.now() - this.heard;
  }
  sync(device) {
    [this.device, this.heard] = [device >>> 0, Date.now()];
  }

  /** Sends one request. After any failure the session is given up. An error with `sent` means that the
   *  device may have done it: anybody on the way can say no, or lose the answer. */
  async ask(op, args = [], ...more) {
    this.close();
    // In a batch each WRITE keeps its own authenticated request id and session counter.
    const id = new Uint8Array(8);
    const packets = [];
    for (const body of [args, ...more]) {
      new DataView(id.buffer).setUint32(0, ++this.last, true);
      const packet = await run("seal", join([MSG.request], id, [op], body));
      if (!packet) throw fail("bad_request");
      packets.push(packet);
    }
    let plain;
    try {
      const reply = more.length ? await this.way.exchange(join(...packets), true) : await this.way.exchange(packets[0]);
      plain = await run("open", reply);
      if (!plain || plain[0] !== MSG.response || id.some((b, i) => plain[1 + i] !== b)) throw fail("failed");
    } catch (e) {
      throw fail(e.code ?? "late", { sent: true });
    }
    this.ready = true;
    // Only the device can have said this, and it did not do what we asked for.
    if (plain[9]) throw fail(STATUS[plain[9]] ?? "failed");
    this.device += Date.now() - this.heard;
    this.heard = Date.now();
    return new Reader(plain.subarray(10));
  }

  /** The values of all entities, by number, and the revision of the description. */
  async state() {
    const r = await this.ask(OP.state);
    const values = new Map(Array.from({ length: r.u8() }, () => [r.u8(), r.i32()]));
    this.sync(r.i32());
    return { values, revision: r.u8() };
  }

  async set(entity, value, press) {
    if (!press.left) throw fail("expired");
    const args = new DataView(new ArrayBuffer(9));
    args.setUint8(0, entity);
    args.setInt32(1, value, true);
    args.setUint32(5, this.clock + press.left, true);
    return this.ask(OP.set, new Uint8Array(args.buffer));
  }
}

/** Runs work one after another: the device takes requests in order. */
export function line() {
  let queue = Promise.resolve();
  return (work) => {
    const result = queue.then(work);
    queue = result.catch(() => {});
    return result;
  };
}

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

// Reloading during a command loses its result. A firmware transfer can outlive the initiating click.
export async function protect(work) {
  dispatchEvent(new CustomEvent("watra-busy", { detail: 1 }));
  try {
    return await work();
  } finally {
    dispatchEvent(new CustomEvent("watra-busy", { detail: -1 }));
  }
}
