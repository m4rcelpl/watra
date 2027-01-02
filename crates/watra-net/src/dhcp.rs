//! DHCP client, RFC 2131, reduced to discover, request and renew by broadcast.

use crate::wire::udp;
use crate::{Endpoint, Ip, Mac, Transmit};

pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const ACK: u8 = 5;
pub const NAK: u8 = 6;
pub const COOKIE: [u8; 4] = [99, 130, 83, 99];
pub const OPTIONS: usize = 240;

/// What the other options leave free in a message.
const NAME_MAX: usize = 32;

const RETRY_MIN_MS: u64 = 1_000;
const RETRY_MAX_MS: u64 = 4_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Lease {
    pub ip: Ip,
    pub server: Ip,
    pub mask: Ip,
    /// The way to other networks.
    pub router: Option<Ip>,
    pub dns: Option<Ip>,
    pub renew_at: u64,
    pub expires_at: u64,
}

impl Lease {
    /// Whether the address is in the same network, so no router is needed on the way.
    pub(crate) fn is_near(&self, ip: Ip) -> bool {
        (0..4).all(|i| (ip[i] ^ self.ip[i]) & self.mask[i] == 0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Stopped,
    Discovering,
    Requesting { ip: Ip, server: Ip, tries: u8 },
    Bound,
}

pub struct Client {
    mac: Mac,
    state: State,
    lease: Option<Lease>,
    xid: u32,
    next_at: u64,
    backoff: u64,
    /// Every second message asks for a broadcast answer, see [`Client::send`].
    broadcast: bool,
}

impl Client {
    pub fn new(mac: Mac) -> Self {
        Self { mac, state: State::Stopped, lease: None, xid: 0, next_at: 0, backoff: RETRY_MIN_MS, broadcast: false }
    }

    pub fn start(&mut self, now: u64, seed: u32) {
        *self = Self { xid: seed, state: State::Discovering, next_at: now, ..Self::new(self.mac) };
    }

    pub fn stop(&mut self) {
        self.state = State::Stopped;
        self.lease = None;
    }

    pub fn lease(&self) -> Option<Lease> {
        self.lease
    }

    /// `name` is how the router lists this device.
    pub fn poll(&mut self, now: u64, name: &str, tx: &mut impl Transmit) {
        if let Some(l) = self.lease {
            if now >= l.expires_at {
                self.lease = None;
                self.discover(now);
            } else if self.state == State::Bound && now >= l.renew_at {
                self.state = State::Requesting { ip: l.ip, server: l.server, tries: 0 };
                self.xid = self.xid.wrapping_add(1);
                (self.next_at, self.backoff) = (now, RETRY_MIN_MS);
            }
        }
        if now < self.next_at {
            return;
        }
        match &mut self.state {
            State::Stopped | State::Bound => return,
            State::Discovering => self.send(DISCOVER, None, name, tx),
            // While renewing the lease stays valid, so keep asking until it expires.
            State::Requesting { tries, .. } if *tries >= 4 && self.lease.is_none() => {
                self.discover(now);
                return;
            }
            State::Requesting { ip, server, tries } => {
                *tries = tries.saturating_add(1);
                let ask = (*ip, *server);
                self.send(REQUEST, Some(ask), name, tx);
            }
        }
        self.broadcast = !self.broadcast;
        self.next_at = now + self.backoff;
        self.backoff = (self.backoff * 2).min(RETRY_MAX_MS);
    }

    fn discover(&mut self, now: u64) {
        self.state = State::Discovering;
        self.xid = self.xid.wrapping_add(1);
        (self.next_at, self.backoff) = (now, RETRY_MIN_MS);
    }

    /// Asks for an answer to our own address first. An access point repeats such a frame until
    /// it is confirmed, but sends a broadcast only once, and that one is lost when the shared
    /// radio is busy with Bluetooth. Some servers can only broadcast, so the next try allows it.
    fn send(&self, kind: u8, ask: Option<(Ip, Ip)>, name: &str, tx: &mut impl Transmit) {
        let mut m = [0u8; 300];
        m[..4].copy_from_slice(&[1, 1, 6, 0]);
        m[4..8].copy_from_slice(&self.xid.to_be_bytes());
        m[10] = if self.broadcast { 0x80 } else { 0 };
        m[28..34].copy_from_slice(&self.mac);
        m[236..240].copy_from_slice(&COOKIE);
        let mut at = OPTIONS;
        let mut option = |code: u8, data: &[u8]| {
            m[at] = code;
            m[at + 1] = data.len() as u8;
            m[at + 2..at + 2 + data.len()].copy_from_slice(data);
            at += 2 + data.len();
        };
        option(53, &[kind]);
        if let Some((ip, server)) = ask {
            option(50, &ip);
            option(54, &server);
        }
        // A longer one would not fit in the message.
        if (1..=NAME_MAX).contains(&name.len()) {
            option(12, name.as_bytes());
        }
        option(55, &[1, 3, 6, 51, 58]);
        m[at] = 255;
        let all = Endpoint { mac: [0xff; 6], ip: [255; 4], port: 67 };
        udp(self.mac, [0; 4], 68, all, &m, tx);
    }

    pub fn receive(&mut self, now: u64, m: &[u8], name: &str, tx: &mut impl Transmit) {
        if m.len() < OPTIONS
            || m[0] != 2
            || m[4..8] != self.xid.to_be_bytes()
            || m[28..34] != self.mac
            || m[236..240] != COOKIE
        {
            return;
        }
        let (mut kind, mut server, mut lease_s, mut renew_s) = (0, None, 3600u32, None);
        let (mut mask, mut router, mut dns) = ([255, 255, 255, 0], None, None);
        let mut rest = &m[OPTIONS..];
        while let [code, tail @ ..] = rest {
            match *code {
                0 => {
                    rest = tail;
                    continue;
                }
                255 => break,
                _ => (),
            }
            let [len, tail @ ..] = tail else { return };
            let Some((data, tail)) = tail.split_at_checked(*len as usize) else { return };
            rest = tail;
            let word = <[u8; 4]>::try_from(data).ok();
            // There may be several routers and name servers, the best one first.
            let first = data.first_chunk().copied();
            match (*code, data, word) {
                (1, _, Some(v)) => mask = v,
                (3, ..) => router = first,
                (6, ..) => dns = first,
                (53, [k], _) => kind = *k,
                (54, _, Some(ip)) => server = Some(ip),
                (51, _, Some(v)) => lease_s = u32::from_be_bytes(v).max(60),
                (58, _, Some(v)) => renew_s = Some(u32::from_be_bytes(v)),
                _ => (),
            }
        }
        let Some(server) = server else { return };
        let ip: Ip = [m[16], m[17], m[18], m[19]];
        match (self.state, kind) {
            (State::Discovering, OFFER) if ip != [0; 4] => {
                self.state = State::Requesting { ip, server, tries: 0 };
                (self.next_at, self.backoff) = (now, RETRY_MIN_MS);
                self.poll(now, name, tx);
            }
            (State::Requesting { ip: asked, server: from, .. }, ACK) if ip == asked && server == from => {
                let renew = renew_s.unwrap_or(lease_s / 2).clamp(30, lease_s);
                self.lease = Some(Lease {
                    ip,
                    server,
                    mask,
                    router,
                    dns,
                    renew_at: now + u64::from(renew) * 1000,
                    expires_at: now + u64::from(lease_s) * 1000,
                });
                self.state = State::Bound;
            }
            (State::Requesting { server: from, .. }, NAK) if server == from => {
                self.lease = None;
                self.discover(now);
            }
            _ => (),
        }
    }
}
