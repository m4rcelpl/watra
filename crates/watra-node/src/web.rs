//! Phones and browsers: they talk to the device directly, without a hub.
//!
//! HTTP and Bluetooth only carry the same sealed packets as the other links, so whoever listens or
//! sends forged requests gets nothing. A phone proves once that its owner knows the password, see
//! [`watra_proto::login`], and leaves a key of its own. That key opens every later session.
//!
//! A new device has no password yet. It then takes an empty one, but only on the network that it
//! makes itself, and lets the phone do nothing else than the first setup.
//!
//! There is no clock to compare here, so instead of a growing timestamp the limits are these:
//! a repeated hello never becomes a session, requests in a session have growing numbers, and
//! a session without traffic ends after [`QUIET_MS`]. A command that somebody held back is
//! worthless after that time.
//!
//! A session is worth as much as its key: every packet checks what that key may do now, see
//! [`Rights`].

use alloc::{vec, vec::Vec};
use core::mem::take;
use watra_proto::{
    MAX_PACKET, PHONE_PROLOGUE,
    codec::Reader,
    crypto::{Key, Rejected, device_id},
    login,
    msg::{self, Op, Status},
    noise::Responder,
    packet,
    session::{Session, session_id},
};

use crate::{
    ANSWER_LEN, COMMAND_MS, HELLO_INTERVAL_MS, Node, Platform,
    config::PHONES,
    respond,
    tries::{self, Tries, WAYS},
};

pub const QUIET_MS: u64 = 10_000;
/// Phones at the same time.
const SESSIONS: usize = 8;
/// Hellos of one place that wait for the first request.
const PENDING: usize = 4;
/// Logins at the same time, and how long one may take.
const LOGINS: usize = 4;
const LOGIN_MS: u64 = 10_000;
/// This many wrong passwords cost nothing. After that each one closes the login for longer.
const FREE_FAILURES: u32 = 5;
const FIRST_PAUSE_MS: u64 = 30_000;
const LONGEST_PAUSE_MS: u64 = 3_600_000;

/// Where a phone comes from. Each place has limits of its own, so that strangers on the internet
/// cannot lock the people at home out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Home = 0,
    Internet = 1,
    Bluetooth = 2,
    /// The network that the device makes itself. It is open, so anybody near is there.
    Setup = 3,
}
const PLACES: usize = 4;

/// What a phone may do. It follows from the password that it knew.
#[derive(Clone, Copy, PartialEq)]
enum Rights {
    /// The PIN: everything. From everywhere, unless the phone logged in at home, see [`Config::at_home`].
    ///
    /// [`Config::at_home`]: crate::config::Config::at_home
    All,
    /// The password for Bluetooth: to use the device, over Bluetooth.
    Control,
    /// A link from the owner: to use this one control.
    One(u8),
    /// None, on a new device: the first setup.
    Setup,
    /// The same phone after that, until the network of the device ends: to see the new address.
    Watch,
}

pub struct Phone {
    key: Key,
    place: Place,
    session: Session,
    newest_request: u64,
    last_rx: u64,
}

struct Login {
    number: u32,
    expires: u64,
    device: login::Device,
}

/// Makes room for one more. Whoever has the most sessions loses the oldest one, so that nobody with a link
/// can throw the others out.
fn crowd_out(phones: &mut Vec<Phone>) {
    let held = |p: &Phone| phones.iter().filter(|o| o.key == p.key).count();
    let most = phones.iter().map(held).max();
    if let Some(at) = phones.iter().position(|p| Some(held(p)) == most) {
        phones.remove(at);
    }
}

#[derive(Default)]
struct Logins {
    next_at: u64,
    pending: Vec<Login>,
    failures: u32,
    closed_until: u64,
}

pub struct Phones {
    /// The most recently used one last.
    pub active: Vec<Phone>,
    /// Answered, but the phone has not proven yet that it received the answer.
    pending: Vec<Phone>,
    next_hello_at: [u64; PLACES],
    logins: [Logins; PLACES],
    /// Phones that may set a new device up. The one that did it may watch until the network of the
    /// device ends, and then has to log in like any other. Their keys are never saved.
    pub guests: Vec<Key>,
    /// Who proved something last.
    latest: Key,
}

