//! The smallest BLE host that Watra needs: a peripheral with one GATT service.
//!
//! The service is a pipe: the hub or a phone writes pieces to RX, the device notifies pieces on
//! TX. Several of them may be connected at the same time, so that the hub does not keep phones out.
//! There is no BLE pairing on purpose. Nothing is trusted here: every packet is
//! authenticated and encrypted by the Watra session above, the same way on all links.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod att;

use alloc::{collections::VecDeque, vec::Vec};

/// `77617472-61xx-4b1d-8e5a-2f0c9d3ab7e1`, little-endian as on the air.
pub const fn uuid(n: u8) -> [u8; 16] {
    [0xe1, 0xb7, 0x3a, 0x9d, 0x0c, 0x2f, 0x5a, 0x8e, 0x1d, 0x4b, n, 0x61, 0x72, 0x74, 0x61, 0x77]
}
pub const SERVICE: [u8; 16] = uuid(1);
pub const RX: [u8; 16] = uuid(2);
pub const TX: [u8; 16] = uuid(3);

/// ATT MTU we offer. With the L2CAP header it fills one 251 byte link layer packet.
const MTU: usize = 247;
/// The hub and two phones.
pub const CONNECTIONS: usize = 3;
/// A connection without an authenticated Watra packet for this long is dropped, so that
/// strangers cannot occupy all slots.
const AUTH_TIMEOUT_MS: u64 = 15_000;
/// The same when all slots are taken, for those who have never proven anything. A phone needs a second.
const CROWDED_TIMEOUT_MS: u64 = 5_000;
const QUEUE: usize = 32;
/// Places in the queue that notifications leave free. Without them one connection that is far away
/// would keep the answers to all the others out.
const ANSWERS: usize = 8;
/// Places in the queue for a connection that has not proven anything.
const STRANGER: usize = 8;

const COMMAND: u8 = 1;
const ACL: u8 = 2;
const EVENT: u8 = 4;

mod op {
    pub const DISCONNECT: u16 = 0x0406;
    pub const SET_EVENT_MASK: u16 = 0x0c01;
    pub const RESET: u16 = 0x0c03;
    pub const LE_SET_EVENT_MASK: u16 = 0x2001;
    pub const LE_READ_BUFFER_SIZE: u16 = 0x2002;
    pub const LE_SET_ADV_PARAMS: u16 = 0x2006;
    pub const LE_SET_ADV_DATA: u16 = 0x2008;
    pub const LE_SET_SCAN_RESPONSE: u16 = 0x2009;
    pub const LE_SET_ADV_ENABLE: u16 = 0x200a;
    pub const LE_SUGGEST_DATA_LENGTH: u16 = 0x2024;
}

/// Commands sent one after another, each when the previous one completed.
const INIT: [u16; 9] = [
    op::RESET,
    op::SET_EVENT_MASK,
    op::LE_SET_EVENT_MASK,
    op::LE_READ_BUFFER_SIZE,
    op::LE_SUGGEST_DATA_LENGTH,
    op::LE_SET_ADV_PARAMS,
    op::LE_SET_ADV_DATA,
    op::LE_SET_SCAN_RESPONSE,
    op::LE_SET_ADV_ENABLE,
];

/// Sends one H4 packet to the controller.
pub trait Controller {
    fn write(&mut self, packet: &[u8]);
}
impl<F: FnMut(&[u8])> Controller for F {
    fn write(&mut self, packet: &[u8]) {
        self(packet)
    }
}

struct Conn {
    handle: u16,
    /// When its last authenticated packet came, or the connection itself.
    trusted_at: u64,
    /// Who it is, once it has proven that.
    who: Option<[u8; 4]>,
    /// The same phone has a newer connection.
    replaced: bool,
    mtu: usize,
    subscribed: bool,
    closing: bool,
    /// Packets in the controller.
    in_flight: usize,
    /// L2CAP PDU being put together from ACL fragments.
    rx: Vec<u8>,
}

pub struct Peripheral {
    name: Vec<u8>,
    enabled: bool,
    step: usize,
    acl_len: usize,
    acl_total: usize,
    conns: Vec<Conn>,
    /// Packets for the controller, each with its connection.
    queue: VecDeque<(u16, Vec<u8>)>,
}

