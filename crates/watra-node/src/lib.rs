//! What a Watra device does, without knowing on what it runs.
//!
//! The firmware and the simulator implement [`Platform`] and feed received packets to
//! [`Node::receive`].
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod config;
mod web;

use alloc::{collections::VecDeque, string::String, vec, vec::Vec};
use config::{Config, Tunnel, Wifi};
use watra_proto::{
    Link, MAX_PACKET, MAX_PLAIN,
    codec::{Reader, Writer},
    crypto::{Key, Rejected, device_id},
    msg::{self, Entity, Info, Kind, NetState, Op, Status, TunnelState},
    noise::{self, Keypair, Responder},
    packet::{self, PairInfo},
    session::{Session, session_id},
};

/// Handshakes cost two multiplications before the sender is known to be the hub.
const HELLO_INTERVAL_MS: u64 = 250;
/// A link without traffic from the hub for this long gets no more pushes.
const LINK_TIMEOUT_MS: u64 = 10_000;
/// Power saving: how long the device sleeps,
pub const SLEEP_SECONDS: u32 = 5 * 60;
/// how long it looks for the hub after a start,
const SEARCH_MS: u64 = 30_000;
/// how long it stays after it reported,
const REPORT_MS: u64 = 3_000;
/// and how long after a command, so that the next one still finds it awake.
const COMMAND_MS: u64 = 15_000;
/// The announcement of the sleep is repeated for this long, because the radio loses packets.
const FAREWELL_MS: u64 = 300;
const FAREWELL_STEP_MS: u64 = 100;
/// Hello, session number and answer around a handshake message.
const ANSWER_LEN: usize = 5 + noise::OVERHEAD;

#[derive(Clone, PartialEq, Eq)]
pub struct Net {
    pub state: NetState,
    pub ip: [u8; 4],
    pub ssid: String,
    /// Why the last attempt failed.
    pub detail: String,
    pub tunnel: TunnelState,
    pub tunnel_detail: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AccessPoint {
    pub ssid: String,
    pub rssi: i8,
    pub secured: bool,
}

pub trait Platform {
    const MODEL: &'static str;
    const FIRMWARE: &'static str;

    fn now_ms(&self) -> u64;
    /// Cryptographically secure random bytes.
    fn random(&mut self) -> Key;
    fn mac(&self) -> [u8; 6];
    fn send(&mut self, link: Link, packet: &[u8]);
    /// `wipe` asks to destroy the previous copy as well.
    fn save(&mut self, config: &Config, wipe: bool);
    fn reboot(&mut self);
    /// Turns everything off. The device starts again after this time.
    fn sleep(&mut self, seconds: u32);

    fn entities(&self) -> &'static [Entity<'static>];
    fn read(&mut self, entity: u8) -> i32;
    fn write(&mut self, entity: u8, value: i32) -> Status;
    fn identify(&mut self);

    fn net(&self) -> Net;
    fn wifi_apply(&mut self, wifi: Option<&Wifi>);
    fn tunnel_apply(&mut self, tunnel: Option<&Tunnel>);
    fn wifi_scan(&mut self);
    /// The result of a finished scan, once.
    fn wifi_scan_result(&mut self) -> Option<Vec<AccessPoint>>;
}

#[derive(Default)]
struct LinkState {
    active: Option<Session>,
    /// Answered, but the hub has not proven yet that it received the answer. A replayed
    /// hello ends here and never disturbs the active session.
    pending: Option<Session>,
    newest_hello: u64,
    next_hello_at: u64,
    last_rx: u64,
}

pub struct Node<P> {
    pub platform: P,
    config: Config,
    keys: Keypair,
    links: [LinkState; 3],
    web: web::Sessions,
    /// Highest request executed, and the latest answers for repeated requests.
    newest_request: u64,
    answers: VecDeque<(u64, Vec<u8>)>,
    seq: u32,
    last_state: Vec<i32>,
    next_state_at: u64,
    last_net: Option<Net>,
    reboot_at: Option<u64>,
    /// With power saving on, sleep starts here.
    awake_until: u64,
    /// The hub has sent a request since the start.
    contacted: bool,
    /// The hub knows that the device leaves, so nothing is accepted any more.
    sleep_at: Option<u64>,
}

impl<P: Platform> Node<P> {
    pub fn new(platform: P, config: Config) -> Self {
        Self {
            awake_until: platform.now_ms() + SEARCH_MS,
            platform,
            keys: Keypair::from_secret(config.secret),
            config,
            links: Default::default(),
            web: Default::default(),
            newest_request: 0,
            answers: VecDeque::new(),
            seq: 0,
            last_state: Vec::new(),
            next_state_at: 0,
            last_net: None,
            reboot_at: None,
            contacted: false,
            sleep_at: None,
        }
    }

