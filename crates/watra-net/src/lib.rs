//! The smallest IPv4 host that Watra needs.
//!
//! It answers ARP and ping, gets an address with DHCP or makes a network of its own, and exchanges UDP datagrams on one
//! port. Optionally it accepts TCP connections on one more port and answers to a name in
//! `.local`, and offers one [`Service`] to the neighbours. Answers go back to the address (MAC, IP and port) that the question came from. For
//! the only connection that it opens itself it looks for the addresses anew every time, so there
//! is no ARP cache to poison and no routing table. No IP fragments, no IPv6.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod dhcp;
pub mod dial;
mod dns;
pub mod host;
mod mdns;
pub mod tcp;
mod wire;

use alloc::{string::String, vec::Vec};
pub use dhcp::Lease;
use tcp::Tcp;
use watra_proto::crypto::{Key, sha256};
use wire::{ARP, IPV4, TCP, UDP, be16, checksum, pseudo_sum};

pub type Mac = [u8; 6];
pub type Ip = [u8; 4];

/// The Wi-Fi driver takes no longer frame, with the Ethernet header, and panics on one. That
/// is less than the usual 1514 bytes.
pub const MAX_FRAME: usize = 1492;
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

/// Something that others in the same network find by its kind, RFC 6763. Its connections last for days.
#[derive(Clone, PartialEq, Eq)]
pub struct Service {
    /// As in `_http`.
    pub kind: &'static str,
    /// For people, up to 63 bytes.
    pub name: String,
    pub port: u16,
    /// What everybody may know about it, as `key=value`.
    pub text: Vec<String>,
}

pub struct Stack {
    mac: Mac,
    port: u16,
    dhcp: dhcp::Client,
    /// Set while the device makes the network itself.
    host: Option<host::Host>,
    /// While this is off, `tcp` does not exist for the network.
    serving: bool,
    pub tcp: Tcp,
    service: Option<Service>,
    /// What was offered before under another name, until everybody was told.
    gone: Option<Service>,
    /// Connections to the service. Their numbers have nothing to do with those in `tcp`.
    pub streams: Tcp,
    pub dial: dial::Dial,
    pub download: dial::Dial,
    /// Without `.local`. The router gets it too, with the request for an address.
    pub name: String,
    next_announcement: u64,
    /// Whether the next announcement repeats the last news.
    repeat: bool,
}

/// Sends one Ethernet frame. Returns false when the driver has no room for it.
pub trait Transmit {
    fn transmit(&mut self, frame: &[u8]) -> bool;
}
impl<F: FnMut(&[u8]) -> bool> Transmit for F {
    fn transmit(&mut self, frame: &[u8]) -> bool {
        self(frame)
    }
}

impl Stack {
    /// `port` is the one for UDP, `tcp_port` for TCP.
    pub fn new(mac: Mac, port: u16, tcp_port: u16) -> Self {
        let dhcp = dhcp::Client::new(mac);
        Self {
            mac,
            port,
            dhcp,
            host: None,
            serving: false,
            tcp: Tcp::new(tcp_port),
            service: None,
            gone: None,
            streams: Tcp::streams(),
            dial: Default::default(),
            download: Default::default(),
            name: String::new(),
            next_announcement: 0,
            repeat: false,
        }
    }

    pub fn serve(&mut self, on: bool) {
        if self.serving != on {
            self.serving = on;
            self.next_announcement = 0;
            self.tcp.clear();
        }
    }

    /// Announces the service and takes connections to it, but only from the network that gave us an
    /// address: not from behind a router, and not in the network that this device makes itself.
    pub fn offer(&mut self, service: Option<Service>) {
        if self.service == service {
            return;
        }
        if self.service.is_none() || service.is_none() {
            self.streams.clear();
        }
        self.streams.port = service.as_ref().map_or(0, |s| s.port);
        // To the network, a name in other letters is the same one, and must not be taken back.
        let new = |old: &Service| {
            service.as_ref().is_none_or(|s| s.kind != old.kind || !s.name.eq_ignore_ascii_case(&old.name))
        };
        self.gone = self.service.take().filter(new).or(self.gone.take().filter(new));
        self.service = service;
        self.next_announcement = 0;
        self.repeat = true;
    }

    /// The service, if somebody at this address may see it.
    fn service_for(&self, ip: Ip) -> Option<&Service> {
        self.service.as_ref().filter(|_| self.dhcp.lease().is_some_and(|l| l.is_near(ip)))
    }

    /// Call when the Wi-Fi link comes up. `seed` must be fresh random bytes. What is sent in the open, like the
    /// number of the DHCP transaction, says nothing about the other numbers.
    pub fn link_up(&mut self, now_ms: u64, seed: Key) {
        let part = |name: &[u8]| sha256(&[name, &seed]);
        let [a, b, c, d, ..] = part(b"dhcp");
        self.dhcp.start(now_ms, u32::from_be_bytes([a, b, c, d]));
        self.tcp.start(part(b"tcp"));
        self.streams.start(part(b"streams"));
        self.next_announcement = 0;
    }

