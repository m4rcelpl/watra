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
//! A session is worth as much as its key: every packet checks that the device still knows it.

use alloc::{vec, vec::Vec};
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

use crate::{ANSWER_LEN, COMMAND_MS, HELLO_INTERVAL_MS, Node, Platform, config::PHONES, respond};

pub const QUIET_MS: u64 = 10_000;
/// Phones at the same time.
const SESSIONS: usize = 4;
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
}

struct Phone {
    key: Key,
    session: Session,
    newest_request: u64,
    last_rx: u64,
}

struct Login {
    number: u32,
    expires: u64,
    /// What it started with. The login is worthless as soon as another password is needed.
    password: Key,
    device: login::Device,
}

#[derive(Default)]
struct Logins {
    next_at: u64,
    pending: Vec<Login>,
    failures: u32,
    closed_until: u64,
}

#[derive(Default)]
pub struct Phones {
    active: Vec<Phone>,
    /// Answered, but the phone has not proven yet that it received the answer.
    pending: Option<Phone>,
    next_hello_at: [u64; 3],
    logins: [Logins; 3],
    /// Phones that may set a new device up. The one that did it may watch until the network of the
    /// device ends, and then has to log in like any other. Their keys are never saved.
    pub guests: Vec<Key>,
}

/// The number that connects the packets of one login, and the rest.
fn numbered<const N: usize>(packet: &[u8]) -> Result<(u32, [u8; N]), Rejected> {
    let mut r = Reader(packet.get(1..).ok_or(Rejected)?);
    let parts = (r.u32()?, r.array()?);
    if r.0.is_empty() { Ok(parts) } else { Err(Rejected) }
}

