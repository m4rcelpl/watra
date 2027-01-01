//! The device as a switch in Apple Home, without a hub and without a cloud.
//!
//! This is the HomeKit Accessory Protocol over IP, for one switch. There are no sockets here: whoever
//! uses [`Server`] gives it what arrives on each connection and sends what comes out. Apple Home finds
//! the device through DNS-SD, with the service [`SERVICE`] and the text of [`Server::text`].
//!
//! The session of Watra is not used here, because Apple decides how its phones talk. This one is
//! encrypted and proves both sides too. Without a proof a phone gets only the pairing, and only until the first one is done.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod accessory;
mod channel;
mod crypto;
mod http;
mod pair;
mod srp;
mod tlv;

use accessory::Events;
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use channel::Channel;
use crypto::Identity;
use http::{MAX_REQUEST, Request, Response};
use pair::{Error, Setup, Verify, failure};
use tlv::Tlv;
use watra_json::{Json, map};
use watra_proto::{
    crypto::{Key, Rejected},
    msg::PRESS_MS,
};

pub use pair::PAIRINGS;

pub const SERVICE: &str = "_hap";
/// Any free one will do, because the announcement tells it.
pub const PORT: u16 = 8481;
/// Phones that are connected and have proven who they are. As many as Apple asks for.
pub const CLIENTS: usize = 8;
/// One more connection is for somebody who has yet to prove it, so that known phones cannot keep the others out.
const PLACES: usize = CLIENTS + 1;
/// After this many wrong codes the pairing is over until the next start.
const TRIES: u8 = 100;
/// Time for one pairing, with a person who types the code.
const SETUP_MS: u64 = 120_000;
/// How long somebody may stay connected without saying who they are.
const STRANGER_MS: u64 = 30_000;
/// What a stranger may send without waiting for an answer. The messages of a pairing are below 1 kB.
const STRANGER_INPUT: usize = 2048;
/// Between two phones that say who they are. The computation holds up everything else for a moment, and
/// nobody has proven anything before it.
const VERIFY_MS: u64 = 100;
/// Bits of a power for one round. One takes about 2 ms on the microcontroller, and the relays must not wait.
const BITS: usize = 2;
/// Switch. Only decides which picture the phone shows during the pairing.
const CATEGORY: u64 = 8;

/// A phone or a home hub that may use the device.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Pairing {
    pub id: String,
    pub key: Key,
    /// May let others in, and out.
    pub admin: bool,
}

/// What the server needs from the device.
pub trait Device {
    /// Cryptographically secure random bytes.
    fn random(&mut self) -> Key;
    fn name(&self) -> String;
    fn model(&self) -> &str;
    /// Numbers with dots, as in `1.2.3`.
    fn firmware(&self) -> &str;

    fn is_on(&mut self) -> bool;
    /// Returns false when that did not work. A button with a pulse goes back by itself.
    fn switch(&mut self, on: bool) -> bool;
    fn identify(&mut self);

    fn pairings(&self) -> &[Pairing];
    /// Returns false when they would not survive a restart.
    fn save(&mut self, pairings: Vec<Pairing>) -> bool;
}

/// One connection.
struct Client {
    id: u32,
    since: u64,
    /// As it arrived.
    raw: Vec<u8>,
    /// Decrypted.
    input: Vec<u8>,
    out: Vec<u8>,
    closed: bool,
    verify: Option<Verify>,
    /// The name of the phone, once it has proven it.
    secure: Option<(String, Channel)>,
    events: Events,
    /// Announced by the phone: the number of the next write, and until when it counts.
    timed: Option<(Json, u64)>,
}

impl Client {
    /// What was not handled yet and can be read.
    fn readable(&mut self) -> &mut Vec<u8> {
        if self.secure.is_some() { &mut self.input } else { &mut self.raw }
    }

    fn send(&mut self, data: Vec<u8>) {
        match &mut self.secure {
            Some((_, channel)) => self.out.extend(channel.seal(&data)),
            None => self.out.extend(data),
        }
    }
}

