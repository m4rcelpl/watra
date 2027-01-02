//! Client of Cloudflare Tunnel: makes a server at home reachable from the internet without
//! an open port. Written after the source of cloudflared, because there is no specification.
//!
//! The device opens one connection to Cloudflare, protected by TLS, and proves with a secret
//! which tunnel it is. After that Cloudflare sends requests through this connection, as a
//! client of HTTP/2. Cloudflare can read them, so whatever is secret has its own encryption.
//!
//! There are no sockets here. The owner implements [`Carrier`].
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod cert;
mod crypto;
pub mod download;
mod h2;
mod hpack;
mod rpc;
pub mod tls;

use alloc::{borrow::Cow, format, string::String, vec::Vec};
use h2::Http2;
use tls::Tls;
use watra_proto::{crypto::Key, msg::TunnelState};

pub use h2::Request;

pub const PORT: u16 = 7844;
const HOSTS: [&str; 2] = ["region1.v2.argotunnel.com", "region2.v2.argotunnel.com"];

/// "CloudFlare Origin SSL ECC Certificate Authority", valid until August 2029.
#[rustfmt::skip]
static CLOUDFLARE: cert::Trust = cert::Trust {
    authorities: &[cert::Authority {
        name: "CloudFlare Origin SSL ECC Certificate Authority",
        key: &[
            0x04, 0x91, 0xfa, 0xc1, 0x80, 0x2e, 0xe6, 0x86, 0xb2, 0x19, 0xd4, 0x6d, 0xcc, 0x4a, 0xaf, 0x2f, 0xb4,
            0x2c, 0x45, 0xd9, 0xe0, 0xd6, 0x3a, 0x25, 0x40, 0x2d, 0x49, 0xe0, 0x3a, 0x83, 0xce, 0xca, 0xde, 0x36,
            0x80, 0xc6, 0x92, 0x20, 0xf4, 0x6e, 0x74, 0x3e, 0x89, 0x29, 0x7d, 0x69, 0x21, 0x6d, 0xaa, 0xcb, 0x7e,
            0x97, 0x19, 0xbb, 0x45, 0x00, 0xa1, 0x8c, 0xb6, 0xb2, 0xed, 0x04, 0x84, 0xde, 0xf0,
        ],
    }],
    name: "h2.cftunnel.com",
};

/// The first stream, on which we register.
const CONTROL: &str = "control-stream";
const CONFIGURATION: &str = "update-configuration";
/// Says that the refusal comes from the tunnel, not from the page.
const REFUSED: &str = "{\"src\":\"cloudflared\"}";

/// From the start of a connection to a working tunnel.
const REGISTER_MS: u64 = 15_000;
/// After this long without data we ask whether the other side is still there,
const QUIET_MS: u64 = 15_000;
/// and without an answer the connection is over.
const LOST_MS: u64 = 25_000;
const RETRY_MIN_MS: u64 = 2_000;
const RETRY_MAX_MS: u64 = 60_000;
/// Handed over to TCP at once. More would only wait there.
const QUEUE: usize = 6 * 1024;

/// Why a connection ended: a short code of ours, or a sentence from Cloudflare.
pub type Failure = Cow<'static, str>;

/// Which tunnel, and the proof that it is ours.
#[derive(Clone, Copy)]
pub struct Credentials<'a> {
    pub account: &'a str,
    pub secret: &'a [u8],
    pub id: &'a [u8; 16],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wire {
    Closed,
    Opening,
    Open,
}

/// One TCP connection.
pub trait Carrier {
    /// Finds the address and connects. `random` makes the answers hard to forge.
    fn open(&mut self, host: &str, port: u16, random: Key);
    fn wire(&mut self) -> Wire;
    /// Takes what arrived.
    fn read(&mut self) -> Vec<u8>;
    /// Bytes that were written and not yet delivered.
    fn waiting(&mut self) -> usize;
    fn write(&mut self, data: Vec<u8>);
    fn close(&mut self);
}