/// Whether this answer goes only to somebody who proved to be a phone of the owner.
pub fn is_proof(answer: &[u8]) -> bool {
    matches!(answer.first(), Some(&(packet::DATA | packet::LOGIN_DONE)))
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
                Place::Internet => self.has_panel(),
                Place::Home => self.has_panel() || self.is_new(),
            }
    }

    /// A phone from Bluetooth does not open the panel: that takes a PIN.
    pub(crate) fn has_panel(&self) -> bool {
        self.config.pin.is_some()
    }

    /// The password that a login from there needs now.
    fn password(&self, place: Place) -> Option<Key> {
        match place {
            Place::Bluetooth => self.config.bluetooth,
            Place::Home if self.is_new() => Some(login::verifier("")),
            _ => self.config.pin,
        }
    }

    /// Phones that may have a session now.
    fn known(&self) -> Vec<Key> {
        let guests: &[Key] = if self.wants_setup_network() { &self.phones.guests } else { &[] };
        [&self.config.phones, guests].concat()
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
            Some(&packet::DATA) => self.phone_data(packet).ok(),
            _ => None,
        }
    }

    fn login(&mut self, place: Place, packet: &[u8]) -> Result<Vec<u8>, Rejected> {
        let password = self.password(place).ok_or(Rejected)?;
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
        l.pending.push(Login { number, expires: now + LOGIN_MS, password, device });
        Ok(out)
    }

    fn login_proof(&mut self, place: Place, packet: &[u8]) -> Result<Vec<u8>, Rejected> {
        let (number, proof) = numbered(packet)?;
        let now = self.platform.now_ms();
        let password = self.password(place);
        let l = &mut self.phones.logins[place as usize];
        if now < l.closed_until {
            return Ok(refused(l.closed_until - now));
        }
        l.pending.retain(|p| p.expires > now && Some(p.password) == password);
        let at = l.pending.iter().position(|p| p.number == number).ok_or(Rejected)?;
        let Ok((phone, done)) = l.pending.remove(at).device.finish(&proof, &self.keys.public) else {
            l.failures = l.failures.saturating_add(1);
            let pause = match l.failures.checked_sub(FREE_FAILURES) {
                None => 0,
                Some(n) => (FIRST_PAUSE_MS << n.min(10)).min(LONGEST_PAUSE_MS),
            };
            l.closed_until = now + pause;
            return Ok(refused(pause));
        };
        l.failures = 0;
        self.remember(phone);
        let mut out = vec![packet::LOGIN_DONE];
        out.extend(number.to_le_bytes());
        out.extend(done);
        Ok(out)
    }

    fn remember(&mut self, phone: Key) {
        let new = self.is_new();
        let (list, most) = if new { (&mut self.phones.guests, LOGINS) } else { (&mut self.config.phones, PHONES) };
        list.retain(|k| *k != phone);
        if list.len() == most {
            list.remove(0);
        }
        list.push(phone);
        if !new {
            self.platform.save(&self.config, false);
        }
    }

    fn phone_hello(&mut self, place: Place, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let now = self.platform.now_ms();
        let next_at = &mut self.phones.next_hello_at[place as usize];
        if now < *next_at {
            return Err(Rejected);
        }
        *next_at = now + HELLO_INTERVAL_MS;
        let (head, noise) = packet.split_first_chunk_mut::<9>().ok_or(Rejected)?;
        let [_, a, b, c, d, who @ ..] = *head;
        let phone = *self.known().iter().find(|k| device_id(k) == who).ok_or(Rejected)?;
        let (responder, _) = Responder::read(&self.keys, &phone, &PHONE_PROLOGUE, noise)?;
        let mut out = vec![0; ANSWER_LEN];
        out[0] = packet::ANSWER;
        out[1..5].copy_from_slice(&[a, b, c, d]);
        let (keys, _) = responder.answer(self.platform.random(), &[], &mut out[5..])?;
        let session = Session::new(u32::from_le_bytes([a, b, c, d]), keys);
        self.phones.pending = Some(Phone { key: phone, session, newest_request: 0, last_rx: now });
        Ok(out)
    }

    fn phone_data(&mut self, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let now = self.platform.now_ms();
        let id = session_id(packet).ok_or(Rejected)?;
        let known = self.known();
        let phones = &mut self.phones;
        let valid = |p: &Phone| now - p.last_rx < QUIET_MS && known.contains(&p.key);
        phones.active.retain(valid);
        phones.pending.take_if(|p| !valid(p));
        let plain = match &mut phones.pending {
            Some(p) if p.session.id == id => {
                let plain = p.session.open(packet)?;
                // A second session with the same number would never be found.
                phones.active.retain(|p| p.session.id != id);
                if phones.active.len() == SESSIONS {
                    phones.active.remove(0);
                }
                phones.active.extend(phones.pending.take());
                plain
            }
            _ => phones.active.iter_mut().find(|p| p.session.id == id).ok_or(Rejected)?.session.open(packet)?,
        };
        let at = phones.active.iter().position(|p| p.session.id == id).ok_or(Rejected)?;
        // The most recently used one is the last to go.
        let mut phone = phones.active.remove(at);
        phone.last_rx = now;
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
        Ok(respond(id, |w| {
            if id <= phone.newest_request {
                return Status::Stale;
            }
            phone.newest_request = id;
            let allowed = match Op::from_u8(op) {
                None => false,
                Some(Op::Info | Op::State | Op::Net | Op::Identify | Op::WifiScan) => true,
                Some(op) if !self.config.phones.contains(&phone.key) => op == Op::Setup && self.is_new(),
                // These only make sense for a hub, or would lock the owner out: a device asleep, or
                // without a network, or without a PIN.
                Some(Op::Setup | Op::Refresh | Op::Unpair | Op::WifiClear) => false,
                Some(Op::Set) => r.0.first() != Some(&msg::POWER_SAVE),
                Some(Op::Pin) => r.0.first() != Some(&0),
                Some(_) => true,
            };
            if !allowed {
                return Status::Unsupported;
            }
            self.execute(op, Some(phone.key), &mut r, w).unwrap_or(Status::BadRequest)
        }))
    }
}
