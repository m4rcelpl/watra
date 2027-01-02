//! What a Watra device does, without knowing on what it runs.
//!
//! The firmware and the simulator implement [`Platform`] and feed received packets to
//! [`Node::receive`].
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod apple;
pub mod config;
pub mod controls;
pub mod history;
pub mod release;
pub mod slots;
pub mod starts;
pub mod tries;
mod update;
mod web;

use alloc::{collections::VecDeque, string::String, vec, vec::Vec};
use config::{Config, Tunnel, Wifi};
use watra_proto::{
    Link, MAX_PACKET, MAX_PLAIN,
    codec::{Reader, Writer},
    crypto::{Key, Rejected, device_id},
    login,
    msg::{self, Entity, Info, Kind, NetState, Op, Status, TunnelState},
    noise::{self, Keypair, Responder},
    packet::{self, PairInfo},
    session::{Session, session_id},
};
pub use web::Place;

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
/// A new network has this long to work. A failure counts only after a while, because the first
/// try often fails with a weak signal.
const TRIAL_MS: u64 = 30_000;
const TRIAL_MIN_MS: u64 = 8_000;
/// After the first setup the network of the device stays, so that the phone learns the address.
const SETUP_LINGER_MS: u64 = 120_000;
/// New firmware has this long to be confirmed. Enough for a slow router and for a person with a phone.
const PROVE_MS: u64 = 10 * 60_000;
/// Time for the answer to the request that ends the connection.
const GOODBYE_MS: u64 = 300;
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

/// Why nothing came from the internet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoDownload {
    /// The server works, but has no such file.
    Missing,
    Memory,
    Failed,
}

pub trait Platform {
    const ONLINE_UPDATES: bool = false;
    /// Poll (release, image size), with (0, 0) for latest and None to cancel.
    /// The first chunk is the signed header. Image chunks follow at flash boundaries.
    fn download(&mut self, _target: Option<(u32, u32)>) -> Result<Option<Vec<u8>>, NoDownload> {
        Err(NoDownload::Failed)
    }
    const MODEL: &'static str;
    /// Whose signature new firmware needs. Everywhere but in a simulation this is [`release::KEY`].
    const KEY: &'static [u8];
    /// Bytes in the place for new firmware.
    const IMAGE_SIZE: u32;

    /// The number of the release, or something else for firmware that is none.
    fn firmware(&self) -> &str;
    fn now_ms(&self) -> u64;
    /// Cryptographically secure random bytes.
    fn random(&mut self) -> Key;
    fn mac(&self) -> [u8; 6];
    fn send(&mut self, link: Link, packet: &[u8]);
    /// `wipe` asks to destroy the previous copy as well. Returns false when that did not work.
    fn save(&mut self, config: &Config, wipe: bool) -> bool;
    /// Erases 4096 bytes of the place for new firmware, never of the image that runs.
    fn image_erase(&mut self, offset: u32) -> bool;
    /// Writes whole words there. Returns true only when they can be read again.
    fn image_write(&mut self, offset: u32, data: &[u8]) -> bool;
    /// The next start runs the new image, on trial. See [`slots`].
    fn image_select(&mut self, number: u32) -> bool;
    /// Keeps the image that runs.
    fn image_confirm(&mut self) -> bool;
    fn reboot(&mut self);
    /// Turns everything off. The device starts again after this time.
    fn sleep(&mut self, seconds: u32);
    /// What [`Platform::keep_tries`] got last, also before a sleep or a restart. Zeros after the power was off.
    fn tries(&mut self) -> tries::Kept;
    fn keep_tries(&mut self, tries: tries::Kept);

    fn entities(&self) -> &'static [Entity<'static>];
    fn read(&mut self, entity: u8) -> i32;
    fn write(&mut self, entity: u8, value: i32) -> Status;
    fn identify(&mut self);
    fn history(&mut self, _cursor: u32, _out: &mut Writer) -> Status {
        Status::Unsupported
    }

    fn net(&self) -> Net;
    fn wifi_apply(&mut self, wifi: Option<&Wifi>);
    fn tunnel_apply(&mut self, tunnel: Option<&Tunnel>);
    fn wifi_scan(&mut self);
    /// The result of a finished scan, once.
    fn wifi_scan_result(&mut self) -> Option<Vec<AccessPoint>>;
}

