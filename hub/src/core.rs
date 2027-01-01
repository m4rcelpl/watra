//! Devices, their links, and the choice between them.
//!
//! All state sits behind one lock. Transports call [`Hub::receive`], a timer calls
//! [`Hub::tick`], the API calls the rest.
//!
//! Redundancy: every link that works keeps its own encrypted session all the time. A request
//! goes out on the best one. If the answer is late, the same request goes out on the next
//! one, and the device executes it only once.

use crate::{
    json::Json,
    map,
    store::{Saved, Store, hex, random, unhex},
};
use std::{
    collections::{HashMap, VecDeque},
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        Condvar, Mutex, MutexGuard,
        mpsc::{Receiver, Sender, SyncSender, channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use watra_proto::{
    Link, MAX_PACKET, UDP_PORT,
    codec::{Reader, Writer},
    crypto::{Rejected, device_id},
    msg::{self, Kind, NetState, Op, Status, UNKNOWN, update::Report},
    noise::{self, Initiator, Keypair},
    packet::{self, PairInfo},
    session::{Session, session_id},
};

const PING: Duration = Duration::from_secs(2);
const LINK_TIMEOUT: Duration = Duration::from_millis(6500);
const RENEW: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_millis(400);
const ATTEMPTS: u32 = 12;
/// A Watra device answers on the cable at once, and starts in two seconds.
const SILENT: Duration = Duration::from_secs(5);
/// Somebody waits for the answer to a request. One that could not go out for this long is not sent any more: to the
/// device it would look new, and a gate would move when nobody expects it.
const PATIENCE: Duration = Duration::from_secs(3);
const HISTORY_STEP_MS: u64 = 5_000;
const HISTORY_MS: u64 = 3_600_000;
/// A sleeping device may come back this much too early or too late: its clock is not exact, and
/// joining the network takes a while.
const WAKE_EARLY_MS: u64 = 10_000;
const WAKE_LATE_MS: u64 = 60_000;

pub type BleId = [u8; 16];

/// What the hub sends to the Bluetooth helper.
pub enum BleCommand {
    Connect(BleId),
    Disconnect(BleId),
    Send(BleId, Vec<u8>),
}

/// Where a packet came from, and where to send the answer.
#[derive(Clone, PartialEq, Debug)]
pub enum Path {
    /// Index of an open port.
    Usb(u64),
    Udp(SocketAddr),
    Ble(BleId),
}

impl Path {
    fn link(&self) -> Link {
        match self {
            Path::Usb(_) => Link::Usb,
            Path::Udp(_) => Link::Wifi,
            Path::Ble(_) => Link::Ble,
        }
    }
}

struct Port {
    id: u64,
    name: String,
    tx: SyncSender<Vec<u8>>,
    info: Option<PairInfo>,
    asked: Option<Instant>,
    /// When a Watra device was last heard here, or had no time yet to say anything.
    heard: Instant,
    /// Nobody answers: an ESP without our firmware.
    silent: bool,
}

struct Handshake {
    session: u32,
    state: Initiator,
}

#[derive(Default)]
struct LinkState {
    path: Option<Path>,
    session: Option<Session>,
    since: Option<Instant>,
    handshake: Option<Handshake>,
    last_hello: Option<Instant>,
    /// Hellos in a row without an answer.
    failures: u32,
    last_rx: Option<Instant>,
    last_ping: Option<Instant>,
    rtt_ms: Option<u32>,
}

struct Request {
    op: Op,
    args: Vec<u8>,
    /// Nobody waits for the answers that the hub wants by itself.
    reply: Option<Sender<Result<Vec<u8>, String>>>,
    since: Instant,
}

struct InFlight {
    id: u64,
    request: Request,
    attempts: u32,
    sent: Option<Instant>,
}

#[derive(Clone)]
struct EntityInfo {
    id: u8,
    kind: u8,
    unit: u8,
    flags: u8,
    name: String,
}

struct Network {
    state: u8,
    ip: [u8; 4],
    ssid: String,
    detail: String,
    /// Whether the device serves its own web panel. None for firmware that cannot.
    web: Option<bool>,
    /// Whether phones may use Bluetooth. None for firmware that cannot let them.
    bluetooth: Option<bool>,
    /// The device tries a new network, and keeps it only if it works.
    trying: bool,
    /// The last one that did not work, and why.
    failed: (String, String),
    /// The way to that panel from the internet: state, domain, and what went wrong.
    tunnel: Option<(u8, String, String)>,
}

struct Device {
    saved: Saved,
    id: [u8; 4],
    model: String,
    firmware: String,
    mac: String,
    entities: Vec<EntityInfo>,
    values: HashMap<u8, i32>,
    seq: u32,
    /// What the clock of the device said, and when we learned that.
    clock: Option<(u32, Instant)>,
    /// Of the description that we have.
    revision: u8,
    history: HashMap<u8, VecDeque<(u64, i32)>>,
    net: Option<Network>,
    scan: Option<Json>,
    links: [LinkState; 3],
    queue: VecDeque<Request>,
    in_flight: Option<InFlight>,
    seen: Option<u64>,
    /// The device said that it sleeps until then.
    wakes: Option<u64>,
    /// Power saving that the user chose while the device could not hear it.
    power_save: Option<i32>,
    /// What it said last about updates, and when. None for firmware that knows none.
    update: Option<(Report, Instant)>,
    /// The update that runs, or how the last one ended.
    job: Option<Job>,
}

/// An update on its way to a device.
struct Job {
    number: u32,
    size: usize,
    received: u32,
    /// The new firmware is there, and has to prove itself.
    checks: bool,
    result: Option<Result<(), String>>,
}

/// Where an installation is, and how much of this step is done, if that is known.
type Stage = (&'static str, Option<f64>);

struct Inner {
    keys: Keypair,
    store: Store,
    devices: Vec<Device>,
    ports: Vec<Port>,
    /// Names of ports that are being identified or installed on.
    flashing: HashMap<String, Stage>,
    /// Why the last installation on a port failed, for a page that was opened or reloaded meanwhile.
    failed: HashMap<String, String>,
    detected: HashMap<String, Json>,
    next_port: u64,
    udp: Option<UdpSocket>,
    ble: Option<Sender<BleCommand>>,
    ble_state: &'static str,
    ble_names: HashMap<BleId, [u8; 4]>,
    clock: Clock,
    /// Models and numbers of the releases that are here.
    releases: Vec<(String, u32)>,
    version: u64,
}

pub struct Hub {
    inner: Mutex<Inner>,
    changed: Condvar,
}

pub fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Numbers hellos and requests with milliseconds. A device refuses a number that is not new, and
/// tells from it how old a request is. So the numbers always grow, and keep pace with time even
/// when somebody sets the clock of this computer back.
struct Clock {
    last: u64,
    /// The latest time that the computer said, and when. Time goes on from here if it is set back.
    said: (u64, Instant),
}

impl Clock {
    fn next(&mut self, unix: u64, now: Instant) -> u64 {
        let steady = self.said.0 + now.duration_since(self.said.1).as_millis() as u64;
        if unix > steady {
            self.said = (unix, now);
        }
        // Several numbers in one millisecond run ahead only until time catches up.
        self.last = unix.max(steady).max(self.last + 1);
        self.last
    }
}

/// Reads the token of Cloudflare: base64 of JSON with the account, the secret and the number of
/// the tunnel. People copy it together with the command for cloudflared, so take the last word.
fn tunnel_args(domain: &str, token: &str) -> Option<Vec<u8>> {
    let domain = domain.trim().trim_start_matches("https://").trim_end_matches('/').to_lowercase();
    let json = Json::parse(&String::from_utf8(unbase64(token.split_whitespace().last()?)?).ok()?)?;
    let id = unhex::<16>(&json.get("t").str()?.replace('-', ""))?;
    let mut args = vec![0; 400];
    let mut w = Writer::new(&mut args);
    w.bytes(domain.as_bytes()).bytes(json.get("a").str()?.as_bytes()).bytes(&unbase64(json.get("s").str()?)?).raw(&id);
    let len = w.finish().ok()?;
    args.truncate(len);
    Some(args)
}

fn controls(r: &mut Reader) -> Result<Json, Rejected> {
    let (mut controls, mut links) = (Vec::new(), Vec::new());
    for _ in 0..r.u8()? {
        let (id, pin, inverted) = (r.u8()?, r.u8()?, r.u8()? != 0);
        let pulse = i32::from(u16::from_le_bytes(r.array()?));
        controls.push(map! { "id": id, "pin": pin, "inverted": inverted, "pulse": pulse, "name": r.str()? });
    }
    for _ in 0..r.u8()? {
        links.push(map! { "id": hex(&r.array::<4>()?), "control": r.u8()?, "name": r.str()? });
    }
    Ok(map! { "controls": controls, "links": links })
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        (bits, n) = (bits << 6 | u32::from(six), n + 6);
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

fn older(t: Option<Instant>, d: Duration) -> bool {
    t.is_none_or(|t| t.elapsed() >= d)
}

impl Hub {
    pub fn new(store: Store) -> std::io::Result<Self> {
        let devices = store.devices()?;
        Self::with_devices(store, devices)
    }

    /// Watra Flash gives its own hints where the devices are.
    pub fn with_devices(store: Store, devices: Vec<Saved>) -> std::io::Result<Self> {
        let devices = devices.into_iter().map(Device::new).collect();
        Ok(Self {
            inner: Mutex::new(Inner {
                keys: store.identity()?,
                store,
                devices,
                ports: Vec::new(),
                flashing: HashMap::new(),
                failed: HashMap::new(),
                detected: HashMap::new(),
                next_port: 0,
                udp: None,
                ble: None,
                ble_state: "off",
                ble_names: HashMap::new(),
                clock: Clock { last: 0, said: (0, Instant::now()) },
                releases: Vec::new(),
                version: 1,
            }),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` and wakes the front ends.
    fn update<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.lock();
        let out = f(&mut inner);
        inner.version += 1;
        self.changed.notify_all();
        out
    }

    // Transports.

    pub fn set_udp(&self, socket: UdpSocket) {
        self.lock().udp = Some(socket);
    }

    pub fn set_ble(&self, tx: Option<Sender<BleCommand>>, state: &'static str) {
        self.update(|i| {
            if tx.is_none() {
                i.ble_names.clear();
                for d in &mut i.devices {
                    d.links[Link::Ble as usize] = LinkState::default();
                }
            }
            i.ble = tx;
            i.ble_state = state;
        });
    }

    pub fn set_ble_state(&self, state: &'static str) {
        self.update(|i| i.ble_state = state);
    }

    pub fn port_opened(&self, name: &str, tx: SyncSender<Vec<u8>>) -> u64 {
        self.update(|i| {
            i.next_port += 1;
            let heard = Instant::now();
            i.ports.push(Port {
                id: i.next_port,
                name: name.into(),
                tx,
                info: None,
                asked: None,
                heard,
                silent: false,
            });
            i.next_port
        })
    }

    pub fn port_closed(&self, id: u64) {
        self.update(|i| {
            if let Some(port) = i.ports.iter().find(|p| p.id == id) {
                i.detected.remove(&port.name);
                // Our own tools close the port too. Only a pulled cable makes the failure old news.
                if !i.flashing.contains_key(&port.name) {
                    i.failed.remove(&port.name);
                }
            }
            i.ports.retain(|p| p.id != id);
            i.path_lost(&Path::Usb(id));
        });
    }

    /// A Bluetooth device with our service was seen. Connect if it is one of ours.
    pub fn ble_found(&self, peer: BleId, name: &str) {
        let id = name.strip_prefix("Watra-").and_then(unhex::<4>);
        let mut i = self.lock();
        // Anybody can take the name of a device. While the real one talks to us, nobody else has to be asked.
        if let (Some(id), Some(tx)) = (id, &i.ble)
            && i.devices.iter().any(|d| d.id == id && !d.has_other_peer(peer))
        {
            let _ = tx.send(BleCommand::Connect(peer));
            i.ble_names.insert(peer, id);
        }
    }

    pub fn ble_ready(&self, peer: BleId) {
        self.update(|i| {
            let Some(id) = i.ble_names.get(&peer).copied() else { return };
            if let Some(d) = i.devices.iter_mut().find(|d| d.id == id) {
                if d.has_other_peer(peer) {
                    if let Some(tx) = &i.ble {
                        let _ = tx.send(BleCommand::Disconnect(peer));
                    }
                    return;
                }
                d.links[Link::Ble as usize] = LinkState { path: Some(Path::Ble(peer)), ..Default::default() };
            }
        });
    }

    pub fn ble_gone(&self, peer: BleId) {
        self.update(|i| {
            i.ble_names.remove(&peer);
            i.path_lost(&Path::Ble(peer));
        });
    }

    /// Handles one packet from any transport.
    pub fn receive(&self, from: Path, packet: &mut [u8]) {
        let mut inner = self.lock();
        let version = inner.version;
        // Rejected packets are dropped without a trace on purpose.
        let _ = inner.receive(from, packet);
        if inner.version != version {
            self.changed.notify_all();
        }
    }

    pub fn tick(&self) {
        let mut inner = self.lock();
        let version = inner.version;
        inner.tick();
        if inner.version != version {
            self.changed.notify_all();
        }
    }

    // API.

    /// Waits until something is newer than `seen`, and returns the whole state.
    pub fn wait(&self, seen: u64, timeout: Duration) -> Option<(u64, String)> {
        let inner = self.lock();
        let (inner, _) =
            self.changed.wait_timeout_while(inner, timeout, |i| i.version <= seen).unwrap_or_else(|e| e.into_inner());
        (inner.version > seen).then(|| (inner.version, inner.snapshot().to_string()))
    }

    pub fn history(&self, device: &str, entity: u8) -> Json {
        let inner = self.lock();
        let points = inner.device(device).and_then(|d| d.history.get(&entity));
        points.into_iter().flatten().map(|(t, v)| Json::List(vec![(*t).into(), (*v).into()])).collect::<Vec<_>>().into()
    }

    /// Sends a request and waits for the answer.
    pub fn request(&self, device: &str, op: Op, args: Vec<u8>) -> Result<Vec<u8>, String> {
        let answer: Receiver<_> = {
            let mut inner = self.lock();
            let d = inner.device_mut(device).ok_or("unknown_device")?;
            if d.active().is_none() {
                // Kept only for this switch. Anything else could surprise if it ran hours later.
                if let (Op::Set, [msg::POWER_SAVE, value @ ..]) = (op, &args[..]) {
                    d.power_save = Some(Reader(value).i32().map_err(|_| "bad_request")?);
                    inner.version += 1;
                    self.changed.notify_all();
                    return Ok(Vec::new());
                }
                return Err(if d.wakes.is_some() { "asleep" } else { "offline" }.into());
            }
            if d.queue.len() > 16 {
                return Err("busy".into());
            }
            let mut args = args;
            if let (Op::Set, Some((clock, at))) = (op, d.clock) {
                // A command that got stuck here or on the way must not surprise anybody later.
                let until = at.elapsed().as_millis() as u32 + msg::PRESS_MS - 500;
                args.extend(clock.wrapping_add(until).to_le_bytes());
            }
            let (tx, rx) = channel();
            d.queue.push_back(Request { op, args, reply: Some(tx), since: Instant::now() });
            inner.tick();
            rx
        };
        answer.recv_timeout(Duration::from_secs(8)).unwrap_or_else(|_| Err("timeout".into()))
    }

    pub fn rename(&self, device: &str, name: &str) -> Result<(), String> {
        self.texts(device, Op::Rename, &[name])?;
        self.update(|i| {
            if let Some(d) = i.device_mut(device) {
                d.saved.name = name.into();
            }
            i.save()
        })
    }

    /// A request whose arguments are texts.
    pub fn texts(&self, device: &str, op: Op, texts: &[&str]) -> Result<(), String> {
        let mut args = vec![0; 256];
        let mut w = Writer::new(&mut args);
        for t in texts {
            w.bytes(t.as_bytes());
        }
        let len = w.finish().map_err(|_| "bad_request")?;
        args.truncate(len);
        self.request(device, op, args).map(|_| ())
    }

    /// Lets the web panel of a device out to the internet through Cloudflare Tunnel, or with an
    /// empty token no more. The token goes to the device and is not kept here.
    pub fn tunnel(&self, device: &str, domain: &str, token: &str) -> Result<(), String> {
        let args = if token.is_empty() { Vec::new() } else { tunnel_args(domain, token).ok_or("wrong_token")? };
        self.request(device, Op::Tunnel, args).map(|_| ())
    }

    /// The buttons of a device and the links to them.
    pub fn controls(&self, device: &str) -> Result<Json, String> {
        let data = self.request(device, Op::Controls, Vec::new())?;
        controls(&mut Reader(&data)).map_err(|_| "failed".into())
    }

    /// Shows a control in Apple Home, with 0 none, and with None only asks. Returns what the owner has to
    /// see.
    pub fn apple(&self, device: &str, control: Option<u8>) -> Result<Json, String> {
        let data = self.request(device, Op::Apple, control.into_iter().collect())?;
        let read =
            |r: &mut Reader| Ok(map! { "control": r.u8()?, "people": r.u8()?, "code": r.str()?, "link": r.str()? });
        read(&mut Reader(&data)).map_err(|_: Rejected| "failed".into())
    }

    /// Lets one more person use one control. Returns what the link has to carry: a new secret, which
    /// is kept nowhere else, and the key of the device. The link leads to the address at home, without HTTPS, so
    /// its key works only there.
    pub fn share(&self, device: &str, control: u8, name: &str) -> Result<Vec<u8>, String> {
        let theirs = self.lock().device(device).ok_or("unknown_device")?.saved.public;
        let secret = random();
        let mut args = Keypair::from_secret(secret).public.to_vec();
        args.extend([control, u8::try_from(name.len()).map_err(|_| "bad_request")?]);
        args.extend(name.as_bytes());
        match self.request(device, Op::Share, [&args[..], &[1]].concat()) {
            // Older firmware does not know the last byte. There every link works from everywhere.
            Err(e) if e == "bad_request" => self.request(device, Op::Share, args)?,
            other => other?,
        };
        Ok([secret, theirs].concat())
    }

    pub fn clear_scan(&self, device: &str) {
        self.update(|i| {
            if let Some(d) = i.device_mut(device) {
                d.scan = None;
            }
        });
    }

    /// Pairs the device on a USB port with this hub.
    pub fn pair(&self, port: u64) -> Result<(), String> {
        {
            let inner = self.lock();
            let p = inner.ports.iter().find(|p| p.id == port).ok_or("unknown_port")?;
            if p.info.ok_or("not_ready")?.paired {
                return Err("already_paired".into());
            }
            let mut set = vec![packet::PAIR_SET];
            set.extend(inner.keys.public);
            p.tx.try_send(set).map_err(|_| "busy")?;
        }
        // The device answers with its new state, which `receive` notices.
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            let mut inner = self.lock();
            let Some(info) = inner.ports.iter().find(|p| p.id == port).and_then(|p| p.info) else { break };
            if info.paired {
                inner.devices.retain(|d| d.saved.public != info.public);
                inner.devices.push(Device::new(Saved { public: info.public, name: String::new(), ip: None }));
                inner.version += 1;
                self.changed.notify_all();
                return inner.save();
            }
        }
        Err("timeout".into())
    }

    pub fn is_flashing(&self, name: &str) -> bool {
        matches!(self.lock().flashing.get(name), Some(("probe" | "check" | "write" | "verify", _)))
    }

    pub fn needs_probe(&self, name: &str) -> Option<u64> {
        let i = self.lock();
        if i.detected.contains_key(name) || i.flashing.contains_key(name) {
            return None;
        }
        i.ports.iter().find(|p| p.name == name && p.silent).map(|p| p.id)
    }

    pub fn detected(&self, name: String, result: Json) {
        self.update(|i| {
            i.flashing.remove(&name);
            i.detected.insert(name, result);
        });
    }

    pub fn flash_stage(&self, name: &str, stage: &'static str, part: Option<f64>) {
        self.update(|i| {
            if let Some(current) = i.flashing.get_mut(name) {
                *current = (stage, part);
            }
        });
    }

    /// None forgets the failure, when somebody tries again.
    pub fn flash_failed(&self, name: &str, error: Option<&str>) {
        self.update(|i| match error {
            Some(e) => i.failed.insert(name.into(), e.into()),
            None => i.failed.remove(name),
        });
    }

    /// Takes a port away from the hub, so that another program can use it. Returns its name.
    pub fn lend_port(&self, port: u64) -> Result<String, String> {
        let name = self.update(|i| {
            let p = i.ports.iter().find(|p| p.id == port).ok_or("unknown_port")?;
            if i.flashing.contains_key(&p.name) {
                return Err("busy".into());
            }
            i.flashing.insert(p.name.clone(), ("probe", None));
            Ok::<_, String>(p.name.clone())
        })?;
        for _ in 0..30 {
            if !self.lock().ports.iter().any(|p| p.id == port) {
                return Ok(name);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.take_port_back(&name);
        Err("busy".into())
    }

    pub fn take_port_back(&self, name: &str) {
        self.update(|i| {
            i.flashing.remove(name);
        });
    }

    /// Waits until a Watra device answers on the port with this name.
    pub fn answers(&self, name: &str, timeout: Duration) -> Option<(u64, PairInfo)> {
        let start = Instant::now();
        while start.elapsed() < timeout {
            let found = self.lock().ports.iter().find(|p| p.name == name).and_then(|p| Some((p.id, p.info?)));
            if found.is_some() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    /// Lets a device try a network and waits for the result: None, or why it did not work.
    pub fn try_wifi(&self, device: &str, ssid: &str, password: &str) -> Result<Option<String>, String> {
        self.texts(device, Op::WifiSet, &[ssid, password])?;
        for _ in 0..80 {
            std::thread::sleep(Duration::from_millis(500));
            let inner = self.lock();
            let net = inner.device(device).ok_or("unknown_device")?.net.as_ref();
            match net {
                Some(n) if !n.trying && n.failed.0 == ssid => return Ok(Some(n.failed.1.clone())),
                Some(n) if !n.trying && n.ssid == ssid && n.state == NetState::Online as u8 => return Ok(None),
                _ => (),
            }
        }
        Err("timeout".into())
    }

    /// Erases a device on the cable that belongs to another hub.
    pub fn factory_reset(&self, port: u64) -> Result<(), String> {
        self.update(|i| {
            let p = i.ports.iter_mut().find(|p| p.id == port).ok_or("unknown_port")?;
            (p.info, p.heard) = (None, Instant::now());
            p.tx.try_send([&[packet::FACTORY_RESET], packet::RESET_MAGIC].concat()).map_err(|_| "busy".into())
        })
    }

    pub fn set_releases(&self, releases: Vec<(String, u32)>) {
        if self.lock().releases != releases {
            self.update(|i| i.releases = releases);
        }
    }

    /// The model of a device, and the newest release that it does not have yet.
    pub fn offer(&self, device: &str) -> Result<(String, u32), String> {
        let inner = self.lock();
        let d = inner.device(device).ok_or("unknown_device")?;
        Ok((d.model.clone(), inner.newest(d).ok_or("no_release")?))
    }

    /// One at a time: when a release turns out to be bad, the other devices still have the old one.
    pub fn start_job(&self, device: &str, number: u32, size: usize) -> Result<(), String> {
        self.update(|i| {
            if i.devices.iter().any(|d| d.job.as_ref().is_some_and(|j| j.result.is_none())) {
                return Err("updating".into());
            }
            let d = i.device_mut(device).ok_or("unknown_device")?;
            d.active().ok_or(if d.wakes.is_some() { "asleep" } else { "offline" })?;
            d.job = Some(Job { number, size, received: 0, checks: false, result: None });
            Ok(())
        })
    }

    fn job(&self, device: &str, f: impl FnOnce(&mut Job)) {
        self.update(|i| i.device_mut(device).and_then(|d| d.job.as_mut()).map(f));
    }
    pub fn job_moves(&self, device: &str, received: u32) {
        self.job(device, |j| j.received = received);
    }
    pub fn job_checks(&self, device: &str) {
        self.job(device, |j| j.checks = true);
    }
    pub fn end_job(&self, device: &str, result: Result<(), String>) {
        self.job(device, |j| j.result = Some(result));
    }

    /// Removes a device. It forgets this hub too, if it can be reached.
    pub fn forget(&self, device: &str) -> Result<bool, String> {
        let erased = self.request(device, Op::Unpair, Vec::new()).is_ok();
        // It keeps its settings during a trial, and nobody else could pair with it afterwards.
        let trial = |d: &Device| d.update.as_ref().is_some_and(|(r, at)| at.elapsed().as_secs() < r.left.into());
        if !erased && self.lock().device(device).is_some_and(trial) {
            return Err("on_trial".into());
        }
        self.remove(device)?;
        Ok(erased)
    }

    /// Restores the factory settings. The device then has a new identity, so it is gone from here.
    pub fn reset(&self, device: &str) -> Result<(), String> {
        self.request(device, Op::Reset, Vec::new())?;
        self.remove(device)
    }

    fn remove(&self, device: &str) -> Result<(), String> {
        self.update(|i| {
            let d = i.device(device).ok_or("unknown_device")?;
            let id = d.id;
            if let (Some(Path::Ble(peer)), Some(tx)) = (&d.links[Link::Ble as usize].path, &i.ble) {
                let _ = tx.send(BleCommand::Disconnect(*peer));
            }
            i.devices.retain(|d| d.id != id);
            for p in &mut i.ports {
                (p.info, p.heard) = (None, Instant::now());
            }
            i.save()
        })
    }
}

impl Inner {
    fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| hex(&d.id) == id)
    }
    fn device_mut(&mut self, id: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| hex(&d.id) == id)
    }

    /// None while there is nothing to install, or something is still on trial.
    fn newest(&self, d: &Device) -> Option<u32> {
        let running = d.update.as_ref().filter(|u| u.0.left == 0)?.0.running;
        self.releases.iter().filter(|r| r.0 == d.model).map(|r| r.1).max().filter(|n| *n > running)
    }

    fn save(&self) -> Result<(), String> {
        let list: Vec<Saved> = self.devices.iter().map(|d| d.saved.clone()).collect();
        self.store.save_devices(&list).map_err(|e| format!("cannot save: {e}"))
    }

    fn path_lost(&mut self, path: &Path) {
        for l in self.devices.iter_mut().flat_map(|d| &mut d.links) {
            if l.path.as_ref() == Some(path) {
                *l = LinkState::default();
            }
        }
    }

    fn receive(&mut self, from: Path, packet: &mut [u8]) -> Result<(), Rejected> {
        let link = from.link();
        match *packet.first().ok_or(Rejected)? {
            packet::ANSWER => {
                let id = u32::from_le_bytes(*packet.get(1..5).and_then(|b| b.first_chunk()).ok_or(Rejected)?);
                let d = self
                    .devices
                    .iter_mut()
                    .find(|d| d.links[link as usize].handshake.as_ref().is_some_and(|h| h.session == id))
                    .ok_or(Rejected)?;
                d.answered(link, from, &mut packet[5..])?;
                let tx = Outputs { ports: &self.ports, udp: &self.udp, ble: &self.ble };
                d.ping(link, &tx);
                self.version += 1;
            }
            packet::DATA => {
                let id = session_id(packet).ok_or(Rejected)?;
                let d = self
                    .devices
                    .iter_mut()
                    .find(|d| d.links[link as usize].session.as_ref().is_some_and(|s| s.id == id))
                    .ok_or(Rejected)?;
                let known_ip = d.saved.ip;
                if d.data(link, from, packet)? {
                    self.version += 1;
                }
                if d.saved.ip != known_ip {
                    let _ = self.save();
                }
            }
            packet::PAIR_INFO => {
                let Path::Usb(id) = from else { return Err(Rejected) };
                let info = PairInfo::decode(&packet[1..])?;
                if let Some(p) = self.ports.iter_mut().find(|p| p.id == id) {
                    (p.info, p.heard, p.silent) = (Some(info), Instant::now(), false);
                }
                self.version += 1;
            }
            packet::LOG if link == Link::Usb => {
                let text: String = String::from_utf8_lossy(&packet[1..]).chars().filter(|c| !c.is_control()).collect();
                println!("[device] {text}");
                // The first line after a restart: the old session is gone, so start a new one now.
                if text.starts_with("watra ") {
                    self.path_lost(&from);
                    if let Path::Usb(id) = from
                        && let Some(p) = self.ports.iter_mut().find(|p| p.id == id)
                    {
                        (p.asked, p.info, p.heard) = (None, None, Instant::now());
                    }
                }
            }
            _ => return Err(Rejected),
        }
        Ok(())
    }

    fn tick(&mut self) {
        let mut attach = Vec::new();
        for p in &mut self.ports {
            // Factory firmware may never read USB. Once identified, queued queries can
            // fill its buffers and leave the next bootloader connection stuck in tcdrain.
            if p.info.is_none() && self.detected.contains_key(&p.name) {
                if !p.silent {
                    p.silent = true;
                    self.version += 1;
                }
                continue;
            }
            let pause = if p.info.is_some() { 5 } else { 1 };
            if older(p.asked, Duration::from_secs(pause)) {
                p.asked = Some(Instant::now());
                let _ = p.tx.try_send(vec![packet::PAIR_QUERY]);
            }
            let silent = p.info.is_none() && p.heard.elapsed() > SILENT;
            if p.silent != silent {
                p.silent = silent;
                self.version += 1;
            }
            if let Some(info) = p.info.filter(|i| i.paired) {
                attach.push((info.public, Path::Usb(p.id)));
            }
        }
        let tx = Outputs { ports: &self.ports, udp: &self.udp, ble: &self.ble };
        for d in &mut self.devices {
            let usb = attach.iter().find(|a| a.0 == d.saved.public).map(|a| a.1.clone());
            let l = &mut d.links[Link::Usb as usize];
            if usb.is_some() && l.path != usb {
                *l = LinkState { path: usb, ..Default::default() };
            }
            if d.tick(&self.keys, &mut self.clock, &tx) {
                self.version += 1;
            }
        }
    }

    fn snapshot(&self) -> Json {
        let ports: Vec<Json> = self
            .ports
            .iter()
            .filter_map(|p| {
                if self.flashing.contains_key(&p.name) {
                    return None;
                }
                if p.silent {
                    return Some(map! { "port": p.id, "name": p.name.as_str(), "firmware": false, "hardware": self.detected.get(&p.name).cloned(), "failed": self.failed.get(&p.name).map(String::as_str) });
                }
                let info = p.info?;
                // Paired with us: it is on the list of devices already.
                if info.paired && self.devices.iter().any(|d| d.saved.public == info.public) {
                    return None;
                }
                Some(map! {
                    "port": p.id, "name": p.name.as_str(), "id": hex(&device_id(&info.public)),
                    "firmware": true, "paired": info.paired, "new": info.new,
                })
            })
            .chain(self.flashing.iter().map(|(name, (stage, part))| map! { "name": name.as_str(), "flashing": true, "stage": *stage, "part": *part }))
            .collect();
        let boards: Vec<_> = crate::flash::boards().map(|(id, model)| map! { "id": id, "model": model }).collect();
        map! {
            "now": unix_ms(),
            "hub": map! { "version": env!("CARGO_PKG_VERSION"), "id": hex(&device_id(&self.keys.public)), "bluetooth": self.ble_state, "boards": boards },
            "found": ports,
            "devices": self.devices.iter().map(|d| d.snapshot(self.newest(d))).collect::<Vec<_>>(),
        }
    }
}

struct Outputs<'a> {
    ports: &'a [Port],
    udp: &'a Option<UdpSocket>,
    ble: &'a Option<Sender<BleCommand>>,
}

impl Outputs<'_> {
    fn send(&self, path: &Path, packet: &[u8]) {
        // A lost packet is normal here. Retries are the business of the caller.
        match path {
            Path::Usb(id) => {
                if let Some(p) = self.ports.iter().find(|p| p.id == *id) {
                    let _ = p.tx.try_send(packet.to_vec());
                }
            }
            Path::Udp(to) => {
                if let Some(s) = self.udp {
                    let _ = s.send_to(packet, to);
                }
            }
            Path::Ble(id) => {
                if let Some(tx) = self.ble {
                    let _ = tx.send(BleCommand::Send(*id, packet.to_vec()));
                }
            }
        }
    }
}

impl Device {
    fn new(saved: Saved) -> Self {
        Self {
            id: device_id(&saved.public),
            saved,
            model: String::new(),
            firmware: String::new(),
            mac: String::new(),
            entities: Vec::new(),
            values: HashMap::new(),
            seq: 0,
            clock: None,
            revision: 0,
            history: HashMap::new(),
            net: None,
            scan: None,
            links: Default::default(),
            queue: VecDeque::new(),
            in_flight: None,
            seen: None,
            wakes: None,
            power_save: None,
            update: None,
            job: None,
        }
    }

    /// Links that work, the best first.
    fn live(&self) -> Vec<Link> {
        Link::ALL.into_iter().filter(|l| self.links[*l as usize].session.is_some()).collect()
    }

    fn active(&self) -> Option<Link> {
        self.live().first().copied()
    }

    /// Whether the device has proven over Bluetooth that it is another one than `peer`.
    fn has_other_peer(&self, peer: BleId) -> bool {
        let l = &self.links[Link::Ble as usize];
        l.session.is_some() && l.path.as_ref().is_some_and(|p| *p != Path::Ble(peer))
    }

    fn enqueue(&mut self, op: Op) {
        self.queue.push_back(Request { op, args: Vec::new(), reply: None, since: Instant::now() });
    }

    fn tick(&mut self, keys: &Keypair, clock: &mut Clock, tx: &Outputs) -> bool {
        let mut changed = false;
        if self.wakes.is_some_and(|t| unix_ms() > t + WAKE_LATE_MS) {
            self.wakes = None;
            changed = true;
        }
        for link in Link::ALL {
            let l = &mut self.links[link as usize];
            if l.session.is_some() && older(l.last_rx, LINK_TIMEOUT) {
                l.session = None;
                l.rtt_ms = None;
                (l.failures, l.last_hello) = (0, None);
                if link == Link::Wifi {
                    // It may have another address now, so ask the whole network.
                    l.path = None;
                }
                changed = true;
            }
            if l.session.is_none() || older(l.since, RENEW) {
                self.hello(link, keys, clock, tx);
            }
            if self.links[link as usize].session.is_some() && older(self.links[link as usize].last_ping, PING) {
                self.ping(link, tx);
            }
        }
        self.requests(clock, tx);
        changed
    }

    /// Starts a handshake when it is time for the next try.
    fn hello(&mut self, link: Link, keys: &Keypair, clock: &mut Clock, tx: &Outputs) {
        let l = &mut self.links[link as usize];
        let known = l.path.clone();
        // Without an address Wi-Fi asks the whole network, unless the device said it is not on any.
        let no_network = self.net.as_ref().is_some_and(|n| n.state == NetState::Off as u8);
        if known.is_none() && (link != Link::Wifi || no_network) {
            return;
        }
        // Awake for a few seconds only, so catch it at once.
        let waking = self.wakes.is_some_and(|t| unix_ms() + WAKE_EARLY_MS > t);
        let pause = match l.failures {
            _ if waking => 700,
            0..4 => 700,
            4..20 => 2_000,
            _ => 10_000,
        };
        if !older(l.last_hello, Duration::from_millis(pause)) {
            return;
        }
        l.last_hello = Some(Instant::now());
        l.failures += 1;

        // The device accepts only growing timestamps, which stops replayed hellos.
        let stamp = clock.next(unix_ms(), Instant::now());
        let session = u32::from_le_bytes(*random().first_chunk().expect("32 bytes"));
        let mut out = [0; 5 + 8 + noise::OVERHEAD];
        out[0] = packet::HELLO;
        out[1..5].copy_from_slice(&session.to_le_bytes());
        let started =
            Initiator::start(keys, &self.saved.public, random(), &link.prologue(), &stamp.to_le_bytes(), &mut out[5..]);
        let Ok((state, _)) = started else { return };
        l.handshake = Some(Handshake { session, state });
        match known {
            Some(path) => tx.send(&path, &out),
            // Only the right device can read the hello, so it is safe to send it to all.
            None => {
                tx.send(&Path::Udp((Ipv4Addr::BROADCAST, UDP_PORT).into()), &out);
                if let Some(ip) = self.saved.ip {
                    tx.send(&Path::Udp((Ipv4Addr::from(ip), UDP_PORT).into()), &out);
                }
            }
        }
    }

    fn answered(&mut self, link: Link, from: Path, answer: &mut [u8]) -> Result<(), Rejected> {
        let l = &mut self.links[link as usize];
        let h = l.handshake.as_ref().ok_or(Rejected)?;
        // Kept until an answer is good, or a forged one that comes first would end the handshake.
        let (keys, _) = h.state.clone().finish(answer)?;
        let now = Some(Instant::now());
        l.session = Some(Session::new(h.session, keys));
        l.handshake = None;
        l.path = Some(from);
        (l.since, l.last_rx, l.last_ping, l.failures) = (now, now, None, 0);
        // Perhaps the device restarted, with other firmware and settings, and numbers its
        // reports from the start. Other links may still look alive, so they prove nothing.
        (self.seq, self.clock) = (0, None);
        self.wakes = None;
        if let Some(value) = self.power_save {
            let args = [&[msg::POWER_SAVE][..], &value.to_le_bytes()].concat();
            self.queue.push_back(Request { op: Op::Set, args, reply: None, since: Instant::now() });
        }
        self.enqueue(Op::Info);
        self.enqueue(Op::Refresh);
        self.enqueue(Op::Update);
        Ok(())
    }

    fn seal(&mut self, link: Link, plain: &[u8], tx: &Outputs) {
        let l = &mut self.links[link as usize];
        let mut out = [0; MAX_PACKET];
        if let (Some(s), Some(path)) = (&mut l.session, &l.path)
            && let Ok(len) = s.seal(plain, &mut out)
        {
            tx.send(path, &out[..len]);
        }
    }

    fn ping(&mut self, link: Link, tx: &Outputs) {
        self.links[link as usize].last_ping = Some(Instant::now());
        let mut ping = vec![msg::PING];
        ping.extend((unix_ms() as u32).to_le_bytes());
        self.seal(link, &ping, tx);
    }

    fn requests(&mut self, clock: &mut Clock, tx: &Outputs) {
        let live = self.live();
        if live.is_empty() {
            for r in self.queue.drain(..).chain(self.in_flight.take().map(|f| f.request)) {
                if let Some(reply) = r.reply {
                    let _ = reply.send(Err("offline".into()));
                }
            }
            return;
        }
        while self.in_flight.is_none()
            && let Some(request) = self.queue.pop_front()
        {
            if let Some(reply) = request.reply.as_ref().filter(|_| request.since.elapsed() > PATIENCE) {
                let _ = reply.send(Err("timeout".into()));
                continue;
            }
            self.in_flight =
                Some(InFlight { id: clock.next(unix_ms(), Instant::now()), request, attempts: 0, sent: None });
        }
        let Some(f) = &mut self.in_flight else { return };
        if !older(f.sent, RETRY) {
            return;
        }
        if f.attempts >= ATTEMPTS {
            if let Some(reply) = &f.request.reply {
                let _ = reply.send(Err("timeout".into()));
            }
            self.in_flight = None;
            return;
        }
        let link = live[f.attempts as usize % live.len()];
        f.attempts += 1;
        f.sent = Some(Instant::now());
        let mut plain = vec![msg::REQ];
        plain.extend(f.id.to_le_bytes());
        plain.push(f.request.op as u8);
        plain.extend(&f.request.args);
        self.seal(link, &plain, tx);
    }

    /// Returns true if the front end has something new to show.
    fn data(&mut self, link: Link, from: Path, packet: &mut [u8]) -> Result<bool, Rejected> {
        let l = &mut self.links[link as usize];
        let plain = l.session.as_mut().ok_or(Rejected)?.open(packet)?;
        l.last_rx = Some(Instant::now());
        l.path = Some(from);
        self.seen = Some(unix_ms());
        let mut r = Reader(plain);
        match r.u8()? {
            msg::PONG => {
                let rtt = (unix_ms() as u32).wrapping_sub(r.u32()?);
                // Smooth it, a single late packet says little.
                l.rtt_ms = Some(l.rtt_ms.map_or(rtt, |old| (old * 3 + rtt) / 4));
            }
            msg::RESP => {
                let (id, status) = (r.u64()?, r.u8()?);
                if self.in_flight.as_ref().is_none_or(|f| f.id != id) {
                    return Ok(false); // a second copy
                }
                let Some(f) = self.in_flight.take() else { return Ok(false) };
                if status == Status::Ok as u8 && f.request.op == Op::Info {
                    self.info(r.0)?;
                }
                if f.request.op == Op::Set && f.request.args.first() == Some(&msg::POWER_SAVE) {
                    self.power_save = None;
                }
                if f.request.op == Op::Update {
                    self.update =
                        Report::read(r.0).ok().filter(|_| status == Status::Ok as u8).map(|u| (u, Instant::now()));
                }
                if let Some(reply) = f.request.reply {
                    let _ = reply.send(match status {
                        0 => Ok(r.0.to_vec()),
                        1 => Err("bad_request".into()),
                        2 => Err("unsupported".into()),
                        3 => Err("stale".into()),
                        _ => Err("failed".into()),
                    });
                }
            }
            msg::STATE => {
                let seq = r.u32()?;
                if seq <= self.seq {
                    return Ok(false); // the same state came first on another link
                }
                self.seq = seq;
                for _ in 0..r.u8()? {
                    let (id, value) = (r.u8()?, r.i32()?);
                    self.values.insert(id, value);
                }
                // Older firmware ends here.
                if let (Ok(clock), Ok(revision)) = (r.u32(), r.u8()) {
                    self.clock = Some((clock, Instant::now()));
                    let asked = self.queue.iter().chain(self.in_flight.iter().map(|f| &f.request));
                    if revision != self.revision && !{ asked }.any(|r| r.op == Op::Info) {
                        self.enqueue(Op::Info);
                    }
                }
                self.remember();
            }
            msg::SCAN => {
                let mut list = Vec::new();
                for _ in 0..r.u8()? {
                    let (rssi, secured, ssid) = (r.u8()? as i8, r.u8()? != 0, r.str()?);
                    list.push(map! { "ssid": ssid, "rssi": rssi as i32, "secured": secured });
                }
                self.scan = Some(list.into());
            }
            msg::NET => {
                let mut net = Network {
                    state: r.u8()?,
                    ip: r.array()?,
                    ssid: r.str()?.into(),
                    detail: r.str()?.into(),
                    web: r.u8().ok().map(|v| v != 0),
                    tunnel: match r.u8() {
                        Ok(state) => Some((state, r.str()?.into(), r.str()?.into())),
                        Err(_) => None,
                    },
                    bluetooth: None,
                    trying: false,
                    failed: Default::default(),
                };
                if let Ok(on) = r.u8() {
                    (net.bluetooth, net.trying) = (Some(on != 0), r.u8()? != 0);
                    net.failed = (r.str()?.into(), r.str()?.into());
                }
                let wifi = &mut self.links[Link::Wifi as usize];
                if net.ip != [0; 4] && wifi.session.is_none() {
                    self.saved.ip = Some(net.ip);
                    // Reachable now, so do not wait for the next slow try.
                    (wifi.failures, wifi.last_hello) = (0, None);
                }
                self.net = Some(net);
            }
            msg::SLEEP => {
                let ms = r.u32()?.min(24 * 3600) as u64 * 1000;
                self.wakes = Some(unix_ms() + ms);
                self.links = Default::default();
                for e in &self.entities {
                    // Without power in the chip nothing is driven.
                    let switch = e.kind == Kind::Switch as u8 && e.id != msg::POWER_SAVE;
                    if switch || [Kind::Light, Kind::Gpio, Kind::Button].iter().any(|k| e.kind == *k as u8) {
                        self.values.insert(e.id, 0);
                    }
                }
            }
            _ => return Err(Rejected),
        }
        Ok(true)
    }

    fn info(&mut self, data: &[u8]) -> Result<(), Rejected> {
        let mut entities = Vec::new();
        let info = msg::decode_info(data, |e| {
            entities.push(EntityInfo { id: e.id, kind: e.kind, unit: e.unit, flags: e.flags, name: e.name.into() });
        })?;
        self.saved.name = info.name.into();
        self.revision = info.revision;
        self.model = info.model.into();
        self.firmware = info.firmware.into();
        self.mac = info.mac.map(|b| format!("{b:02X}")).join(":");
        self.entities = entities;
        Ok(())
    }

    fn remember(&mut self) {
        let now = unix_ms();
        for e in self.entities.iter().filter(|e| e.kind == Kind::Sensor as u8 && e.flags & msg::DIAGNOSTIC == 0) {
            let Some(v) = self.values.get(&e.id).copied().filter(|v| *v != UNKNOWN) else { continue };
            let h = self.history.entry(e.id).or_default();
            if h.back().is_none_or(|last| now - last.0 >= HISTORY_STEP_MS) {
                h.push_back((now, v));
                while h.front().is_some_and(|first| now - first.0 > HISTORY_MS) {
                    h.pop_front();
                }
            }
        }
    }

    fn snapshot(&self, offer: Option<u32>) -> Json {
        let active = self.active();
        let links: Vec<Json> = Link::ALL
            .into_iter()
            .map(|link| {
                let l = &self.links[link as usize];
                map! {
                    "name": link.name(),
                    "up": l.session.is_some(),
                    "active": active == Some(link),
                    "rtt": l.rtt_ms,
                }
            })
            .collect();
        let entities: Vec<Json> = self
            .entities
            .iter()
            .map(|e| {
                map! {
                    "id": e.id, "kind": e.kind, "unit": e.unit, "flags": e.flags, "name": e.name.as_str(),
                    "value": self.values.get(&e.id).copied().filter(|v| *v != UNKNOWN),
                }
            })
            .collect();
        map! {
            "id": hex(&self.id),
            "name": self.saved.name.as_str(),
            "model": self.model.as_str(),
            "firmware": self.firmware.as_str(),
            "mac": self.mac.as_str(),
            "online": active.is_some(),
            "seen": self.seen,
            "wakes": self.wakes,
            "power_save": self.power_save,
            "update": self.update.as_ref().map(|(r, at)| map! {
                "running": r.running,
                "left": u64::from(r.left).saturating_sub(at.elapsed().as_secs()),
                "offer": offer,
                "job": self.job.as_ref().map(|j| map! {
                    "number": j.number,
                    "part": j.received as f64 / j.size.max(1) as f64,
                    "step": match &j.result {
                        None if j.checks => "check",
                        None => "send",
                        Some(Ok(())) => "done",
                        Some(Err(_)) => "failed",
                    },
                    "error": j.result.as_ref().and_then(|r| r.as_ref().err().map(String::as_str)),
                }),
            }),
            "links": links,
            "entities": entities,
            "net": self.net.as_ref().map(|n| map! {
                "state": n.state,
                "ip": Ipv4Addr::from(n.ip).to_string(),
                "ssid": n.ssid.as_str(),
                "detail": n.detail.as_str(),
                "web": n.web,
                "bluetooth": n.bluetooth,
                "trying": n.trying,
                "failed": map! { "ssid": n.failed.0.as_str(), "detail": n.failed.1.as_str() },
                "tunnel": n.tunnel.as_ref().map(|(state, domain, detail)| map! {
                    "state": *state,
                    "domain": domain.as_str(),
                    "detail": detail.as_str(),
                }),
            }),
            "scan": self.scan.clone().unwrap_or(Json::Null),
        }
    }
}

#[cfg(test)]
// Without the path, formatting Watra Flash looks for this file next to core.rs.
#[path = "core/tests.rs"]
mod tests;