pub struct Server {
    /// Empty once it has done its work.
    code: String,
    identity: Identity,
    clients: Vec<Client>,
    /// The connection that pairs, since when, and how far it is.
    setup: Option<(u32, u64, Box<Setup>)>,
    failures: u8,
    /// When the next phone may say who it is.
    verify_at: u64,
}

/// Whether this looks like `123-45-678`, and is none of the codes that Apple forbids.
fn is_code(code: &str) -> bool {
    let digits: Vec<u8> = code.bytes().filter(|b| *b != b'-').collect();
    let shape = code.len() == 10 && code.bytes().enumerate().all(|(i, b)| (b == b'-') == matches!(i, 3 | 6));
    let same = digits.windows(2).all(|w| w[0] == w[1]);
    shape && digits.iter().all(u8::is_ascii_digit) && !same && !matches!(&digits[..], b"12345678" | b"87654321")
}

/// A code that nobody can guess.
pub fn new_code(mut random: impl FnMut() -> Key) -> String {
    loop {
        let [a, b, c, d, ..] = random();
        let n = u32::from_le_bytes([a, b, c, d]);
        let code = format!("{:03}-{:02}-{:03}", n / 100_000 % 1000, n / 1000 % 100, n % 1000);
        // Above that some codes would come more often than others.
        if n < 4_200_000_000 && is_code(&code) {
            return code;
        }
    }
}

impl Server {
    /// `code` lets the first phone in. It may be empty when there are phones already. `secret` is the
    /// one of the device.
    pub fn new(code: &str, secret: &Key) -> Self {
        Self {
            code: code.into(),
            identity: Identity::new(secret),
            clients: Vec::new(),
            setup: None,
            failures: 0,
            verify_at: 0,
        }
    }

    /// Whether no phone that has proven itself still waits for something, not even for the last answer.
    pub fn is_idle(&self) -> bool {
        self.clients.iter().all(|c| c.secure.is_none())
    }

    /// The name of the device for Apple Home.
    pub fn id(&self) -> &str {
        &self.identity.id
    }

    /// What the phone finds in the QR code.
    pub fn link(&self) -> String {
        let code = self.code.bytes().filter(u8::is_ascii_digit).fold(0, |n, b| n * 10 + u64::from(b - b'0'));
        // The bit in the middle says that we are found over the network, not over Bluetooth.
        let mut number = CATEGORY << 31 | 1 << 28 | code;
        let mut text = [b'0'; 9];
        for c in text.iter_mut().rev() {
            *c = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"[(number % 36) as usize];
            number /= 36;
        }
        format!("X-HM://{}{}", text.map(char::from).iter().collect::<String>(), self.identity.setup)
    }

    /// What everybody in the network may know, for DNS-SD. Announce it again when it changes.
    pub fn text(&self, device: &impl Device) -> Vec<String> {
        let hash = crypto::sha512(&[self.identity.setup.as_bytes(), self.id().as_bytes()]);
        let free = device.pairings().is_empty() as u8;
        vec![
            // The list of services and the state never change their numbers.
            "c#=1".into(),
            "s#=1".into(),
            "ff=0".into(),
            "pv=1.1".into(),
            format!("id={}", self.id()),
            format!("md={}", device.model()),
            format!("sf={free}"),
            format!("ci={CATEGORY}"),
            format!("sh={}", base64([hash[0], hash[1], hash[2], hash[3]])),
        ]
    }

    /// Whether this connection was opened here, even when it is closed by now.
    pub fn knows(&self, id: u32) -> bool {
        self.clients.iter().any(|c| c.id == id)
    }

    /// Forgets the connections that do not exist any more.
    pub fn retain(&mut self, mut is_there: impl FnMut(u32) -> bool) {
        self.clients.retain(|c| is_there(c.id));
        self.setup.take_if(|s| !is_there(s.0));
    }