/// How the device is doing, for the light on the board.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Health {
    /// Waits for the first setup.
    Setup,
    /// Starts, or looks for the network.
    Busy,
    Ok,
    /// Works at home, but the way from the internet does not.
    Partial,
    /// Nobody can reach it over the network that it was given, or in any way at all.
    Failed,
}

/// Settings that wait until their network has proven to work.
struct Trial {
    /// The old network stays until the answer to the request is out.
    starts: u64,
    started: bool,
    wifi: Wifi,
    /// Who asked for it. None for the hub.
    phone: Option<Key>,
    setup: Option<Setup>,
}

struct Setup {
    name: String,
    pin: Key,
    bluetooth: Option<Key>,
}

/// A session of the hub.
struct Talk {
    session: Session,
    /// How far the clock of the hub is ahead of ours, from the stamp of its hello.
    ahead: u64,
}

#[derive(Default)]
struct LinkState {
    active: Option<Talk>,
    /// Answered, but the hub has not proven yet that it received the answer. A replayed
    /// hello ends here and never disturbs the active session.
    pending: Option<Talk>,
    newest_hello: u64,
    next_hello_at: u64,
    last_rx: u64,
}

/// What an entity says now.
#[derive(PartialEq)]
struct Value {
    id: u8,
    kind: u8,
    value: i32,
}

pub struct Node<P> {
    pub platform: P,
    /// While a control is in Apple Home. Its connections are the business of the caller.
    pub apple: Option<watra_hap::Server>,
    config: Config,
    keys: Keypair,
    links: [LinkState; 3],
    phones: web::Phones,
    /// Controls whose relay is on now, and when that ends.
    pulses: Vec<(u8, u64)>,
    /// Where our clock starts, another place every time. So a press from before a restart never looks
    /// like a new one, however short it was.
    clock: u32,
    /// Grows when the device would describe itself differently. Starts anywhere, for the same reason.
    revision: u8,
    /// Highest request executed, and the latest answers for repeated requests.
    newest_request: u64,
    answers: VecDeque<(u64, Vec<u8>)>,
    seq: u32,
    last_state: Vec<Value>,
    next_state_at: u64,
    last_net: Option<Net>,
    trial: Option<Trial>,
    /// The network that did not work, and why.
    failed: (String, String),
    scan: Option<Vec<AccessPoint>>,
    setup_until: u64,
    leave_at: Option<u64>,
    reboot_at: Option<u64>,
    /// Nobody has confirmed this firmware yet, so it saves nothing and ends here.
    prove_until: Option<u64>,
    transfer: Option<update::Transfer>,
    online: update::Online,
    /// Everything was reset. Only the last answer may still get out, and nothing is saved again.
    erased: bool,
    /// With power saving on, sleep starts here.
    awake_until: u64,
    /// The hub has sent a request since the start.
    contacted: bool,
    /// The hub knows that the device leaves, so nothing is accepted any more.
    sleep_at: Option<u64>,
}

impl<P: Platform> Node<P> {
    pub fn new(mut platform: P, config: Config) -> Self {
        let [a, b, c, d, revision, ..] = platform.random();
        let phones = web::Phones::new(tries::load(platform.tries()), platform.now_ms());
        let mut node = Self {
            awake_until: platform.now_ms() + SEARCH_MS,
            platform,
            apple: apple::server(&config),
            keys: Keypair::from_secret(config.secret),
            config,
            links: Default::default(),
            phones,
            pulses: Vec::new(),
            clock: u32::from_le_bytes([a, b, c, d]),
            revision,
            newest_request: 0,
            answers: VecDeque::new(),
            seq: 0,
            last_state: Vec::new(),
            next_state_at: 0,
            last_net: None,
            trial: None,
            failed: Default::default(),
            scan: None,
            setup_until: 0,
            leave_at: None,
            reboot_at: None,
            prove_until: None,
            transfer: None,
            online: Default::default(),
            erased: false,
            contacted: false,
            sleep_at: None,
        };
        node.rest();
        node
    }

    /// This firmware is new and nobody has confirmed it yet, see [`slots`]. The restart brings the
    /// older one back. Until then the device does not sleep, because that ends with a restart too, and
    /// it changes no settings, because the older one has to find them as they were.
    pub fn on_trial(&mut self) {
        self.prove_until = Some(self.platform.now_ms() + PROVE_MS);
    }