/// An open connection to Cloudflare.
struct Session {
    tls: Tls,
    h2: Http2,
    control: Option<u32>,
    answer: Vec<u8>,
    registered: bool,
    started: u64,
    heard: u64,
    asked: bool,
}

pub struct Client {
    session: Option<Session>,
    /// Which of [`HOSTS`] is next.
    host: usize,
    retry_at: u64,
    retry_ms: u64,
    running: bool,
    /// Why the last attempt failed. Empty while the tunnel works.
    pub failure: Failure,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            session: None,
            host: 0,
            retry_at: 0,
            retry_ms: RETRY_MIN_MS,
            running: false,
            failure: Failure::Borrowed(""),
        }
    }
}

impl Client {
    pub fn state(&self) -> TunnelState {
        match &self.session {
            Some(s) if s.registered => TunnelState::Online,
            _ if self.running => TunnelState::Connecting,
            _ => TunnelState::Off,
        }
    }

    /// Ends the tunnel. The next call of [`Client::poll`] starts a new one.
    pub fn stop(&mut self, carrier: &mut impl Carrier) {
        if self.running {
            carrier.close();
            *self = Self::default();
        }
    }

    /// Keeps the tunnel working, one short step at a time, and returns requests from the
    /// internet. Every one of them needs an answer with [`Client::respond`]. Call often.
    pub fn poll(
        &mut self,
        now: u64,
        credentials: Credentials,
        random: &mut dyn FnMut() -> Key,
        carrier: &mut impl Carrier,
    ) -> Vec<Request> {
        self.running = true;
        let Some(session) = &mut self.session else {
            if now >= self.retry_at {
                // A secret that is no valid number is so rare that the next round may repeat it.
                let Some(tls) = Tls::new(&CLOUDFLARE, &random(), &random()) else { return Vec::new() };
                carrier.open(HOSTS[self.host], PORT, random());
                self.session = Some(Session {
                    tls,
                    h2: Http2::new(),
                    control: None,
                    answer: Vec::new(),
                    registered: false,
                    started: now,
                    heard: now,
                    asked: false,
                });
            }
            return Vec::new();
        };
        let was = session.registered;
        match session.poll(now, credentials, carrier) {
            Ok(requests) => {
                if session.registered && !was {
                    (self.retry_ms, self.failure) = (RETRY_MIN_MS, Failure::Borrowed(""));
                }
                requests
            }
            Err(why) => {
                carrier.close();
                self.session = None;
                self.failure = why;
                self.host = (self.host + 1) % HOSTS.len();
                self.retry_at = now + self.retry_ms;
                self.retry_ms = (self.retry_ms * 2).min(RETRY_MAX_MS);
                Vec::new()
            }
        }
    }

    /// Answers one request. `headers` go to the browser.
    pub fn respond(&mut self, stream: u32, status: &str, headers: &[(&str, &str)], body: Cow<'static, [u8]>) {
        let Some(Session { h2, .. }) = &mut self.session else { return };
        let mut packed = String::new();
        for (name, value) in headers {
            if !packed.is_empty() {
                packed.push(';');
            }
            base64(&mut packed, name.as_bytes());
            packed.push(':');
            base64(&mut packed, value.as_bytes());
        }
        let len = format!("{}", body.len());
        let all = [
            (":status", status),
            ("cf-cloudflared-response-headers", &packed),
            ("cf-cloudflared-response-meta", "{\"src\":\"origin\"}"),
            ("content-length", &len),
        ];
        // "Not modified" has no body, and a length would be that of the file.
        h2.respond(stream, if status == "304" { &all[..3] } else { &all });
        h2.send(stream, body, true);
    }
}