    pub fn is_paired(&self) -> bool {
        self.config.hub.is_some()
    }

    pub fn id(&self) -> [u8; 4] {
        device_id(&self.keys.public)
    }

    pub fn is_live(&self, link: Link) -> bool {
        let l = &self.links[link as usize];
        l.active.is_some() && self.platform.now_ms() - l.last_rx < LINK_TIMEOUT_MS
    }

    /// Handles one packet. Returns true if it came from our hub, so the caller may use its
    /// source address for later packets.
    pub fn receive(&mut self, link: Link, packet: &mut [u8]) -> bool {
        if self.sleep_at.is_some() {
            return false;
        }
        match packet.first() {
            Some(&packet::HELLO) => self.hello(link, packet).is_ok(),
            Some(&packet::DATA) => self.data(link, packet).is_ok(),
            // Everything about pairing needs the cable.
            Some(_) if link == Link::Usb => {
                self.pairing(packet);
                true
            }
            _ => false,
        }
    }

    fn pairing(&mut self, packet: &[u8]) {
        let (kind, body) = (packet[0], &packet[1..]);
        match (kind, body) {
            (packet::PAIR_QUERY, []) => (),
            (packet::PAIR_SET, key) if self.config.hub.is_none() => {
                let Ok(key) = Key::try_from(key) else { return };
                self.config.hub = Some(key);
                self.platform.save(&self.config, false);
            }
            (packet::FACTORY_RESET, packet::RESET_MAGIC) => {
                self.reset();
                return;
            }
            _ => return,
        }
        let info = PairInfo { public: self.keys.public, paired: self.is_paired() };
        self.platform.send(Link::Usb, &info.encode());
    }

    /// Erases every setting and takes a new identity, so old sessions and keys are worthless.
    fn reset(&mut self) {
        self.config = Config::new(self.platform.random());
        self.platform.save(&self.config, true);
        self.reboot_at = Some(self.platform.now_ms() + 300);
    }

    fn hello(&mut self, link: Link, packet: &mut [u8]) -> Result<(), Rejected> {
        let hub = self.config.hub.ok_or(Rejected)?;
        let now = self.platform.now_ms();
        let state = &mut self.links[link as usize];
        if now < state.next_hello_at {
            return Err(Rejected);
        }
        state.next_hello_at = now + HELLO_INTERVAL_MS;

        let id: [u8; 4] = *packet.get(1..5).and_then(|b| b.first_chunk()).ok_or(Rejected)?;
        // The session number is outside of the handshake, but it selects the keys, so a
        // changed one only makes the session useless.
        let (responder, payload) = Responder::read(&self.keys, &hub, &link.prologue(), &mut packet[5..])?;
        let stamp = Reader(payload).u64()?;
        if stamp <= state.newest_hello {
            return Err(Rejected);
        }
        state.newest_hello = stamp;

        let mut out = [0; ANSWER_LEN];
        out[0] = packet::ANSWER;
        out[1..5].copy_from_slice(&id);
        let (keys, _) = responder.answer(self.platform.random(), &[], &mut out[5..])?;
        state.pending = Some(Session::new(u32::from_le_bytes(id), keys));
        self.platform.send(link, &out);
        Ok(())
    }

    fn data(&mut self, link: Link, packet: &mut [u8]) -> Result<(), Rejected> {
        let id = session_id(packet).ok_or(Rejected)?;
        let state = &mut self.links[link as usize];
        let fresh = state.pending.as_ref().is_some_and(|s| s.id == id);
        let session = if fresh { &mut state.pending } else { &mut state.active };
        let plain = session.as_mut().ok_or(Rejected)?.open(packet)?;
        if fresh {
            state.active = state.pending.take();
        }
        state.last_rx = self.platform.now_ms();
        let mut r = Reader(plain);
        match r.u8()? {
            msg::PING => {
                let mut pong = [msg::PONG; 5];
                pong[1..].copy_from_slice(&r.array::<4>()?);
                self.seal(link, &pong);
            }
            msg::REQ => {
                let (id, op) = (r.u64()?, r.u8()?);
                let args = r.0.to_vec();
                self.request(link, id, op, &args);
            }
            _ => (),
        }
        Ok(())
    }