impl Phones {
    /// `tries` are from before the start.
    pub fn new(tries: [Tries; WAYS], now: u64) -> Self {
        let mut logins: [Logins; PLACES] = Default::default();
        for (l, t) in logins.iter_mut().zip(tries) {
            (l.failures, l.closed_until) = (t.failures, now + t.pause_ms);
        }
        Self {
            active: Vec::new(),
            pending: Vec::new(),
            next_hello_at: [0; PLACES],
            logins,
            guests: Vec::new(),
            latest: [0; 32],
        }
    }

    /// Whoever is in the middle of a login has to start again. Needed whenever the passwords or
    /// the owner change.
    pub fn stop_logins(&mut self) {
        self.logins.iter_mut().for_each(|l| l.pending.clear());
    }
}

/// The number that connects the packets of one login, and the rest.
fn numbered<const N: usize>(packet: &[u8]) -> Result<(u32, [u8; N]), Rejected> {
    let mut r = Reader(packet.get(1..).ok_or(Rejected)?);
    let parts = (r.u32()?, r.array()?);
    if r.0.is_empty() { Ok(parts) } else { Err(Rejected) }
}

fn refused(ms: u64) -> Vec<u8> {
    let mut out = vec![packet::LOGIN_REFUSED];
    out.extend((ms.div_ceil(1000) as u32).to_le_bytes());
    out
}

impl<P: Platform> Node<P> {
    /// Nobody has set this device up yet.
    pub fn is_new(&self) -> bool {
        self.config.hub.is_none() && self.config.pin.is_none() && self.config.phones.is_empty()
    }

    /// Whether phones may come from there at all.
    pub fn serves(&self, place: Place) -> bool {
        self.sleep_at.is_none()
            && match place {
                Place::Bluetooth => self.config.bluetooth.is_some(),
                Place::Home | Place::Internet => self.has_panel(),
                Place::Setup => self.wants_setup_network(),
            }
    }

    /// A phone from Bluetooth does not open the panel: that takes a PIN.
    pub(crate) fn has_panel(&self) -> bool {
        self.config.pin.is_some()
    }

    /// None for a phone that has to log in first.
    fn rights(&self, place: Place, key: &Key) -> Option<Rights> {
        // Also away from home a phone asks for the same page, and there somebody else may answer.
        let away = !matches!(place, Place::Home | Place::Setup);
        if away && self.config.at_home.contains(&device_id(key)) {
            return None;
        }
        let one = self.config.shares.iter().find(|s| s.key == *key).map(|s| Rights::One(s.control));
        match place {
            _ if self.config.phones.contains(key) => Some(Rights::All),
            _ if one.is_some() => one,
            Place::Bluetooth => self.config.bluetooth_phones.contains(key).then_some(Rights::Control),
            Place::Setup if self.phones.guests.contains(key) => {
                Some(if self.is_new() { Rights::Setup } else { Rights::Watch })
            }
            _ => None,
        }
    }

    /// Handles one packet from a phone and returns the answer. None means refused.
    pub fn receive_web(&mut self, place: Place, packet: &mut [u8]) -> Option<Vec<u8>> {
        if self.erased || !self.serves(place) {
            return None;
        }
        match packet.first() {
            Some(&packet::ASK) => Some([&[packet::ABOUT], &self.id()[..], &[self.is_new() as u8]].concat()),
            Some(&packet::LOGIN) => self.login(place, packet).ok(),
            Some(&packet::LOGIN_PROOF) => self.login_proof(place, packet).ok(),
            Some(&packet::PHONE_HELLO) => self.phone_hello(place, packet).ok(),
            Some(&packet::DATA) => self.phone_data(place, packet).ok(),
            _ => None,
        }
    }

    /// Who proved to be a phone of the owner with the packet that got this answer.
    pub fn proven_by(&self, answer: &[u8]) -> Option<[u8; 4]> {
        let proof = matches!(answer.first(), Some(&(packet::DATA | packet::LOGIN_DONE)));
        proof.then(|| device_id(&self.phones.latest))
    }

    fn login(&mut self, place: Place, packet: &[u8]) -> Result<Vec<u8>, Rejected> {
        let password = match place {
            Place::Bluetooth => self.config.bluetooth,
            Place::Setup if self.is_new() => Some(login::verifier("")),
            // Once the device is set up, this network only shows how that ended.
            Place::Setup => None,
            Place::Home | Place::Internet => self.config.pin,
        }
        .ok_or(Rejected)?;
        let (number, point) = numbered(packet)?;
        let now = self.platform.now_ms();
        let l = &mut self.phones.logins[place as usize];
        if now < l.closed_until {
            return Ok(refused(l.closed_until - now));
        }
        // An answer takes a tenth of a second of work.
        if now < l.next_at {
            return Err(Rejected);
        }
        l.next_at = now + HELLO_INTERVAL_MS;
        let device = login::Device::answer(&password, &self.platform.random(), &point)?;
        let mut out = vec![packet::LOGIN_ANSWER];
        out.extend(number.to_le_bytes());
        out.extend(device.point());
        l.pending.retain(|p| p.expires > now && p.number != number);
        if l.pending.len() == LOGINS {
            l.pending.remove(0);
        }
        l.pending.push(Login { number, expires: now + LOGIN_MS, device });
        Ok(out)
    }