    /// A new connection. Returns false when there is no room, and then it has to be closed.
    pub fn open(&mut self, id: u32, now: u64) -> bool {
        if self.clients.iter().filter(|c| !c.closed).count() >= PLACES {
            // Somebody in the network must not lock out the owner with empty connections.
            let pairs = |c: &Client| self.setup.as_ref().is_some_and(|s| s.0 == c.id);
            let strangers = self.clients.iter().filter(|c| !c.closed && c.secure.is_none() && !pairs(c));
            let Some(oldest) = strangers.min_by_key(|c| c.since).map(|c| c.id) else { return false };
            self.close(oldest);
        }
        self.clients.push(Client {
            id,
            since: now,
            raw: Vec::new(),
            input: Vec::new(),
            out: Vec::new(),
            closed: false,
            verify: None,
            secure: None,
            events: Events::default(),
            timed: None,
        });
        true
    }

    /// Called when the connection `id` has proven who it is. When there are too many, the phone with the most of
    /// them loses its oldest one. Otherwise one guest could hold all places.
    fn share_places(&mut self, id: u32) {
        let who = |c: &Client| c.secure.as_ref().filter(|_| !c.closed).map(|s| s.0.clone());
        let proven: Vec<String> = self.clients.iter().filter_map(who).collect();
        if proven.len() <= CLIENTS {
            return;
        }
        let held = |c: &Client| who(c).map(|w| proven.iter().filter(|p| **p == w).count());
        let others = self.clients.iter().filter(|c| c.id != id);
        let most = others.filter_map(|c| Some((held(c)?, core::cmp::Reverse(c.since), c.id))).max();
        if let Some((.., oldest)) = most {
            self.close(oldest);
        }
    }