    fn request(&mut self, link: Link, id: u64, op: u8, args: &[u8]) {
        // The hub repeats a request on another link when an answer is late. Execute it once.
        if let Some((_, answer)) = self.answers.iter().find(|a| a.0 == id) {
            let answer = answer.clone();
            self.seal(link, &answer);
            return;
        }
        let stale = id <= self.newest_request;
        let out = respond(id, |w| {
            if stale {
                return Status::Stale;
            }
            self.newest_request = id;
            self.stay_awake(op);
            self.execute(op, &mut Reader(args), w).unwrap_or(Status::BadRequest)
        });
        self.seal(link, &out);
        if !stale {
            self.answers.push_back((id, out));
            if self.answers.len() > 4 {
                self.answers.pop_front();
            }
        }
    }

    /// Only a new request of the hub gets here, so nobody else can drain the battery this way.
    fn stay_awake(&mut self, op: u8) {
        let report = op == Op::Info as u8 || op == Op::Refresh as u8;
        let until = self.platform.now_ms() + if report { REPORT_MS } else { COMMAND_MS };
        self.awake_until = if self.contacted { self.awake_until.max(until) } else { until };
        self.contacted = true;
    }

    fn read(&mut self, entity: u8) -> i32 {
        if entity == msg::POWER_SAVE { self.config.power_save as i32 } else { self.platform.read(entity) }
    }

    fn execute(&mut self, op: u8, args: &mut Reader, out: &mut Writer) -> Result<Status, Rejected> {
        let Some(op) = Op::from_u8(op) else { return Ok(Status::Unsupported) };
        match op {
            Op::Info => {
                let info =
                    Info { name: &self.config.name, model: P::MODEL, firmware: P::FIRMWARE, mac: self.platform.mac() };
                msg::encode_info(out, &info, self.platform.entities());
            }
            Op::Refresh => {
                self.last_state.clear();
                self.last_net = None;
            }
            Op::Set => {
                let (entity, value) = (args.u8()?, args.i32()?);
                self.next_state_at = 0;
                if entity == msg::POWER_SAVE {
                    if !matches!(value, 0 | 1) {
                        return Err(Rejected);
                    }
                    self.config.power_save = value == 1;
                    self.platform.save(&self.config, false);
                    return Ok(Status::Ok);
                }
                return Ok(self.platform.write(entity, value));
            }
            Op::Identify => self.platform.identify(),
            Op::Rename => {
                let name = args.str()?;
                if name.len() > 48 {
                    return Err(Rejected);
                }
                self.config.name = name.into();
                self.platform.save(&self.config, false);
            }
            Op::WifiScan => self.platform.wifi_scan(),
            Op::WifiSet => {
                let (ssid, password) = (args.str()?, args.str()?);
                // An open network has no password, WPA2 needs 8 to 63 characters.
                if ssid.is_empty() || ssid.len() > 32 || !matches!(password.len(), 0 | 8..=63) {
                    return Err(Rejected);
                }
                self.config.wifi = Some(Wifi { ssid: ssid.into(), password: password.into() });
                self.platform.save(&self.config, false);
                self.platform.wifi_apply(self.config.wifi.as_ref());
            }
            Op::WifiClear => {
                self.config.wifi = None;
                self.platform.save(&self.config, true);
                self.platform.wifi_apply(None);
            }
            Op::Reboot => self.reboot_at = Some(self.platform.now_ms() + 300),
            Op::Unpair => self.reset(),
            Op::WebKey => {
                let key = match args.0 {
                    [] => None,
                    key => Some(key.try_into().map_err(|_| Rejected)?),
                };
                self.config.web = key;
                // Whoever used the old key is out at once, and the key is gone from flash.
                self.web = Default::default();
                self.platform.save(&self.config, true);
                self.last_net = None;
            }
            Op::Tunnel => {
                self.config.tunnel = if args.0.is_empty() { None } else { Some(checked(Tunnel::read(args)?)?) };
                self.platform.save(&self.config, true);
                self.platform.tunnel_apply(self.config.tunnel.as_ref());
                self.last_net = None;
            }
            Op::State => {
                let entities = self.platform.entities();
                out.u8(entities.len() as u8);
                for e in entities {
                    out.u8(e.id).i32(self.read(e.id));
                }
            }
        }
        Ok(Status::Ok)
    }