    fn login_proof(&mut self, place: Place, packet: &[u8]) -> Result<Vec<u8>, Rejected> {
        let (number, proof) = numbered(packet)?;
        let now = self.platform.now_ms();
        let l = &mut self.phones.logins[place as usize];
        if now < l.closed_until {
            return Ok(refused(l.closed_until - now));
        }
        let at = l.pending.iter().position(|p| p.number == number && p.expires > now).ok_or(Rejected)?;
        let Ok((phone, done)) = l.pending.remove(at).device.finish(&proof, &self.keys.public) else {
            l.failures = l.failures.saturating_add(1);
            let pause = match l.failures.checked_sub(FREE_FAILURES) {
                None => 0,
                Some(n) => (FIRST_PAUSE_MS << n.min(10)).min(LONGEST_PAUSE_MS),
            };
            l.closed_until = now + pause;
            self.keep_tries(0);
            return Ok(refused(pause));
        };
        l.failures = 0;
        self.keep_tries(0);
        self.phones.latest = phone;
        self.remember(place, phone);
        let mut out = vec![packet::LOGIN_DONE];
        out.extend(number.to_le_bytes());
        out.extend(done);
        Ok(out)
    }

    /// Before the device is away for `away_ms`, and whenever something changes, because nobody knows when it
    /// crashes.
    pub(crate) fn keep_tries(&mut self, away_ms: u64) {
        let now = self.platform.now_ms() + away_ms;
        let mut all = [Tries::default(); WAYS];
        // After a reset there is another password, or none.
        if !self.erased {
            for (t, l) in all.iter_mut().zip(&self.phones.logins) {
                *t = Tries { failures: l.failures, pause_ms: l.closed_until.saturating_sub(now) };
            }
        }
        self.platform.keep_tries(tries::keep(all));
    }

    fn remember(&mut self, place: Place, phone: Key) {
        let new = self.is_new();
        // Only the PIN decides where a key works. Whoever knows just the password of Bluetooth must not free one.
        if !new && place != Place::Bluetooth {
            let id = device_id(&phone);
            self.config.at_home.retain(|k| *k != id);
            if place == Place::Home {
                self.config.at_home.push(id);
            }
        }
        let (list, most) = match place {
            _ if new => (&mut self.phones.guests, LOGINS),
            Place::Bluetooth => (&mut self.config.bluetooth_phones, PHONES),
            _ => (&mut self.config.phones, PHONES),
        };
        list.retain(|k| *k != phone);
        if list.len() == most {
            list.remove(0);
        }
        list.push(phone);
        if !new {
            self.config.tidy();
            // If this fails, the phone has to log in again after a restart.
            let config = self.config.clone();
            self.save(&config, false);
        }
    }

    fn phone_hello(&mut self, place: Place, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let now = self.platform.now_ms();
        let (head, noise) = packet.split_first_chunk_mut::<9>().ok_or(Rejected)?;
        let [_, a, b, c, d, who @ ..] = *head;
        let known = [&self.config.phones, &self.config.bluetooth_phones, &self.phones.guests].into_iter().flatten();
        let mut all = known.chain(self.config.shares.iter().map(|s| &s.key));
        let phone = *all.find(|k| device_id(k) == who && self.rights(place, k).is_some()).ok_or(Rejected)?;
        drop(all);
        // Only now, so that strangers who make keys up do not use the turn of a phone.
        let phones = &mut self.phones;
        if now < phones.next_hello_at[place as usize] {
            return Err(Rejected);
        }
        phones.next_hello_at[place as usize] = now + HELLO_INTERVAL_MS;
        // One that is there already would end, and somebody else may have chosen its number on purpose.
        let id = u32::from_le_bytes([a, b, c, d]);
        phones.pending.retain(|p| now - p.last_rx < QUIET_MS);
        if phones.active.iter().chain(&phones.pending).any(|p| p.session.id == id && p.place == place) {
            return Err(Rejected);
        }
        let (responder, _) = Responder::read(&self.keys, &phone, &PHONE_PROLOGUE, noise)?;
        // The clock comes along, so that the first request may already be a command.
        let clock = self.clock().to_le_bytes();
        let mut out = vec![0; ANSWER_LEN + clock.len()];
        out[0] = packet::ANSWER;
        out[1..5].copy_from_slice(&[a, b, c, d]);
        let (keys, _) = responder.answer(self.platform.random(), &clock, &mut out[5..])?;
        let session = Session::new(id, keys);
        let pending = &mut self.phones.pending;
        let (mut here, mut all): (Vec<_>, Vec<_>) = take(pending).into_iter().partition(|p| p.place == place);
        if here.len() == PENDING {
            crowd_out(&mut here);
        }
        here.push(Phone { key: phone, place, session, newest_request: 0, last_rx: now });
        all.append(&mut here);
        *pending = all;
        Ok(out)
    }