impl Session {
    fn poll(
        &mut self,
        now: u64,
        credentials: Credentials,
        carrier: &mut impl Carrier,
    ) -> Result<Vec<Request>, Failure> {
        if !self.registered && now - self.started >= REGISTER_MS {
            return Err("Timeout".into());
        }
        match carrier.wire() {
            Wire::Opening => return Ok(Vec::new()),
            Wire::Closed if self.tls.is_open() => return Err("Lost".into()),
            Wire::Closed => return Err("NoConnection".into()),
            Wire::Open => (),
        }
        // Everything that arrives can add something to send, so while the other side takes nothing,
        // we take nothing either.
        let full = self.h2.waiting() >= QUEUE;
        let mut plain = if full { None } else { self.tls.poll()? };
        if plain.is_none() && !full {
            // Only now, so that at most one record waits here. The rest waits in the TCP window,
            // and that slows the other side down.
            let data = carrier.read();
            if !data.is_empty() {
                (self.heard, self.asked) = (now, false);
                self.tls.receive(&data)?;
                plain = self.tls.poll()?;
            }
        }
        let mut requests = Vec::new();
        if let Some(plain) = plain {
            requests = self.h2.receive(&plain)?;
            requests.retain_mut(|r| self.is_foreign(r, credentials));
            self.register()?;
        }
        if self.tls.is_open() {
            let quiet = now - self.heard;
            if quiet >= LOST_MS {
                return Err("Lost".into());
            }
            if quiet >= QUIET_MS && !self.asked {
                self.asked = true;
                self.h2.ping();
            }
            while carrier.waiting() + self.tls.output().len() < QUEUE {
                let frame = self.h2.output();
                if frame.is_empty() {
                    break;
                }
                self.tls.send(&frame);
            }
        }
        let out = core::mem::take(self.tls.output());
        if !out.is_empty() {
            carrier.write(out);
        }
        Ok(requests)
    }

    /// Answers the requests of Cloudflare itself. True for all the others.
    fn is_foreign(&mut self, r: &Request, credentials: Credentials) -> bool {
        match r.upgrade.as_deref() {
            Some(CONTROL) if self.control.is_none() => {
                self.control = Some(r.stream);
                self.h2.respond(r.stream, &[(":status", "200")]);
                self.h2.send(r.stream, rpc::register(credentials), false);
            }
            Some(CONFIGURATION) => {
                // Rules which address leads where. We have one place only, so just agree.
                let answer = format!("{{\"lastAppliedVersion\":{},\"err\":null}}", version(&r.body));
                self.h2.respond(r.stream, &[(":status", "200")]);
                self.h2.send(r.stream, answer.into_bytes(), true);
            }
            Some(_) => {
                // A WebSocket, for example. Without the second line the browser would wait.
                self.h2.respond(r.stream, &[(":status", "502"), ("cf-cloudflared-response-meta", REFUSED)]);
                self.h2.send(r.stream, &[][..], true);
            }
            None => return true,
        }
        false
    }

    fn register(&mut self) -> Result<(), Failure> {
        let Some(control) = self.control else { return Ok(()) };
        self.answer.extend(self.h2.take(control));
        if rpc::receive(&mut self.answer)? && !self.registered {
            self.registered = true;
            self.h2.send(control, rpc::finish(), false);
        }
        Ok(())
    }
}

/// The number after the first `"version":`.
fn version(json: &[u8]) -> u32 {
    let key = b"\"version\":";
    let start = json.windows(key.len()).position(|w| w == key).map_or(json.len(), |at| at + key.len());
    let digits = json[start..].iter().skip_while(|b| **b == b' ').take_while(|b| b.is_ascii_digit());
    digits.fold(0, |n: u32, d| n.wrapping_mul(10).wrapping_add(u32::from(d - b'0')))
}

/// Without the padding.
fn base64(out: &mut String, data: &[u8]) {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for part in data.chunks(3) {
        let n = part.iter().fold(0, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        (0..=part.len()).for_each(|i| out.push(LETTERS[(n >> (18 - 6 * i)) as usize & 63].into()));
    }
}

#[cfg(test)]
mod tests;