impl Peripheral {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.as_bytes()[..name.len().min(29)].to_vec(),
            enabled: false,
            step: 0,
            acl_len: 27,
            acl_total: 1,
            conns: Vec::new(),
            queue: VecDeque::new(),
        }
    }

    /// Resets the controller and starts advertising. Safe to call again to start over.
    pub fn start(&mut self, hci: &mut impl Controller) {
        *self = Self { name: core::mem::take(&mut self.name), enabled: true, ..Self::new("") };
        self.command(INIT[0], hci);
    }

    pub fn is_started(&self) -> bool {
        self.enabled
    }

    /// Ends all connections and disappears from the air.
    pub fn stop(&mut self, hci: &mut impl Controller) {
        *self = Self { name: core::mem::take(&mut self.name), ..Self::new("") };
        self.command(op::RESET, hci);
    }

    pub fn is_connected(&self, conn: u16) -> bool {
        self.conns.iter().any(|c| c.handle == conn)
    }

    fn conn(&mut self, handle: u16) -> Option<&mut Conn> {
        self.conns.iter_mut().find(|c| c.handle == handle)
    }

    /// Size of one piece for [`Peripheral::notify`], or `None` when nobody is subscribed there.
    pub fn piece_len(&self, conn: u16) -> Option<usize> {
        self.conns.iter().find(|c| c.handle == conn && c.subscribed && !c.closing).map(|c| c.mtu - 3)
    }

    /// Call after every authenticated packet from there. Everybody gets one connection, so that one person
    /// with a link cannot take all of them.
    pub fn trust(&mut self, conn: u16, who: [u8; 4], now: u64) {
        if !self.is_connected(conn) {
            return;
        }
        for c in &mut self.conns {
            if c.handle == conn {
                (c.trusted_at, c.who) = (now, Some(who));
            } else {
                c.replaced |= c.who == Some(who);
            }
        }
    }

    /// Whether there is room for a packet, split into notifications. Check it first so that packets
    /// are never cut in half.
    pub fn fits(&self, conn: u16, len: usize) -> bool {
        self.piece_len(conn).is_some_and(|size| {
            let (whole, rest) = (len / (size - 1), len % (size - 1));
            let last = if rest > 0 { self.parts(rest) } else { 0 };
            self.has_room(conn, whole * self.parts(size - 1) + last)
        })
    }

    /// Packets for the controller that one notification takes.
    fn parts(&self, data: usize) -> usize {
        // Around the data are 4 bytes of L2CAP, 3 of ATT and the head.
        (8 + data).div_ceil(self.acl_len)
    }

    fn has_room(&self, conn: u16, parts: usize) -> bool {
        self.queue.len() + parts + ANSWERS <= QUEUE && self.may_queue(conn, parts)
    }

    /// Nobody fills the whole queue alone, and a stranger only a small part of it.
    fn may_queue(&self, conn: u16, parts: usize) -> bool {
        let known = self.conns.iter().any(|c| c.handle == conn && c.who.is_some());
        let mine = self.queue.iter().filter(|p| p.0 == conn).count();
        mine + parts <= if known { QUEUE - ANSWERS } else { STRANGER }
    }

    /// Queues one notification: `head` followed by `data`.
    pub fn notify(&mut self, conn: u16, head: u8, data: &[u8], hci: &mut impl Controller) {
        if self.piece_len(conn).is_none_or(|n| n < data.len() + 1) || !self.has_room(conn, self.parts(data.len())) {
            return;
        }
        let mut pdu = Vec::with_capacity(4 + data.len());
        pdu.push(att::NOTIFY);
        pdu.extend(att::TX_VALUE.to_le_bytes());
        pdu.push(head);
        pdu.extend(data);
        self.l2cap(conn, att::CID, &pdu, hci);
    }

    /// Drops connections that stay unauthenticated.
    pub fn poll(&mut self, now: u64, hci: &mut impl Controller) {
        let crowded = self.conns.len() >= CONNECTIONS;
        let late = |c: &&mut Conn| {
            let most = if crowded && c.who.is_none() { CROWDED_TIMEOUT_MS } else { AUTH_TIMEOUT_MS };
            !c.closing && (c.replaced || now.saturating_sub(c.trusted_at) > most)
        };
        if let Some(c) = self.conns.iter_mut().find(late) {
            c.closing = true;
            let [a, b] = c.handle.to_le_bytes();
            self.send_command(op::DISCONNECT, &[a, b, 0x13], hci);
        }
    }

    /// Handles one packet from the controller. `written` gets every piece written to RX, with
    /// the connection that it came from.
    pub fn receive(
        &mut self,
        now: u64,
        packet: &[u8],
        hci: &mut impl Controller,
        written: &mut impl FnMut(u16, &[u8]),
    ) {
        match packet {
            // The answer to our last command, after which there must be silence.
            _ if !self.enabled => (),
            [EVENT, code, _, params @ ..] => self.event(now, *code, params, hci),
            [ACL, a, b, _, _, data @ ..] => self.acl(u16::from_le_bytes([*a, *b]), data, hci, written),
            _ => (),
        }
    }

    fn command(&self, opcode: u16, hci: &mut impl Controller) {
        let mut p = [0u8; 32];
        let len = match opcode {
            op::SET_EVENT_MASK => {
                p[..8].copy_from_slice(&0x3fff_ffff_ffff_ffffu64.to_le_bytes());
                8
            }
            op::LE_SET_EVENT_MASK => {
                p[0] = 0x1f;
                8
            }
            op::LE_SUGGEST_DATA_LENGTH => {
                p[..2].copy_from_slice(&251u16.to_le_bytes());
                p[2..4].copy_from_slice(&2120u16.to_le_bytes());
                4
            }
            op::LE_SET_ADV_PARAMS => {
                p[..2].copy_from_slice(&160u16.to_le_bytes()); // 100 ms
                p[2..4].copy_from_slice(&240u16.to_le_bytes()); // 150 ms
                p[13] = 7; // all three channels
                15
            }
            op::LE_SET_ADV_DATA => {
                p[0] = 21;
                p[1..4].copy_from_slice(&[2, 1, 6]); // general discoverable, no classic Bluetooth
                p[4..6].copy_from_slice(&[17, 7]); // complete list of 128 bit services
                p[6..22].copy_from_slice(&SERVICE);
                32
            }
            op::LE_SET_SCAN_RESPONSE => {
                let n = self.name.len();
                p[0] = n as u8 + 2;
                p[1..3].copy_from_slice(&[n as u8 + 1, 9]);
                p[3..3 + n].copy_from_slice(&self.name);
                32
            }
            op::LE_SET_ADV_ENABLE => {
                p[0] = 1;
                1
            }
            _ => 0,
        };
        self.send_command(opcode, &p[..len], hci);
    }

    fn send_command(&self, opcode: u16, params: &[u8], hci: &mut impl Controller) {
        let mut p = [0u8; 36];
        p[0] = COMMAND;
        p[1..3].copy_from_slice(&opcode.to_le_bytes());
        p[3] = params.len() as u8;
        p[4..4 + params.len()].copy_from_slice(params);
        hci.write(&p[..4 + params.len()]);
    }

    fn event(&mut self, now: u64, code: u8, p: &[u8], hci: &mut impl Controller) {
        match (code, p) {
            // Command complete.
            (0x0e, [_, a, b, ret @ ..])
                if self.step < INIT.len() && u16::from_le_bytes([*a, *b]) == INIT[self.step] =>
            {
                if let (op::LE_READ_BUFFER_SIZE, [0, lo, hi, n, ..]) = (INIT[self.step], ret) {
                    let len = u16::from_le_bytes([*lo, *hi]) as usize;
                    if len >= 27 && *n > 0 {
                        (self.acl_len, self.acl_total) = (len, *n as usize);
                    }
                }
                self.step += 1;
                if let Some(next) = INIT.get(self.step) {
                    self.command(*next, hci);
                }
            }
            // Disconnected: forget everything about the peer and advertise again.
            (0x05, [0, a, b, ..]) => {
                let gone = handle(*a, *b);
                self.conns.retain(|c| c.handle != gone);
                self.queue.retain(|p| p.0 != gone);
                self.command(op::LE_SET_ADV_ENABLE, hci);
                self.flush(hci);
            }
            // Number of completed packets.
            (0x13, [_, entries @ ..]) => {
                for e in entries.as_chunks::<4>().0 {
                    if let Some(c) = self.conn(handle(e[0], e[1])) {
                        c.in_flight = c.in_flight.saturating_sub(u16::from_le_bytes([e[2], e[3]]) as usize);
                    }
                }
                self.flush(hci);
            }
            // LE connection complete.
            (0x3e, [1, 0, a, b, ..]) => {
                let new = handle(*a, *b);
                self.conns.retain(|c| c.handle != new);
                self.conns.push(Conn {
                    handle: new,
                    trusted_at: now,
                    who: None,
                    replaced: false,
                    mtu: 23,
                    subscribed: false,
                    closing: false,
                    in_flight: 0,
                    rx: Vec::new(),
                });
                // A connection ends the advertising.
                if self.conns.len() < CONNECTIONS {
                    self.command(op::LE_SET_ADV_ENABLE, hci);
                }
            }
            // Connection failed, for example advertising ended: start again.
            (0x3e, [1, _, ..]) => self.command(op::LE_SET_ADV_ENABLE, hci),
            _ => (),
        }
    }

    fn acl(&mut self, head: u16, data: &[u8], hci: &mut impl Controller, written: &mut impl FnMut(u16, &[u8])) {
        let conn = head & 0xfff;
        let Some(c) = self.conns.iter_mut().find(|c| c.handle == conn && !c.closing) else { return };
        let continuation = head >> 12 & 3 == 1;
        if !continuation {
            c.rx.clear();
        } else if c.rx.is_empty() {
            return;
        }
        if c.rx.len() + data.len() > MTU + 4 {
            c.rx.clear();
            return;
        }
        c.rx.extend_from_slice(data);
        let Some((&[l0, l1, c0, c1], body)) = c.rx.split_first_chunk::<4>() else { return };
        let len = u16::from_le_bytes([l0, l1]) as usize;
        if body.len() < len {
            return;
        }
        let pdu = core::mem::take(&mut c.rx);
        let body = &pdu[4..4 + len];
        match u16::from_le_bytes([c0, c1]) {
            att::CID => {
                let mut client = att::Client { mtu: c.mtu, subscribed: c.subscribed };
                let answer = att::handle(body, &self.name, &mut client, &mut |piece: &[u8]| written(conn, piece));
                (c.mtu, c.subscribed) = (client.mtu, client.subscribed);
                if let Some(answer) = answer {
                    self.l2cap(conn, att::CID, &answer, hci);
                }
            }
            // Signalling: refuse every request, ignore answers.
            5 if matches!(body.first(), Some(0x12 | 0x14 | 0x16 | 0x17)) && body.len() > 1 => {
                self.l2cap(conn, 5, &[1, body[1], 2, 0, 0, 0], hci);
            }
            // Security manager: pairing is not supported.
            6 if body.first() == Some(&1) => self.l2cap(conn, 6, &[5, 5], hci),
            _ => (),
        }
    }

    fn l2cap(&mut self, conn: u16, cid: u16, body: &[u8], hci: &mut impl Controller) {
        // Whoever asks without taking the answers gets no more of them.
        let parts = (4 + body.len()).div_ceil(self.acl_len);
        if self.queue.len() + parts > QUEUE || !self.may_queue(conn, parts) {
            return;
        }
        let mut pdu = Vec::with_capacity(4 + body.len());
        pdu.extend((body.len() as u16).to_le_bytes());
        pdu.extend(cid.to_le_bytes());
        pdu.extend(body);
        for (i, part) in pdu.chunks(self.acl_len).enumerate() {
            let head = conn | if i > 0 { 1 << 12 } else { 0 };
            let mut p = Vec::with_capacity(5 + part.len());
            p.push(ACL);
            p.extend(head.to_le_bytes());
            p.extend((part.len() as u16).to_le_bytes());
            p.extend(part);
            self.queue.push_back((conn, p));
        }
        self.flush(hci);
    }

    /// Hands over as many packets as the controller has buffers for. Each other connection keeps one of them
    /// free, because somebody far away may not take theirs for a long time.
    fn flush(&mut self, hci: &mut impl Controller) {
        let most = (self.acl_total + 1).saturating_sub(self.conns.len()).max(1);
        while self.conns.iter().map(|c| c.in_flight).sum::<usize>() < self.acl_total {
            let full = |conn: u16| self.conns.iter().any(|c| c.handle == conn && c.in_flight >= most);
            let next = self.queue.iter().position(|p| !full(p.0));
            let Some((conn, p)) = next.and_then(|at| self.queue.remove(at)) else { return };
            if let Some(c) = self.conn(conn) {
                c.in_flight += 1;
                hci.write(&p);
            }
        }
    }
}

fn handle(a: u8, b: u8) -> u16 {
    u16::from_le_bytes([a, b]) & 0xfff
}

#[cfg(test)]
mod tests;
