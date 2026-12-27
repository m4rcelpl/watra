//! The web panel: a browser talks to the device directly, without a hub.
//!
//! HTTP only carries the same sealed packets as the other links, so whoever listens or sends
//! forged requests gets nothing. The browser holds a key of its own, which the hub made, and
//! may do less than the hub: read, switch and blink.
//!
//! There is no clock to compare here, so instead of a growing timestamp the limits are these:
//! a repeated hello never becomes a session, requests in a session have growing numbers, and
//! a session without traffic ends after [`QUIET_MS`]. A command that somebody held back is
//! worthless after that time.

use alloc::{vec, vec::Vec};
use watra_proto::{
    MAX_PACKET, WEB_PROLOGUE,
    codec::Reader,
    crypto::Rejected,
    msg::{self, Op, Status},
    noise::Responder,
    packet,
    session::{Session, session_id},
};

use crate::{ANSWER_LEN, COMMAND_MS, HELLO_INTERVAL_MS, Node, Platform, respond};

pub const QUIET_MS: u64 = 10_000;
/// Browsers at the same time.
const SESSIONS: usize = 4;

struct Browser {
    session: Session,
    newest_request: u64,
    last_rx: u64,
}

#[derive(Default)]
pub struct Sessions {
    active: Vec<Browser>,
    /// Answered, but the browser has not proven yet that it received the answer.
    pending: Option<Session>,
    /// For the home network and for the internet, so that strangers there cannot lock the
    /// people at home out.
    next_hello_at: [u64; 2],
}

impl<P: Platform> Node<P> {
    /// Whether the device should serve the panel at all.
    pub fn has_web(&self) -> bool {
        self.config.web.is_some() && self.sleep_at.is_none()
    }

    /// Handles one packet from a browser and returns the answer. None means refused.
    pub fn receive_web(&mut self, internet: bool, packet: &mut [u8]) -> Option<Vec<u8>> {
        if !self.has_web() {
            return None;
        }
        match packet.first() {
            Some(&packet::HELLO) => self.web_hello(internet, packet).ok(),
            Some(&packet::DATA) => self.web_data(packet).ok(),
            _ => None,
        }
    }

    fn web_hello(&mut self, internet: bool, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let browser = self.config.web.ok_or(Rejected)?;
        let now = self.platform.now_ms();
        let next_at = &mut self.web.next_hello_at[usize::from(internet)];
        if now < *next_at {
            return Err(Rejected);
        }
        *next_at = now + HELLO_INTERVAL_MS;
        let id: [u8; 4] = *packet.get(1..5).and_then(|b| b.first_chunk()).ok_or(Rejected)?;
        let (responder, _) = Responder::read(&self.keys, &browser, &WEB_PROLOGUE, &mut packet[5..])?;
        let mut out = vec![0; ANSWER_LEN];
        out[0] = packet::ANSWER;
        out[1..5].copy_from_slice(&id);
        let (keys, _) = responder.answer(self.platform.random(), &[], &mut out[5..])?;
        self.web.pending = Some(Session::new(u32::from_le_bytes(id), keys));
        Ok(out)
    }

    fn web_data(&mut self, packet: &mut [u8]) -> Result<Vec<u8>, Rejected> {
        let now = self.platform.now_ms();
        let id = session_id(packet).ok_or(Rejected)?;
        self.web.active.retain(|b| now - b.last_rx < QUIET_MS);
        let plain = match &mut self.web.pending {
            Some(s) if s.id == id => {
                let plain = s.open(packet)?;
                // A second session with the same number would never be found.
                self.web.active.retain(|b| b.session.id != id);
                if self.web.active.len() == SESSIONS {
                    self.web.active.remove(0);
                }
                let session = self.web.pending.take().ok_or(Rejected)?;
                self.web.active.push(Browser { session, newest_request: 0, last_rx: now });
                plain
            }
            _ => self.web.active.iter_mut().find(|b| b.session.id == id).ok_or(Rejected)?.session.open(packet)?,
        };
        let at = self.web.active.iter().position(|b| b.session.id == id).ok_or(Rejected)?;
        // The most recently used one is the last to go.
        let mut browser = self.web.active.remove(at);
        browser.last_rx = now;
        // An open panel keeps a saving device awake: its owner is looking at it.
        self.awake_until = self.awake_until.max(now + COMMAND_MS);

        let answer = self.web_request(&mut browser, plain);
        let mut out = vec![0; MAX_PACKET];
        let sealed = answer.and_then(|a| browser.session.seal(&a, &mut out));
        self.web.active.push(browser);
        out.truncate(sealed?);
        Ok(out)
    }

    fn web_request(&mut self, browser: &mut Browser, plain: &[u8]) -> Result<Vec<u8>, Rejected> {
        let mut r = Reader(plain);
        if r.u8()? != msg::REQ {
            return Err(Rejected);
        }
        let (id, op) = (r.u64()?, r.u8()?);
        Ok(respond(id, |w| {
            if id <= browser.newest_request {
                return Status::Stale;
            }
            browser.newest_request = id;
            // Settings stay with the hub. That includes power saving, which would end the panel.
            let allowed = match Op::from_u8(op) {
                Some(Op::Info | Op::State | Op::Identify) => true,
                Some(Op::Set) => r.0.first() != Some(&msg::POWER_SAVE),
                _ => false,
            };
            if !allowed {
                return Status::Unsupported;
            }
            self.execute(op, &mut r, w).unwrap_or(Status::BadRequest)
        }))
    }
}