    /// Call instead of [`Stack::link_up`] when this device is the access point.
    pub fn host_up(&mut self, seed: Key) {
        self.host = Some(Default::default());
        self.tcp.start(seed);
        self.next_announcement = 0;
    }

    pub fn link_down(&mut self) {
        self.host = None;
        self.dhcp.stop();
        self.tcp.clear();
        self.streams.clear();
    }

    pub fn ip(&self) -> Option<Ip> {
        if self.host.is_some() { Some(host::IP) } else { self.dhcp.lease().map(|l| l.ip) }
    }

    /// Drives the timers and sends what TCP has to send. Call often.
    pub fn poll(&mut self, now_ms: u64, tx: &mut impl Transmit) {
        let before = self.ip();
        self.dhcp.poll(now_ms, &self.name, tx);
        if before != self.ip() {
            self.tcp.clear();
            self.streams.clear();
        }
        if let Some(lease) = self.dhcp.lease() {
            self.dial.poll(now_ms, self.mac, &lease, &mut self.tcp, tx);
            self.download.poll(now_ms, self.mac, &lease, &mut self.tcp, tx);
        }
        self.tcp.poll(now_ms, tx);
        self.streams.poll(now_ms, tx);
        // Nobody in the network that this device makes has to know about the service.
        let home = self.host.is_none();
        if let Some(ip) = self.ip()
            && (self.serving || home && (self.service.is_some() || self.gone.is_some()))
            && !self.name.is_empty()
            && now_ms >= self.next_announcement
        {
            let again = core::mem::take(&mut self.repeat);
            self.next_announcement = now_ms + if again { mdns::REPEAT_MS } else { mdns::ANNOUNCE_MS };
            let mut tell = |m: &[u8]| wire::udp(self.mac, ip, mdns::PORT, mdns::GROUP, m, tx);
            if let Some(s) = self.gone.as_ref().filter(|_| home) {
                tell(&mdns::goodbye(s));
            }
            if self.serving || home && self.service.is_some() {
                tell(&mdns::records(&self.name, ip, self.service_for(ip), None));
            }
            if !again {
                self.gone = None;
            }
        }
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
        let to_group = (self.serving || self.service.is_some()) && head[..6] == mdns::MAC;
        if !(to_us || to_group || head[..6] == [0xff; 6]) || src == self.mac {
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
        self.dial.arp(p, ip);
        self.download.arp(p, ip);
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
            TCP if to_us && Some(dst) == self.ip() => {
                let port = be16(body, 2)?;
                let service = self.service.as_ref().is_some_and(|s| s.port == port);
                // Without an answer, as if nobody was there.
                if !(if service { self.service_for(src).is_some() } else { self.serving }) {
                    return None;
                }
                if checksum(pseudo_sum(src, dst, TCP, body.len()), body) == 0 {
                    let peer = Endpoint { mac: src_mac, ip: src, port: be16(body, 0)? };
                    let path = tcp::Path { mac: self.mac, ip: dst, port, peer };
                    let tcp = if service { &mut self.streams } else { &mut self.tcp };
                    tcp.receive(now_ms, path, body, tx);
                }
                None
            }
            UDP => {
                let len = be16(body, 4)? as usize;
                if len < 8 || len > body.len() {
                    return None;
                }
                let udp = &body[..len];
                if be16(udp, 6)? != 0 && checksum(pseudo_sum(src, dst, UDP, len), udp) != 0 {
                    return None;
                }
                let (sport, dport, data) = (be16(udp, 0)?, be16(udp, 2)?, &udp[8..]);
                if (sport, dport) == (67, 68) {
                    self.dhcp.receive(now_ms, data, &self.name, tx);
                    return None;
                }
                if let Some(host) = &mut self.host {
                    if (sport, dport) == (68, 67) {
                        host.dhcp(self.mac, data, tx);
                        return None;
                    }
                    if to_us && dport == dns::PORT {
                        let to = Endpoint { mac: src_mac, ip: src, port: sport };
                        wire::udp(self.mac, host::IP, dns::PORT, to, &host::dns(data)?, tx);
                        return None;
                    }
                }
                if to_us && sport == dns::PORT {
                    self.dial.answer(self.dhcp.lease()?.dns, src, dport, data);
                    self.download.answer(self.dhcp.lease()?.dns, src, dport, data);
                    return None;
                }
                let from = Endpoint { mac: src_mac, ip: src, port: sport };
                let service = self.service_for(src);
                if dport == mdns::PORT && (self.serving || service.is_some()) {
                    let (to, answer) = mdns::answer(data, from, &self.name, self.ip()?, service)?;
                    wire::udp(self.mac, self.ip()?, mdns::PORT, to, &answer, tx);
                    return None;
                }
                // Broadcasts are welcome: that is how the hub finds a device with a new address.
                (dport == self.port && self.ip().is_some()).then_some((from, data))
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
