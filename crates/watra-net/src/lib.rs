//! The smallest IPv4 host that Watra needs.
//!
//! It answers ARP and ping, gets an address with DHCP, and exchanges UDP datagrams on one
//! port. Datagrams go back to the address (MAC, IP and port) they came from, so there is no
//! ARP cache to poison and no routing table. No TCP, no IP fragments, no IPv6.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

mod dhcp;
mod wire;

pub use dhcp::Lease;
use wire::{ARP, IPV4, be16, checksum, pseudo_sum};

pub type Mac = [u8; 6];
pub type Ip = [u8; 4];

pub const MAX_FRAME: usize = 1514;
/// Ethernet, IPv4 and UDP headers.
pub const HEADERS: usize = 14 + 20 + 8;
pub const MAX_DATAGRAM: usize = MAX_FRAME - HEADERS;

/// Where a datagram came from, and where the answer goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Endpoint {
    pub mac: Mac,
    pub ip: Ip,
    pub port: u16,
}

pub struct Stack {
    mac: Mac,
    port: u16,
    dhcp: dhcp::Client,
}

/// Sends one Ethernet frame. The driver may drop it.
pub trait Transmit {
    fn transmit(&mut self, frame: &[u8]);
}
impl<F: FnMut(&[u8])> Transmit for F {
    fn transmit(&mut self, frame: &[u8]) {
        self(frame)
    }
}

impl Stack {
    pub fn new(mac: Mac, port: u16) -> Self {
        Self { mac, port, dhcp: dhcp::Client::new(mac) }
    }

    /// Call when the Wi-Fi link comes up. `seed` makes the DHCP transaction hard to guess.
    pub fn link_up(&mut self, now_ms: u64, seed: u32) {
        self.dhcp.start(now_ms, seed);
    }

    pub fn link_down(&mut self) {
        self.dhcp.stop();
    }

    pub fn ip(&self) -> Option<Ip> {
        self.dhcp.lease().map(|l| l.ip)
    }

    /// Drives the DHCP timers. Call often.
    pub fn poll(&mut self, now_ms: u64, tx: &mut impl Transmit) {
        self.dhcp.poll(now_ms, tx);
    }

    /// Handles one received frame and returns the datagram if it was for our port.
    pub fn receive<'a>(
        &mut self,
        now_ms: u64,
        frame: &'a [u8],
        tx: &mut impl Transmit,
    ) -> Option<(Endpoint, &'a [u8])> {
        let (head, body) = frame.split_at_checked(14)?;
        let src: Mac = head[6..12].try_into().ok()?;
        let to_us = head[..6] == self.mac;
        if !(to_us || head[..6] == [0xff; 6]) || src == self.mac {
            return None;
        }
        match be16(head, 12)? {
            ARP => self.arp(body, tx),
            IPV4 => return self.ipv4(now_ms, src, to_us, body, tx),
            _ => (),
        }
        None
    }

    fn arp(&mut self, p: &[u8], tx: &mut impl Transmit) {
        let Some(ip) = self.ip() else { return };
        // Request for our address over Ethernet and IPv4.
        if p.len() < 28 || p[..8] != [0, 1, 8, 0, 6, 4, 0, 1] || p[24..28] != ip {
            return;
        }
        let mut f = [0u8; 42];
        f[..6].copy_from_slice(&p[8..14]);
        f[6..12].copy_from_slice(&self.mac);
        f[12..14].copy_from_slice(&ARP.to_be_bytes());
        f[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        f[22..28].copy_from_slice(&self.mac);
        f[28..32].copy_from_slice(&ip);
        f[32..42].copy_from_slice(&p[8..18]);
        tx.transmit(&f);
    }

    fn ipv4<'a>(
        &mut self,
        now_ms: u64,
        src_mac: Mac,
        to_us: bool,
        p: &'a [u8],
        tx: &mut impl Transmit,
    ) -> Option<(Endpoint, &'a [u8])> {
        let head_len = (*p.first()? & 15) as usize * 4;
        let total = be16(p, 2)? as usize;
        if p[0] >> 4 != 4 || head_len < 20 || total < head_len || total > p.len() {
            return None;
        }
        let (head, body) = p[..total].split_at(head_len);
        let fragment = be16(head, 6)? & 0x3fff != 0;
        if fragment || checksum(0, head) != 0 {
            return None;
        }
        let src: Ip = head[12..16].try_into().ok()?;
        let dst: Ip = head[16..20].try_into().ok()?;
        match head[9] {
            1 if to_us && Some(dst) == self.ip() => {
                self.ping(src_mac, src, dst, body, tx);
                None
            }
            17 => {
                let len = be16(body, 4)? as usize;
                if len < 8 || len > body.len() {
                    return None;
                }
                let udp = &body[..len];
                if be16(udp, 6)? != 0 && checksum(pseudo_sum(src, dst, len), udp) != 0 {
                    return None;
                }
                let (sport, dport, data) = (be16(udp, 0)?, be16(udp, 2)?, &udp[8..]);
                if (sport, dport) == (67, 68) {
                    self.dhcp.receive(now_ms, data, tx);
                    return None;
                }
                // Broadcasts are welcome: that is how the hub finds a device with a new address.
                (dport == self.port && self.ip().is_some())
                    .then_some((Endpoint { mac: src_mac, ip: src, port: sport }, data))
            }
            _ => None,
        }
    }

    fn ping(&self, mac: Mac, src: Ip, us: Ip, p: &[u8], tx: &mut impl Transmit) {
        if p.len() < 8 || p[0] != 8 || p.len() > MAX_FRAME - 34 || checksum(0, p) != 0 {
            return;
        }
        let mut f = [0u8; MAX_FRAME];
        let len = 34 + p.len();
        wire::headers(&mut f, self.mac, mac, us, src, 1, p.len());
        let icmp = &mut f[34..len];
        icmp.copy_from_slice(p);
        icmp[0] = 0;
        icmp[2..4].fill(0);
        let sum = checksum(0, icmp);
        icmp[2..4].copy_from_slice(&sum.to_be_bytes());
        tx.transmit(&f[..len]);
    }

    /// Sends a datagram from our port. Does nothing without an address.
    pub fn send(&self, to: Endpoint, data: &[u8], tx: &mut impl Transmit) {
        if let Some(ip) = self.ip() {
            wire::udp(self.mac, ip, self.port, to, data, tx);
        }
    }
}

#[cfg(test)]
mod tests;
