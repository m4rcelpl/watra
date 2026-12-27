//! The one connection that the device opens itself: finds the address of a name, the way to
//! it, and connects.

use alloc::vec::Vec;

use crate::tcp::{Connection, Path, Tcp};
use crate::wire::{self, ARP};
use crate::{Endpoint, Ip, Lease, Mac, Transmit, dns};

/// How often a question is repeated. Answers get lost when Bluetooth uses the radio.
const REPEAT_MS: u64 = 700;
/// To get as far as the first segment.
const GIVE_UP_MS: u64 = 10_000;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    /// Looking for the address of the name.
    Name,
    /// Looking for the way there.
    Way(Ip),
    Connected(u32),
}

#[derive(Default)]
pub struct Dial {
    step: Step,
    port: u16,
    /// Port on our side, for the question and for the connection.
    source: u16,
    question: Vec<u8>,
    /// Neighbours that answered since the start.
    macs: Vec<(Ip, Mac)>,
    /// Whose MAC we are asking for.
    asked: Option<Ip>,
    repeat_at: u64,
    until: u64,
}

impl Dial {
    /// Starts anew. `random` makes the answers hard to forge.
    pub fn start(&mut self, now: u64, host: &str, port: u16, random: [u8; 4]) {
        let [a, b, c, d] = random;
        *self = Self {
            step: Step::Name,
            port,
            source: 0xc000 | u16::from_be_bytes([a, b]),
            question: dns::query(u16::from_be_bytes([c, d]), host),
            until: now + GIVE_UP_MS,
            ..Default::default()
        };
    }

    pub fn stop(&mut self, tcp: &mut Tcp, tx: &mut impl Transmit) {
        if let Step::Connected(id) = self.step {
            tcp.drop(id, tx);
        }
        *self = Self::default();
    }

    /// Still looking for the way. After that there is a connection, or nothing.
    pub fn is_looking(&self) -> bool {
        matches!(self.step, Step::Name | Step::Way(_))
    }

    pub fn connection<'a>(&self, tcp: &'a mut Tcp) -> Option<&'a mut Connection> {
        let Step::Connected(id) = self.step else { return None };
        tcp.connection(id)
    }

    pub(crate) fn poll(&mut self, now: u64, mac: Mac, lease: &Lease, tcp: &mut Tcp, tx: &mut impl Transmit) {
        let target = match self.step {
            Step::Idle | Step::Connected(_) => return,
            Step::Name => lease.dns,
            Step::Way(ip) => Some(ip),
        };
        let near = |ip: Ip| (0..4).all(|i| (ip[i] ^ lease.ip[i]) & lease.mask[i] == 0);
        let hop = target.and_then(|ip| if near(ip) { Some(ip) } else { lease.router });
        let (Some(target), Some(hop)) = (target, hop.filter(|_| now < self.until)) else {
            self.step = Step::Idle;
            return;
        };
        let known = self.macs.iter().find(|(ip, _)| *ip == hop).map(|m| m.1);
        if let (Step::Way(_), Some(to)) = (self.step, known) {
            let peer = Endpoint { mac: to, ip: target, port: self.port };
            self.step = Step::Connected(tcp.connect(now, Path { mac, ip: lease.ip, port: self.source, peer }));
            return;
        }
        if now < self.repeat_at {
            return;
        }
        self.repeat_at = now + REPEAT_MS;
        match known {
            Some(to) => {
                let server = Endpoint { mac: to, ip: target, port: dns::PORT };
                wire::udp(mac, lease.ip, self.source, server, &self.question, tx);
            }
            None => {
                self.asked = Some(hop);
                let mut f = [0u8; 42];
                f[..6].fill(0xff);
                f[6..12].copy_from_slice(&mac);
                f[12..14].copy_from_slice(&ARP.to_be_bytes());
                f[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 1]);
                f[22..28].copy_from_slice(&mac);
                f[28..32].copy_from_slice(&lease.ip);
                f[38..42].copy_from_slice(&hop);
                tx.transmit(&f);
            }
        }
    }

    /// Learns the MAC of a neighbour, but only the one we asked for.
    pub(crate) fn arp(&mut self, p: &[u8], us: Ip) {
        let answer = p.len() >= 28 && p[..8] == [0, 1, 8, 0, 6, 4, 0, 2] && p[24..28] == us;
        if let Some(asked) = self.asked.take_if(|ip| answer && p[14..18] == *ip) {
            self.macs.push((asked, [p[8], p[9], p[10], p[11], p[12], p[13]]));
            self.repeat_at = 0;
        }
    }

    pub(crate) fn answer(&mut self, server: Option<Ip>, from: Ip, port: u16, data: &[u8]) {
        if self.step == Step::Name
            && port == self.source
            && server == Some(from)
            && let Some(ip) = dns::answer(data, &self.question)
        {
            self.step = Step::Way(ip);
            self.repeat_at = 0;
        }
    }
}
