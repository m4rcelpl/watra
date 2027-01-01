// The connection of the front end to the hub.
//
// A device can serve the same front end by itself. It then replaces this file with
// crates/watra-panel/web/connection.js, which has the same exports.

import { translate } from "./language.js";

/** The hub knows several devices and the links to them. A device alone knows itself. */
export const hub = true;
export const canBluetooth = false;
/** For "Brak połączenia …". */
export const PEER = translate("z hubem");

/** Sends a command. An error has a `code`. */
export async function request(path, body) {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const data = await r.json().catch(() => ({}));
  if (r.status === 401) events?.close();
  if (!r.ok) throw Object.assign(new Error(data.error), { code: data.error });
  return data;
}

/** The last hour of a sensor as `[time, value]`. */
export async function measurements(device, entity) {
  const r = await fetch(`/api/devices/${device}/history/${entity}`);
  return r.ok ? r.json() : [];
}

/** Brings a release that the hub has. How it goes is part of the state. */
export const update = (device, number) => request(`/api/devices/${device}/update`, { number });

let handlers = null;
let events = null;

function start() {
  events?.close();
  events = new EventSource("/api/events");
  events.onmessage = (e) => handlers.state(JSON.parse(e.data));
  events.onerror = async () => {
    events.close();
    handlers.lost();
    const r = await fetch("/api/session").catch(() => null);
    if (r?.status === 401) handlers.locked();
    else setTimeout(start, 2000);
  };
}

/** Calls `state` after every change, `lost` when the other side is gone, `locked` without access. */
export function connect(h) {
  handlers = h;
  const key = new URLSearchParams(location.hash.slice(1)).get("key");
  if (!key) return start();
  // Out of the address bar and the history at once.
  history.replaceState(null, "", "/");
  login(key).catch((e) => handlers.locked(e));
}

export async function login(key) {
  await request("/api/login", { key });
  start();
}