    /// Whether this firmware stays, see [`Node::on_trial`].
    pub fn is_proven(&self) -> bool {
        self.prove_until.is_none()
    }

    /// Whether a relay is on that has to go off in time. Nothing may stop the device meanwhile.
    pub fn is_pulsing(&self) -> bool {
        !self.pulses.is_empty()
    }

    /// The clock that others see, in milliseconds.
    pub(crate) fn clock(&self) -> u32 {
        self.clock.wrapping_add(self.platform.now_ms() as u32)
    }

    pub fn is_paired(&self) -> bool {
        self.config.hub.is_some()
    }

    /// Whether anybody may talk to this device over Bluetooth. If not, it stays silent there.
    pub fn uses_bluetooth(&self) -> bool {
        self.is_paired() || self.config.bluetooth.is_some()
    }

    /// Whether the device should make a network of its own, for the first setup.
    pub fn wants_setup_network(&self) -> bool {
        self.is_new() || self.platform.now_ms() < self.setup_until
    }

    pub fn health(&self) -> Health {
        if self.trial.is_some() {
            return Health::Busy;
        }
        if self.is_new() {
            return Health::Setup;
        }
        let net = self.platform.net();
        let tunnel = self.config.tunnel.is_some() && self.has_panel();
        match net.state {
            NetState::Online if !tunnel || net.tunnel == TunnelState::Online => Health::Ok,
            NetState::Online if net.tunnel_detail.is_empty() => Health::Busy,
            NetState::Online => Health::Partial,
            NetState::Connecting => Health::Busy,
            NetState::Failed => Health::Failed,
            // Without a network there is still the hub on the cable, and Bluetooth.
            NetState::Off if self.config.bluetooth.is_some() || Link::ALL.iter().any(|l| self.is_live(*l)) => {
                Health::Ok
            }
            NetState::Off if self.platform.now_ms() < SEARCH_MS => Health::Busy,
            NetState::Off => Health::Failed,
        }
    }

    pub fn id(&self) -> [u8; 4] {
        device_id(&self.keys.public)
    }

    pub fn is_live(&self, link: Link) -> bool {
        let l = &self.links[link as usize];
        l.active.is_some() && self.platform.now_ms() - l.last_rx < LINK_TIMEOUT_MS
    }