    fn phone_data(&mut self, place: Place, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let now = self.platform.now_ms();
        let id = session_id(packet).ok_or(Rejected)?;
        let (mut active, mut pending) = (take(&mut self.phones.active), take(&mut self.phones.pending));
        let valid = |p: &Phone| now - p.last_rx < QUIET_MS && self.rights(p.place, &p.key).is_some();
        active.retain(valid);
        pending.retain(valid);
        let phones = &mut self.phones;
        (phones.active, phones.pending) = (active, pending);
        // A session stays where it began, because its rights depend on that.
        let is_it = |p: &Phone| p.session.id == id && p.place == place;
        let plain = match phones.pending.iter().position(is_it) {
            Some(at) => {
                let plain = phones.pending[at].session.open(packet)?;
                if phones.active.len() == SESSIONS {
                    crowd_out(&mut phones.active);
                }
                phones.active.push(phones.pending.remove(at));
                plain
            }
            None => phones.active.iter_mut().find(|p| is_it(p)).ok_or(Rejected)?.session.open(packet)?,
        };
        let at = phones.active.iter().position(is_it).ok_or(Rejected)?;
        // The most recently used one is the last to go.
        let mut phone = phones.active.remove(at);
        phone.last_rx = now;
        phones.latest = phone.key;
        // An open panel keeps a saving device awake: its owner is looking at it.
        self.awake_until = self.awake_until.max(now + COMMAND_MS);

        let answer = self.phone_request(&mut phone, plain);
        let mut out = vec![0; MAX_PACKET];
        let sealed = answer.and_then(|a| phone.session.seal(&a, &mut out));
        self.phones.active.push(phone);
        out.truncate(sealed?);
        Ok(out)
    }

    fn phone_request(&mut self, phone: &mut Phone, plain: &[u8]) -> Result<Vec<u8>, Rejected> {
        let mut r = Reader(plain);
        if r.u8()? != msg::REQ {
            return Err(Rejected);
        }
        let (id, op) = (r.u64()?, r.u8()?);
        let rights = self.rights(phone.place, &phone.key).ok_or(Rejected)?;
        Ok(respond(id, |w| {
            if id <= phone.newest_request {
                return Status::Stale;
            }
            phone.newest_request = id;
            let allowed = match (Op::from_u8(op), rights) {
                (None, _) => false,
                // First, so that nothing below ever opens more to a stranger with a link.
                (Some(op), Rights::One(id)) => match op {
                    Op::Info | Op::State => true,
                    Op::Set => r.0.first() == Some(&id),
                    _ => false,
                },
                (Some(Op::Info | Op::State | Op::Net), _) => true,
                (_, Rights::Watch) => false,
                (Some(Op::Identify), _) => true,
                (Some(op), Rights::Setup) => matches!(op, Op::WifiScan | Op::Setup),
                // These only make sense for a hub, or would lock the owner out: a device asleep, or
                // without a network, or without a PIN.
                (Some(Op::Setup | Op::Refresh | Op::Unpair | Op::WifiClear), _) => false,
                (Some(Op::Set), _) => r.0.first() != Some(&msg::POWER_SAVE),
                (Some(Op::Pin), Rights::All) => r.0.first() != Some(&0),
                (Some(_), rights) => rights == Rights::All,
            };
            if !allowed {
                return Status::Unsupported;
            }
            let only = if let Rights::One(id) = rights { Some(id) } else { None };
            self.execute(op, Some(phone.key), only, &mut r, w).unwrap_or(Status::BadRequest)
        }))
    }
}