    /// Nothing more comes from this connection, and nothing more goes there.
    pub fn close(&mut self, id: u32) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            c.closed = true;
            (c.raw, c.input, c.out) = Default::default();
        }
        self.setup.take_if(|s| s.0 == id);
    }

    pub fn receive(&mut self, id: u32, data: &[u8]) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            // Nobody has a reason to send that much without waiting for an answer.
            let most = if c.secure.is_some() { 2 * MAX_REQUEST } else { STRANGER_INPUT };
            c.closed |= c.raw.len() + data.len() > most;
            if !c.closed {
                c.raw.extend(data);
            }
        }
    }

    /// What has to be sent on this connection. None when it is over: close it, and call [`Server::close`].
    pub fn output(&mut self, id: u32) -> Option<Vec<u8>> {
        let c = self.clients.iter_mut().find(|c| c.id == id)?;
        if c.closed && c.out.is_empty() { None } else { Some(core::mem::take(&mut c.out)) }
    }

    /// Does what is due, and never takes long. Call often.
    pub fn poll(&mut self, now: u64, device: &mut impl Device) {
        self.continue_setup(now);
        let (before, mut verified) = (self.verify_at, None);
        for at in 0..self.clients.len() {
            let c = &mut self.clients[at];
            let waits = self.setup.as_ref().is_some_and(|s| s.0 == c.id);
            c.closed |= c.secure.is_none() && !waits && now.saturating_sub(c.since) >= STRANGER_MS;
            // Whoever was thrown out hears nothing more. The answer to their last request is already out.
            c.closed |= c.secure.as_ref().is_some_and(|(who, _)| !device.pairings().iter().any(|p| p.id == *who));
            if !c.closed && self.request(at, now, device).is_err() {
                self.clients[at].closed = true;
            }
            if verified.is_none() && self.verify_at != before {
                verified = Some(at);
            }
        }
        // To the end of the line, so that nobody who asks all the time keeps the others waiting.
        if let Some(at) = verified {
            self.clients[at..].rotate_left(1);
        }
        for c in self.clients.iter_mut().filter(|c| c.secure.is_some() && !c.closed && c.events.wanted) {
            let on = device.is_on();
            if c.events.seen != on {
                c.events.seen = on;
                c.send(Response::event(&accessory::changed(on)));
            }
        }
    }

    fn continue_setup(&mut self, now: u64) {
        let Some((id, since, setup)) = &mut self.setup else { return };
        let Some(answer) = (0..BITS).find_map(|_| setup.step()) else {
            if now.saturating_sub(*since) >= SETUP_MS {
                let id = *id;
                self.close(id);
            }
            return;
        };
        let id = *id;
        let answer = answer.unwrap_or_else(|_| {
            self.failures += 1;
            self.setup = None;
            failure(4, Error::Authentication)
        });
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            c.since = now;
            c.send(Response::tlv(answer).encode());
        }
    }

    /// Handles at most one request. An error ends the connection.
    fn request(&mut self, at: usize, now: u64, device: &mut impl Device) -> Result<(), Rejected> {
        let c = &mut self.clients[at];
        if let Some((_, channel)) = &mut c.secure {
            while c.input.len() < MAX_REQUEST
                && let Some(piece) = channel.open(&mut c.raw)?
            {
                c.input.extend(piece);
            }
        }
        let input = core::mem::take(c.readable());
        let Some(r) = Request::parse(&input)? else {
            *c.readable() = input;
            return Ok(());
        };
        let begins = |body| Tlv::parse(body).is_ok_and(|t| t.byte(tlv::STATE) == Ok(1));
        if c.secure.is_none() && r.path == "/pair-verify" && begins(r.body) {
            if now < self.verify_at {
                *c.readable() = input;
                return Ok(());
            }
            self.verify_at = now + VERIFY_MS;
        }
        *c.readable() = input[r.len..].to_vec();
        if c.secure.is_some() {
            let response = self.trusted(at, now, &r, device);
            self.clients[at].send(response.encode());
        } else if let Some((response, secure)) = self.stranger(at, now, &r, device) {
            // After the last message of the check everything is encrypted, but not this answer to it.
            let c = &mut self.clients[at];
            c.send(response.encode());
            c.secure = secure;
            if c.secure.is_some() {
                let id = c.id;
                self.share_places(id);
            }
        }
        Ok(())
    }

    /// Somebody who has not proven anything. None means that the answer comes later.
    fn stranger(
        &mut self,
        at: usize,
        now: u64,
        r: &Request,
        device: &mut impl Device,
    ) -> Option<(Response, Option<(String, Channel)>)> {
        let bad = Some((Response::empty("400 Bad Request"), None));
        let request = Tlv::parse(r.body);
        match (r.method, r.path) {
            ("POST", "/identify") if device.pairings().is_empty() => {
                device.identify();
                Some((Response::empty("204 No Content"), None))
            }
            ("POST", "/identify") => Some((Response::json("400 Bad Request", &map! { "status": -70401 }), None)),
            ("POST", "/pair-setup") => {
                let Ok(request) = request else { return bad };
                let Ok(state) = request.byte(tlv::STATE) else { return bad };
                let answer = self.pair(at, now, state, &request, device);
                answer.map(|a| (Response::tlv(a), None))
            }
            ("POST", "/pair-verify") => {
                let Ok(request) = request else { return bad };
                let c = &mut self.clients[at];
                let (state, verify) = (request.byte(tlv::STATE), c.verify.take());
                let refused = |state| Some((Response::tlv(failure(state, Error::Authentication)), None));
                match (state, verify) {
                    (Ok(1), _) => match Verify::start(&request, &self.identity, &device.random()) {
                        Ok((verify, answer)) => {
                            c.verify = Some(verify);
                            Some((Response::tlv(answer), None))
                        }
                        Err(_) => refused(2),
                    },
                    (Ok(3), Some(verify)) => match verify.finish(&request, device.pairings()) {
                        Ok((who, shared)) => {
                            let answer = tlv::encode(&[(tlv::STATE, &[4])]);
                            Some((Response::tlv(answer), Some((who, Channel::new(&shared)))))
                        }
                        Err(_) => refused(4),
                    },
                    _ => bad,
                }
            }
            _ => Some((Response::empty("470 Connection Authorization Required"), None)),
        }
    }

    /// `POST /pair-setup`.
    fn pair(&mut self, at: usize, now: u64, state: u8, request: &Tlv, device: &mut impl Device) -> Option<Vec<u8>> {
        let id = self.clients[at].id;
        // Asked every time: another phone may have been faster.
        if !device.pairings().is_empty() || self.code.is_empty() {
            self.setup = None;
            return Some(failure(state.saturating_add(1), Error::Unavailable));
        }
        match state {
            1 if self.failures >= TRIES => Some(failure(2, Error::MaxTries)),
            1 if self.setup.as_ref().is_some_and(|s| s.0 != id) => Some(failure(2, Error::Busy)),
            1 => {
                let random = [device.random(), device.random()];
                // Starting again and again does not give more time, or nobody else could ever pair.
                let since = self.setup.as_ref().map_or(now, |s| s.1);
                self.setup = Some((id, since, Box::new(Setup::new(&self.code, random))));
                None
            }
            3 | 5 => {
                let ours = self.setup.as_mut().filter(|s| s.0 == id);
                let refused = Some(failure(state + 1, Error::Authentication));
                let Some((_, since, setup)) = ours else { return refused };
                if state == 3 {
                    if setup.proof(request).is_ok() {
                        // Whoever took long to type the code still gets the answer.
                        *since = now;
                        return None;
                    }
                    self.failures += 1;
                    self.setup = None;
                    return refused;
                }
                let answer = setup.finish(request, &self.identity, device);
                self.setup = None;
                self.clients[at].since = now;
                if answer.is_ok() {
                    self.code.clear();
                }
                Some(answer.unwrap_or_else(|e| failure(6, e)))
            }
            _ => Some(failure(state.saturating_add(1), Error::Unknown)),
        }
    }

    /// A phone that has proven who it is.
    fn trusted(&mut self, at: usize, now: u64, r: &Request, device: &mut impl Device) -> Response {
        let c = &mut self.clients[at];
        let body = || core::str::from_utf8(r.body).ok().and_then(Json::parse);
        let bad = Response::json("400 Bad Request", &map! { "status": -70410 });
        let done = Response::empty("204 No Content");
        match (r.method, r.path) {
            ("GET", "/accessories") => Response::json("200 OK", &accessory::all(&self.identity.id, device)),
            ("GET", "/characteristics") => match accessory::get(r.query, &self.identity.id, c.events.wanted, device) {
                Some((true, answer)) => Response::json("200 OK", &answer),
                Some((false, answer)) => Response::json("207 Multi-Status", &answer),
                None => bad,
            },
            ("PUT", "/characteristics") => match body() {
                Some(body) if accessory::is_short(&body) => {
                    let timed = c.timed.take();
                    let in_time = match body.get("pid") {
                        Json::Null => None,
                        pid => Some(timed.is_some_and(|(known, until)| known == *pid && now <= until)),
                    };
                    match accessory::put(&body, in_time, &mut c.events, device) {
                        None => done,
                        Some(answer) => Response::json("207 Multi-Status", &answer),
                    }
                }
                _ => bad,
            },
            // The next write counts only for a short time, so that a gate does not move when a bad
            // network delivers it much later.
            ("PUT", "/prepare") => match body().map(|b| (b.get("pid").clone(), b.get("ttl").int::<u32>())) {
                Some((pid @ Json::Num(_), Some(ttl))) => {
                    c.timed = Some((pid, now + u64::from(ttl.min(PRESS_MS))));
                    Response::json("200 OK", &map! { "status": 0 })
                }
                _ => bad,
            },
            ("POST", "/pairings") => {
                let who = c.secure.as_ref().map(|s| s.0.clone()).unwrap_or_default();
                let answer = Tlv::parse(r.body).map_err(|_| Error::Unknown);
                let answer = answer.and_then(|t| pair::manage(&t, &who, device));
                Response::tlv(answer.unwrap_or_else(|e| failure(2, e)))
            }
            ("POST", "/identify") => Response::json("400 Bad Request", &map! { "status": -70401 }),
            _ => Response::empty("404 Not Found"),
        }
    }
}

fn base64(data: [u8; 4]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = u64::from(u32::from_be_bytes(data)) << 4;
    let letter = |i: u32| char::from(LETTERS[(bits >> (30 - 6 * i) & 63) as usize]);
    (0..6).map(letter).chain(['=', '=']).collect()
}

#[cfg(test)]
mod tests;