    /// Handles one packet. Returns true if our hub sent it just now, so the caller may use its
    /// source address for later packets. A hello proves that only with the packet after it: anybody can
    /// record one and send it again after a restart.
    pub fn receive(&mut self, link: Link, packet: &mut [u8]) -> bool {
        if self.sleep_at.is_some() {
            return false;
        }
        match packet.first() {
            Some(&packet::HELLO) => {
                let _ = self.hello(link, packet);
                false
            }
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
        if self.erased {
            return;
        }
        let (kind, body) = (packet[0], &packet[1..]);
        match (kind, body) {
            (packet::PAIR_QUERY, []) => (),
            (packet::PAIR_SET, key) if self.config.hub.is_none() => {
                let Ok(key) = Key::try_from(key) else { return };
                // Whoever holds the cable is the owner, so a setup by somebody else ends here, and
                // whatever a hub before this one tried.
                if self.trial.as_ref().is_some_and(|t| t.setup.is_some() || t.phone.is_none()) {
                    self.cancel_trial();
                }
                self.phones.guests.clear();
                self.phones.stop_logins();
                // Nothing of a hub that was here before: the new one counts its requests from one.
                (self.links, self.leave_at) = (Default::default(), None);
                (self.newest_request, self.answers) = (0, VecDeque::new());
                // If this fails, the answer below says that there is no hub.
                self.adopt(Config { hub: Some(key), ..self.config.clone() }, false);
            }
            (packet::FACTORY_RESET, packet::RESET_MAGIC) => {
                self.reset();
                return;
            }
            _ => return,
        }
        let info = PairInfo { public: self.keys.public, paired: self.is_paired(), new: self.is_new() };
        self.platform.send(Link::Usb, &info.encode());
    }

    /// Takes over new settings, but only when they will survive a restart. Otherwise something that
    /// looks revoked would come back, or a relay would start the wrong way round. With `wipe` the old
    /// secrets are gone from the flash too.
    fn adopt(&mut self, mut config: Config, wipe: bool) -> Status {
        config.tidy();
        if !self.save(&config, wipe) {
            return Status::Failed;
        }
        if config.controls != self.config.controls || config.name != self.config.name {
            self.revision = self.revision.wrapping_add(1);
        }
        self.config = config;
        Status::Ok
    }

    /// The only way into the flash.
    fn save(&mut self, config: &Config, wipe: bool) -> bool {
        self.prove_until.is_none() && self.platform.save(config, wipe)
    }

    /// Erases every setting and takes a new identity, so old sessions and keys are worthless.
    pub fn reset(&mut self) -> Status {
        if self.erased {
            return Status::Ok;
        }
        let config = Config::new(self.platform.random());
        if !self.save(&config, true) {
            return Status::Failed;
        }
        self.erased = true;
        self.trial = None;
        self.keep_tries(0);
        self.reboot_at = Some(self.platform.now_ms() + GOODBYE_MS);
        Status::Ok
    }

    /// Forgets the hub. Without a PIN nobody could use the device any more, so then it starts anew.
    fn leave(&mut self) -> Status {
        if self.config.pin.is_none() {
            return self.reset();
        }
        // Saving power means to sleep until the hub comes.
        let status = self.adopt(Config { hub: None, power_save: false, ..self.config.clone() }, true);
        if status == Status::Ok {
            self.leave_at = Some(self.platform.now_ms() + GOODBYE_MS);
        }
        status
    }

    fn try_wifi(
        &mut self,
        ssid: &str,
        password: &str,
        phone: Option<Key>,
        setup: Option<Setup>,
    ) -> Result<(), Rejected> {
        // An open network has no password, WPA2 needs 8 to 63 characters.
        if ssid.is_empty() || ssid.len() > 32 || !matches!(password.len(), 0 | 8..=63) {
            return Err(Rejected);
        }
        let wifi = Wifi { ssid: ssid.into(), password: password.into() };
        self.failed = Default::default();
        self.trial = Some(Trial { starts: self.platform.now_ms() + GOODBYE_MS, started: false, wifi, phone, setup });
        self.last_net = None;
        Ok(())
    }

    /// Goes back to the network in the settings.
    fn cancel_trial(&mut self) {
        self.trial = None;
        // Also when it has not started: it may have replaced one that has.
        self.platform.wifi_apply(self.config.wifi.as_ref());
        self.last_net = None;
    }

    /// Keeps the new network if it works, and goes back to the old one if it does not.
    fn watch_trial(&mut self, now: u64) {
        let Some(t) = &mut self.trial else { return };
        // Somebody lost the right to change the network while it was being tried.
        if t.setup.is_none() && t.phone.is_some_and(|k| !self.config.phones.contains(&k)) {
            return self.cancel_trial();
        }
        self.awake_until = self.awake_until.max(now + COMMAND_MS);
        let Some(age) = now.checked_sub(t.starts) else { return };
        if !t.started {
            t.started = true;
            self.platform.wifi_apply(Some(&t.wifi));
        }
        let net = self.platform.net();
        if net.state == NetState::Online {
            let Some(t) = self.trial.take() else { return };
            let ssid = t.wifi.ssid.clone();
            let mut config = Config { wifi: Some(t.wifi), ..self.config.clone() };
            let first = t.setup.is_some();
            if let Some(s) = t.setup {
                (config.name, config.pin, config.bluetooth) = (s.name, Some(s.pin), s.bluetooth);
            }
            if self.adopt(config, true) != Status::Ok {
                self.failed = (ssid, "NotSaved".into());
                self.platform.wifi_apply(self.config.wifi.as_ref());
            } else if first {
                // Its key was made on an open network, at an address that any other device can have.
                // So it only sees how this ends, and logs in with the PIN at home.
                self.phones.guests.retain(|k| Some(*k) == t.phone);
                self.phones.stop_logins();
                self.setup_until = now + SETUP_LINGER_MS;
            }
        } else if age >= TRIAL_MS || (net.state == NetState::Failed && age >= TRIAL_MIN_MS) {
            let Some(t) = self.trial.take() else { return };
            // Connected, but nobody there gave us an address.
            let why = if net.detail.is_empty() { "NoAddress".into() } else { net.detail };
            self.failed = (t.wifi.ssid, why);
            self.platform.wifi_apply(self.config.wifi.as_ref());
        } else {
            return;
        }
        self.last_net = None;
    }

    fn encode_net(&self, net: &Net, w: &mut Writer) {
        let domain = self.config.tunnel.as_ref().map_or("", |t| &t.domain);
        w.u8(net.state as u8).raw(&net.ip);
        w.bytes(net.ssid.as_bytes()).bytes(net.detail.as_bytes()).u8(self.has_panel() as u8);
        w.u8(net.tunnel as u8).bytes(domain.as_bytes()).bytes(net.tunnel_detail.as_bytes());
        w.u8(self.config.bluetooth.is_some() as u8).u8(self.trial.is_some() as u8);
        w.bytes(self.failed.0.as_bytes()).bytes(self.failed.1.as_bytes());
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
        let session = Session::new(u32::from_le_bytes(id), keys);
        state.pending = Some(Talk { session, ahead: stamp.wrapping_sub(now) });
        self.platform.send(link, &out);
        Ok(())
    }

    fn data(&mut self, link: Link, packet: &mut [u8]) -> Result<(), Rejected> {
        let id = session_id(packet).ok_or(Rejected)?;
        let now = self.platform.now_ms();
        let state = &mut self.links[link as usize];
        let fresh = state.pending.as_ref().is_some_and(|t| t.session.id == id);
        let talk = if fresh { &mut state.pending } else { &mut state.active }.as_mut().ok_or(Rejected)?;
        let plain = talk.session.open(packet)?;
        let hub_now = now.wrapping_add(talk.ahead);
        if fresh {
            state.active = state.pending.take();
        }
        state.last_rx = now;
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
                // The number says when the hub made the request. Somebody on the way can let its
                // pings through and hold back only this, so a session that is alive proves nothing.
                let late = hub_now.saturating_sub(id) > u64::from(msg::PRESS_MS);
                self.request(link, id, op, &args, late);
            }
            _ => (),
        }
        Ok(())
    }

    fn request(&mut self, link: Link, id: u64, op: u8, args: &[u8], late: bool) {
        // The hub repeats a request on another link when an answer is late. Execute it once.
        if let Some((_, answer)) = self.answers.iter().find(|a| a.0 == id) {
            let answer = answer.clone();
            self.seal(link, &answer);
            return;
        }
        // A hub that was just removed only gets the answers that it missed.
        let stale = late || self.erased || self.leave_at.is_some() || id <= self.newest_request;
        let out = respond(id, |w| {
            if stale {
                return Status::Stale;
            }
            self.newest_request = id;
            self.stay_awake(op, args);
            self.execute(op, None, None, &mut Reader(args), w).unwrap_or(Status::BadRequest)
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
    fn stay_awake(&mut self, op: u8, args: &[u8]) {
        // What the hub asks for after every sleep, without anybody waiting for it.
        let question = op == Op::Update as u8 && args.is_empty();
        let report = op == Op::Info as u8 || op == Op::Refresh as u8 || question;
        let until = self.platform.now_ms() + if report { REPORT_MS } else { COMMAND_MS };
        self.awake_until = if self.contacted { self.awake_until.max(until) } else { until };
        self.contacted = true;
    }

    fn read(&mut self, entity: u8) -> i32 {
        if entity == msg::POWER_SAVE {
            return self.config.power_save as i32;
        }
        self.read_control(entity).unwrap_or_else(|| self.platform.read(entity))
    }

    /// `phone` is the key of the phone that asks, or None for the hub. `only` hides every entity but
    /// one.
    fn execute(
        &mut self,
        op: u8,
        phone: Option<Key>,
        only: Option<u8>,
        args: &mut Reader,
        out: &mut Writer,
    ) -> Result<Status, Rejected> {
        let Some(op) = Op::from_u8(op) else { return Ok(Status::Unsupported) };
        match op {
            Op::Info => {
                let info = match only {
                    None => Info {
                        name: &self.config.name,
                        model: P::MODEL,
                        firmware: self.platform.firmware(),
                        mac: self.platform.mac(),
                        revision: self.revision,
                    },
                    // Somebody with a link to one button does not have to know what it belongs to.
                    Some(_) => Info { name: "", model: "", firmware: "", mac: [0; 6], revision: self.revision },
                };
                msg::encode_info(out, &info, &self.entities(only));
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
                    return Ok(self.adopt(Config { power_save: value == 1, ..self.config.clone() }, false));
                }
                if self.drives(entity) {
                    return Err(Rejected);
                }
                // Held back on the way, by somebody or by a bad network, or sent before a restart. The
                // people at the gate do not expect it any more.
                let in_time = |args: &mut Reader, now: u32| {
                    args.u32().is_ok_and(|until| until.wrapping_sub(now) <= msg::PRESS_MS)
                };
                if self.read_control(entity).is_some() && !in_time(args, self.clock()) {
                    return Ok(Status::Stale);
                }
                return Ok(self.write_control(entity, value).unwrap_or_else(|| self.platform.write(entity, value)));
            }
            Op::Identify => self.platform.identify(),
            Op::Rename => {
                let name = args.str()?;
                if name.len() > NAME {
                    return Err(Rejected);
                }
                return Ok(self.adopt(Config { name: name.into(), ..self.config.clone() }, false));
            }
            Op::WifiScan => {
                self.scan = None;
                self.platform.wifi_scan();
            }
            // It could not be kept, and the try alone may cut off whoever is about to confirm.
            Op::WifiSet | Op::Setup if self.prove_until.is_some() => return Ok(Status::Failed),
            Op::WifiSet => {
                let (ssid, password) = (args.str()?, args.str()?);
                self.try_wifi(ssid, password, phone, None)?;
            }
            Op::WifiClear => {
                if self.adopt(Config { wifi: None, ..self.config.clone() }, true) != Status::Ok {
                    return Ok(Status::Failed);
                }
                self.trial = None;
                self.platform.wifi_apply(None);
            }
            Op::Reboot => self.reboot_at = Some(self.platform.now_ms() + GOODBYE_MS),
            Op::Unpair => return Ok(self.leave()),
            Op::Reset => return Ok(self.reset()),
            Op::Pin => {
                let mut config = self.config.clone();
                config.pin = password(args.str()?)?;
                // Whoever knew the old one is out at once, and the keys are gone from flash.
                config.phones.retain(|k| Some(*k) == phone);
                config.bluetooth_phones.clear();
                self.phones.stop_logins();
                self.last_net = None;
                return Ok(self.adopt(config, true));
            }
            Op::Bluetooth => {
                let mut config = self.config.clone();
                config.bluetooth = password(args.str()?)?;
                config.bluetooth_phones.clear();
                self.phones.stop_logins();
                self.last_net = None;
                return Ok(self.adopt(config, true));
            }
            // Only for the first phone. A hub sets everything one by one.
            Op::Setup if phone.is_none() || !self.is_new() => return Ok(Status::Unsupported),
            Op::Setup => {
                let (name, ssid, key) = (args.str()?, args.str()?, args.str()?);
                let (pin, bluetooth) = (password(args.str()?)?, password(args.str()?)?);
                let (Some(pin), true) = (pin, name.len() <= NAME) else { return Err(Rejected) };
                self.try_wifi(ssid, key, phone, Some(Setup { name: name.into(), pin, bluetooth }))?;
            }
            Op::Net => {
                self.encode_net(&self.platform.net(), out);
                if let Some(found) = &self.scan {
                    encode_scan(found, out);
                }
            }
            Op::Tunnel => {
                let tunnel = if args.0.is_empty() { None } else { Some(checked(Tunnel::read(args)?)?) };
                if self.adopt(Config { tunnel, ..self.config.clone() }, true) != Status::Ok {
                    return Ok(Status::Failed);
                }
                self.platform.tunnel_apply(self.config.tunnel.as_ref());
                self.last_net = None;
            }
            Op::History => {
                let cursor = args.u32()?;
                if !args.0.is_empty() {
                    return Ok(Status::BadRequest);
                }
                return Ok(self.platform.history(cursor, out));
            }
            Op::State => {
                let values = self.values(only);
                self.encode_state(&values, out);
            }
            Op::Control => return self.edit_control(args, out),
            Op::Share => return self.edit_share(args),
            Op::Controls => self.encode_controls(out),
            Op::Update => self.update(args, out),
            Op::Apple => return self.edit_apple(args, out),
        }
        Ok(Status::Ok)
    }

    /// Pushes changes. Call often.
    pub fn poll(&mut self) {
        let now = self.platform.now_ms();
        self.end_pulses(now);
        if [self.reboot_at, self.prove_until].into_iter().flatten().any(|at| now >= at) {
            self.rest();
            self.keep_tries(0);
            self.platform.reboot();
            return;
        }
        if self.sleep_at.is_none() {
            self.poll_apple(now);
            self.poll_download(now);
        }
        if self.leave_at.is_some_and(|at| now >= at) {
            self.leave_at = None;
            self.links = Default::default();
            // A network that the hub was still trying goes with it, but only now: the last answer
            // may need it.
            if self.trial.as_ref().is_some_and(|t| t.phone.is_none()) {
                self.cancel_trial();
            }
        }
        if self.leave_at.is_none() {
            self.watch_trial(now);
        }
        let leaving = self.reboot_at.is_some() || self.prove_until.is_some();
        let tired = self.config.power_save && !self.online.active() && !leaving && now >= self.awake_until;
        if tired && self.sleep_at.is_none() {
            self.sleep_at = Some(now + FAREWELL_MS);
            self.next_state_at = now;
        }
        if let Some(at) = self.sleep_at {
            if now >= at {
                self.rest();
                self.keep_tries(u64::from(SLEEP_SECONDS) * 1000);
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
        let scanned = scan.is_some();
        self.scan = scan.or(self.scan.take());
        // A removed hub has a session until the last answer is out, but learns nothing new.
        if self.erased || self.leave_at.is_some() || !Link::ALL.iter().any(|l| self.is_live(*l)) {
            return;
        }
        if scanned && let Some(found) = self.scan.clone() {
            self.push(|w| encode_scan(&found, w.u8(msg::SCAN)));
        }
        let net = self.platform.net();
        if self.last_net.as_ref() != Some(&net) {
            let mut body = vec![0; MAX_PLAIN];
            let mut w = Writer::new(&mut body);
            self.encode_net(&net, w.u8(msg::NET));
            let len = w.finish().unwrap_or(0);
            self.push(|w| {
                w.raw(&body[..len]);
            });
            self.last_net = Some(net);
        }
        self.push_state(now);
    }

    /// Controls and inputs are pushed at once, sensors every second.
    fn push_state(&mut self, now: u64) {
        let values = self.values(None);
        let changed = self.last_state.len() != values.len()
            || values.iter().zip(&self.last_state).any(|(new, old)| {
                let analog = new.kind == Kind::Gpio as u8 && msg::gpio::unpack(new.value).0 == msg::gpio::ANALOG;
                new != old && new.kind != Kind::Sensor as u8 && !analog
            });
        if !changed && now < self.next_state_at {
            return;
        }
        self.next_state_at = now + 1000;
        self.seq += 1;
        let seq = self.seq;
        let mut body = vec![0; MAX_PLAIN];
        let mut w = Writer::new(&mut body);
        self.encode_state(&values, w.u8(msg::STATE).u32(seq));
        let len = w.finish().unwrap_or(0);
        self.push(|w| {
            w.raw(&body[..len]);
        });
        self.last_state = values;
    }

    fn values(&mut self, only: Option<u8>) -> Vec<Value> {
        let mut values: Vec<_> =
            self.entities(only).iter().map(|e| Value { id: e.id, kind: e.kind, value: 0 }).collect();
        values.iter_mut().for_each(|v| v.value = self.read(v.id));
        values
    }

    fn encode_state(&self, values: &[Value], w: &mut Writer) {
        w.u8(values.len() as u8);
        for v in values {
            w.u8(v.id).i32(v.value);
        }
        w.u32(self.clock()).u8(self.revision);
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
        if let Some(t) = &mut self.links[link as usize].active
            && let Ok(len) = t.session.seal(plain, &mut out)
        {
            self.platform.send(link, &out[..len]);
        }
    }
}

/// Bytes in the name of a device.
const NAME: usize = 48;

/// None for an empty one, which means "off".
fn password(text: &str) -> Result<Option<Key>, Rejected> {
    match text {
        "" => Ok(None),
        t if msg::is_good_password(t) => Ok(Some(login::verifier(t))),
        _ => Err(Rejected),
    }
}

fn encode_scan(found: &[AccessPoint], w: &mut Writer) {
    let found = &found[..found.len().min(20)];
    w.u8(found.len() as u8);
    for ap in found {
        w.u8(ap.rssi as u8).u8(ap.secured as u8).bytes(ap.ssid.as_bytes());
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