    /// Pushes changes. Call often.
    pub fn poll(&mut self) {
        let now = self.platform.now_ms();
        if self.reboot_at.is_some_and(|at| now >= at) {
            self.platform.reboot();
            return;
        }
        let tired = self.config.power_save && self.reboot_at.is_none() && now >= self.awake_until;
        if tired && self.sleep_at.is_none() {
            self.sleep_at = Some(now + FAREWELL_MS);
            self.next_state_at = now;
        }
        if let Some(at) = self.sleep_at {
            if now >= at {
                self.platform.sleep(SLEEP_SECONDS);
            } else if now >= self.next_state_at {
                self.next_state_at = now + FAREWELL_STEP_MS;
                self.push(|w| {
                    w.u8(msg::SLEEP).u32(SLEEP_SECONDS);
                });
            }
            return;
        }
        let scan = self.platform.wifi_scan_result();
        if !Link::ALL.iter().any(|l| self.is_live(*l)) {
            return;
        }
        if let Some(found) = scan {
            self.push(|w| {
                w.u8(msg::SCAN).u8(found.len().min(24) as u8);
                for ap in found.iter().take(24) {
                    w.u8(ap.rssi as u8).u8(ap.secured as u8).bytes(ap.ssid.as_bytes());
                }
            });
        }
        let net = self.platform.net();
        if self.last_net.as_ref() != Some(&net) {
            let web = self.config.web.is_some();
            let domain = self.config.tunnel.as_ref().map(|t| t.domain.clone()).unwrap_or_default();
            self.push(|w| {
                w.u8(msg::NET).u8(net.state as u8).raw(&net.ip);
                w.bytes(net.ssid.as_bytes()).bytes(net.detail.as_bytes()).u8(web as u8);
                w.u8(net.tunnel as u8).bytes(domain.as_bytes()).bytes(net.tunnel_detail.as_bytes());
            });
            self.last_net = Some(net);
        }
        self.push_state(now);
    }

    /// Controls and inputs are pushed at once, sensors every second.
    fn push_state(&mut self, now: u64) {
        let entities = self.platform.entities();
        let values: Vec<i32> = entities.iter().map(|e| self.read(e.id)).collect();
        let changed = self.last_state.len() != values.len()
            || entities.iter().zip(values.iter().zip(&self.last_state)).any(|(e, (new, old))| {
                let analog = e.kind == Kind::Gpio as u8 && msg::gpio::unpack(*new).0 == msg::gpio::ANALOG;
                new != old && e.kind != Kind::Sensor as u8 && !analog
            });
        if !changed && now < self.next_state_at {
            return;
        }
        self.next_state_at = now + 1000;
        self.seq += 1;
        let seq = self.seq;
        self.push(|w| {
            w.u8(msg::STATE).u32(seq).u8(entities.len() as u8);
            for (e, v) in entities.iter().zip(&values) {
                w.u8(e.id).i32(*v);
            }
        });
        self.last_state = values;
    }

    /// Sends a message on every live link: losing one of them loses nothing.
    fn push(&mut self, write: impl FnOnce(&mut Writer)) {
        let mut buf = vec![0; MAX_PLAIN];
        let mut w = Writer::new(&mut buf);
        write(&mut w);
        let Ok(len) = w.finish() else { return };
        for link in Link::ALL {
            if self.is_live(link) {
                self.seal(link, &buf[..len]);
            }
        }
    }

    fn seal(&mut self, link: Link, plain: &[u8]) {
        let mut out = vec![0; MAX_PACKET];
        if let Some(s) = &mut self.links[link as usize].active
            && let Ok(len) = s.seal(plain, &mut out)
        {
            self.platform.send(link, &out[..len]);
        }
    }
}

/// Refuses what cannot be a tunnel, and what would not fit into the settings.
fn checked(t: Tunnel) -> Result<Tunnel, Rejected> {
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    let fits =
        matches!(t.domain.len(), 1..=100) && matches!(t.account.len(), 1..=64) && matches!(t.secret.len(), 1..=64);
    if fits && plain(&t.domain) && plain(&t.account) { Ok(t) } else { Err(Rejected) }
}

/// Builds the answer to a request.
fn respond(id: u64, run: impl FnOnce(&mut Writer) -> Status) -> Vec<u8> {
    let mut out = vec![0; MAX_PLAIN];
    out[0] = msg::RESP;
    out[1..9].copy_from_slice(&id.to_le_bytes());
    let mut w = Writer::new(&mut out[10..]);
    let mut status = run(&mut w);
    let len = w.finish().unwrap_or_else(|_| {
        status = Status::Failed;
        0
    });
    out[9] = status as u8;
    out.truncate(10 + len);
    out
}

#[cfg(test)]
mod tests;
