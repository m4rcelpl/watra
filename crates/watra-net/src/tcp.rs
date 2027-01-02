//! TCP for a small server, RFC 9293, reduced to what a page and short requests need.
//!
//! The other side opens connections, and we use [`crate::dial`] for outgoing connections. Segments that arrive out of order are dropped and
//! asked for again. What we send stays in place until it is confirmed, so a file in flash
//! needs no copy in memory.

use alloc::{borrow::Cow, collections::VecDeque, vec::Vec};

use crate::wire::{TCP, be16, be32, checksum, headers, pseudo_sum};
use crate::{Endpoint, Ip, MAX_FRAME, Mac, Transmit};
use watra_proto::crypto::{Key, sha256};

/// A browser opens up to six at once.
const CONNECTIONS: usize = 8;
/// Largest request, with its head.
pub const WINDOW: usize = 4096;
const MSS: usize = MAX_FRAME - 14 - 20 - HEADER;
const HEADER: usize = 20;
/// Sent and not yet confirmed, at most. With longer bursts more frames get lost while Bluetooth
/// uses the radio, and downloads take longer.
const MAX_FLIGHT: usize = 4 * MSS;
/// How long to wait for a confirmation before the way there and back was ever measured, and the
/// limits after that, RFC 6298. Bluetooth shares the radio, so it may take 5 ms or 500 ms.
const RTO_START_MS: u64 = 500;
const RTO_MIN_MS: u64 = 300;
const RTO_MAX_MS: u64 = 2_000;
const EARLY_MS: u64 = 60;
const TRIES: u8 = 10;
const HANDSHAKE_TRIES: u8 = 4;
/// A quiet connection is closed after this long, and forgotten a little later.
const IDLE_MS: u64 = 20_000;
const FORGET_MS: u64 = 30_000;
/// Time for the whole request. Whoever sends it byte by byte would otherwise keep a place for ever, and
/// there are only a few.
const REQUEST_MS: u64 = 5_000;
/// A stream may be quiet for days. After the first time we ask whether the other side is still
/// there, and again after the second one, until it is gone.
const ASK_MS: u64 = 60_000;
const ASK_AGAIN_MS: u64 = 10_000;
const STREAM_FORGET_MS: u64 = 150_000;
/// More than the service behind them takes, so that it sees everybody and decides who has to go.
const STREAMS: usize = 10;

const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

/// Whether `a` comes before `b`. Sequence numbers wrap around.
fn before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

struct Segment<'a> {
    seq: u32,
    ack: u32,
    flags: u8,
    window: usize,
    /// Largest segment the peer takes, from its options.
    mss: usize,
    /// Something arrived behind the next byte that the peer waits for, RFC 2018.
    gap: bool,
    data: &'a [u8],
}

impl<'a> Segment<'a> {
    fn parse(p: &'a [u8]) -> Option<Self> {
        let offset = usize::from(*p.get(12)? >> 4) * 4;
        if offset < HEADER {
            return None;
        }
        let (head, data) = p.split_at_checked(offset)?;
        let ack = be32(head, 8)?;
        let (mut mss, mut gap) = (536, false);
        let mut options = &head[HEADER..];
        while let [kind, rest @ ..] = options {
            options = match (kind, rest) {
                (0, _) => break,
                (1, _) => rest,
                (_, [len, ..]) => {
                    let body = rest.get(1..usize::from(*len).checked_sub(1)?)?;
                    match (kind, body) {
                        (2, [a, b]) => mss = usize::from(u16::from_be_bytes([*a, *b])),
                        // A part before that byte only says that it came twice.
                        (5, _) => gap = body.chunks(8).any(|part| be32(part, 0).is_some_and(|b| before(ack, b))),
                        _ => (),
                    }
                    &rest[1 + body.len()..]
                }
                _ => return None,
            };
        }
        Some(Self {
            seq: be32(head, 4)?,
            ack,
            flags: head[13],
            window: be16(head, 14)?.into(),
            mss: mss.clamp(256, MSS),
            gap,
            data,
        })
    }

    /// Room that the segment takes in the sequence.
    fn len(&self) -> u32 {
        let flag = |f| u32::from(self.flags & f != 0);
        self.data.len() as u32 + flag(SYN) + flag(FIN)
    }
}

/// Addresses of one conversation, from our point of view.
#[derive(Clone, Copy)]
pub(crate) struct Path {
    pub mac: Mac,
    pub ip: Ip,
    pub port: u16,
    pub peer: Endpoint,
}

impl Path {
    fn send<'a>(
        &self,
        seq: u32,
        ack: u32,
        flags: u8,
        window: usize,
        parts: impl Iterator<Item = &'a [u8]>,
        tx: &mut impl Transmit,
    ) -> bool {
        let mut f = [0u8; MAX_FRAME];
        let mut end = 34 + HEADER;
        if flags & SYN != 0 {
            // The largest segment that we take, and "please tell about gaps".
            f[end..end + 8].copy_from_slice(&[2, 4, (MSS >> 8) as u8, MSS as u8, 1, 1, 4, 2]);
            end += 8;
        }
        let offset = (end - 34) / 4;
        for p in parts {
            f[end..end + p.len()].copy_from_slice(p);
            end += p.len();
        }
        let len = end - 34;
        headers(&mut f, self.mac, self.peer.mac, self.ip, self.peer.ip, TCP, len);
        let t = &mut f[34..end];
        t[..2].copy_from_slice(&self.port.to_be_bytes());
        t[2..4].copy_from_slice(&self.peer.port.to_be_bytes());
        t[4..8].copy_from_slice(&seq.to_be_bytes());
        t[8..12].copy_from_slice(&ack.to_be_bytes());
        t[12] = (offset as u8) << 4;
        t[13] = flags;
        t[14..16].copy_from_slice(&(window as u16).to_be_bytes());
        let sum = checksum(pseudo_sum(self.ip, self.peer.ip, TCP, len), t);
        t[16..18].copy_from_slice(&sum.to_be_bytes());
        tx.transmit(&f[..end])
    }

    /// Refuses a segment that belongs to no connection.
    fn reset(&self, s: &Segment, tx: &mut impl Transmit) {
        if s.flags & RST != 0 {
            return;
        }
        let (seq, flags) = if s.flags & ACK != 0 { (s.ack, RST) } else { (0, RST | ACK) };
        self.send(seq, s.seq.wrapping_add(s.len()), flags, 0, core::iter::empty(), tx);
    }
}

pub struct Connection {
    id: u32,
    path: Path,
    /// We opened it, and we decide when it ends.
    outgoing: bool,
    /// Stays open while it is quiet.
    stream: bool,
    /// When to ask next whether anybody is there.
    ask_at: u64,
    /// Both sides know that the other one can hear them.
    open: bool,

    input: Vec<u8>,
    rcv_next: u32,
    peer_done: bool,
    ack_due: bool,

    out: VecDeque<Cow<'static, [u8]>>,
    /// Confirmed part of the first piece.
    head: usize,
    /// Bytes in `out` that are not confirmed.
    queued: usize,
    closing: bool,
    /// Our end was confirmed too.
    closed: bool,

    /// First number that is not confirmed, the next one to send, and one past the highest sent.
    una: u32,
    next: u32,
    max: u32,
    /// What the peer has room for, and what we dare to send before it is confirmed.
    window: usize,
    flight: usize,
    mss: usize,
    /// The end of what was sent before the last loss, RFC 6582. Until it is confirmed, a gap says
    /// nothing about a new loss.
    recover: u32,
    recovering: bool,
    /// Send only the first missing segment again. The later ones probably arrived.
    resend: bool,
    timer: Option<u64>,
    rto: u64,
    /// Smoothed time there and back, and how much it varies.
    rtt: Option<(u64, u64)>,
    /// When a byte was sent whose confirmation is being timed.
    timed: Option<(u32, u64)>,
    tries: u8,
    /// The peer has no room. Send one byte to learn when this changes.
    probe: bool,
    active_at: u64,
    /// Since when a request lies here that is not complete.
    began: Option<u64>,
}

impl Connection {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// What the peer sent and nobody consumed yet.
    pub fn input(&self) -> &[u8] {
        &self.input
    }

    pub fn consume(&mut self, n: usize) {
        // A streaming sender may wait for a whole segment even with a nonzero window.
        let room = WINDOW - self.input.len();
        self.input.drain(..n.min(self.input.len()));
        self.ack_due |= room == 0 || (room < MSS && WINDOW - self.input.len() >= MSS);
    }

    /// The peer will not send anything more.
    pub fn peer_done(&self) -> bool {
        self.peer_done
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Bytes given to [`Connection::send`] that did not arrive yet.
    pub fn waiting(&self) -> usize {
        self.queued
    }

    /// Everything given to [`Connection::send`] has arrived.
    pub fn is_idle(&self) -> bool {
        self.queued == 0
    }

    pub fn send(&mut self, data: impl Into<Cow<'static, [u8]>>) {
        let data = data.into();
        if !data.is_empty() && !self.closing {
            self.queued += data.len();
            self.out.push_back(data);
        }
    }

    /// Closes after everything has been sent.
    pub fn close(&mut self) {
        self.closing = true;
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    /// Returns false when the connection is over.
    fn receive(&mut self, now: u64, s: &Segment) -> bool {
        if self.outgoing && !self.open {
            // Only an answer to our own number counts.
            if s.flags & ACK == 0 || s.ack != self.max || self.max == self.una {
                return true;
            }
            if s.flags & RST != 0 {
                return false;
            }
            if s.flags & SYN == 0 {
                return true;
            }
            (self.open, self.una, self.next) = (true, s.ack, s.ack);
            (self.timer, self.tries, self.ack_due) = (None, 0, true);
            (self.rcv_next, self.window, self.mss) = (s.seq.wrapping_add(1), s.window, s.mss);
            self.active_at = now;
            self.measure(now);
            return true;
        }
        if s.flags & RST != 0 {
            // Only the exact number counts, a guess from outside does not.
            return s.seq != self.rcv_next;
        }
        if s.flags & (SYN | ACK) != ACK {
            self.ack_due = true;
            // Our answer to the SYN got lost, so do not wait for the timer.
            if !self.open {
                self.timer = Some(now);
            }
            return true;
        }
        if !self.open {
            if s.ack != self.next {
                return true;
            }
            (self.open, self.una) = (true, s.ack);
            (self.timer, self.tries) = (None, 0);
            self.measure(now);
        }
        // Whoever does not end their side after we did must not keep it for ever.
        if !self.closed {
            self.active_at = now;
        }
        self.confirmed(now, s);
        self.take(s);
        !(self.closed && self.peer_done)
    }

    fn take(&mut self, s: &Segment) {
        self.ack_due |= s.seq != self.rcv_next || s.len() > 0;
        // The beginning may be old. A gap, or nothing new, only gets the same answer again.
        let known = self.rcv_next.wrapping_sub(s.seq) as usize;
        let Some(new) = s.data.get(known..).filter(|_| !self.peer_done) else { return };
        let taken = new.len().min(WINDOW - self.input.len());
        self.input.extend(&new[..taken]);
        self.rcv_next = self.rcv_next.wrapping_add(taken as u32);
        if s.flags & FIN != 0 && taken == new.len() {
            self.rcv_next = self.rcv_next.wrapping_add(1);
            self.peer_done = true;
        }
    }

    /// Learns from the first confirmation of a segment that was sent once.
    fn measure(&mut self, now: u64) {
        let Some((_, sent)) = self.timed.take_if(|t| !before(self.una, t.0)) else {
            // Something got through, so do not wait much longer because of the losses before.
            // A few times the usual, because the measurement may be from a faster moment.
            let usual = self.rtt.map_or(RTO_START_MS, |(rtt, varies)| rtt + 4 * varies);
            self.rto = self.rto.min(4 * usual.max(RTO_MIN_MS));
            return;
        };
        let new = now - sent;
        let (rtt, varies) = match self.rtt {
            None => (new, new / 2),
            Some((rtt, varies)) => ((7 * rtt + new) / 8, (3 * varies + rtt.abs_diff(new)) / 4),
        };
        self.rtt = Some((rtt, varies));
        self.rto = (rtt + 4 * varies).clamp(RTO_MIN_MS, RTO_MAX_MS);
    }

    fn confirmed(&mut self, now: u64, s: &Segment) {
        if before(s.ack, self.una) || before(self.max, s.ack) {
            return;
        }
        self.window = s.window;
        // Later segments arrive, so the first one is lost. On the way over Wi-Fi they keep their
        // order, so one sign is enough.
        let lost = s.gap && !self.recovering && before(self.recover, s.ack);
        if lost {
            (self.recover, self.recovering, self.resend) = (self.max, true, true);
            self.flight = (self.flight / 2).max(2 * self.mss);
        }
        if s.ack == self.una {
            return;
        }
        let acked = s.ack.wrapping_sub(self.una) as usize;
        // Our end takes one number after the data.
        self.closed = acked > self.queued;
        let mut bytes = acked.min(self.queued);
        self.queued -= bytes;
        while let Some(first) = self.out.front() {
            let left = first.len() - self.head;
            if bytes < left {
                self.head += bytes;
                break;
            }
            bytes -= left;
            self.head = 0;
            self.out.pop_front();
        }
        self.una = s.ack;
        if before(self.next, s.ack) {
            self.next = s.ack;
        }
        self.recovering &= before(s.ack, self.recover);
        self.resend &= self.recovering;
        if self.recovering {
            // The end of one gap and the start of the next one.
            self.resend = true;
        } else {
            self.flight = (self.flight + acked).min(MAX_FLIGHT);
        }
        (self.tries, self.probe) = (0, false);
        self.measure(now);
        self.timer = (self.max != self.una).then_some(now + self.patience());
    }

    /// How long to wait for a confirmation. When the last segments of a burst are lost, nothing
    /// tells about it, so the first time ask early, RFC 8985.
    fn patience(&self) -> u64 {
        match self.rtt {
            Some((rtt, _)) if self.tries == 0 => (2 * rtt + EARLY_MS).min(self.rto),
            _ => self.rto,
        }
    }

    /// Sends what is due, at most one segment. Returns false when the connection is over.
    fn poll(&mut self, now: u64, tx: &mut impl Transmit) -> bool {
        let quiet = now.saturating_sub(self.active_at);
        if quiet >= if self.stream && !self.closing { STREAM_FORGET_MS } else { FORGET_MS } {
            return false;
        }
        if self.open && !self.outgoing && !self.stream && quiet >= IDLE_MS && self.queued == 0 {
            self.closing = true;
        }
        if !self.stream && !self.outgoing {
            // Whoever reads the input has taken every complete request by now.
            let partial = !self.input.is_empty() && self.queued == 0;
            self.began = partial.then(|| self.began.unwrap_or(now));
            self.closing |= self.began.is_some_and(|at| now.saturating_sub(at) >= REQUEST_MS);
        }
        if self.stream && self.open && !self.closing && quiet >= ASK_MS && now >= self.ask_at {
            self.ask_at = now + ASK_AGAIN_MS;
            // A number from before has to be answered, RFC 9293 3.8.4.
            let window = WINDOW - self.input.len();
            self.path.send(self.una.wrapping_sub(1), self.rcv_next, ACK, window, core::iter::empty(), tx);
        }
        if self.timer.is_some_and(|at| now >= at) {
            self.tries += 1;
            if self.tries > if self.open { TRIES } else { HANDSHAKE_TRIES } {
                return false;
            }
            self.timer = None;
            self.probe = self.window == 0;
            if self.open && self.tries == 1 && !self.probe {
                // The answer tells what else is missing.
                self.resend = true;
            } else {
                self.rto = (self.rto * 2).min(RTO_MAX_MS);
                self.next = self.una;
                self.flight = 2 * self.mss;
                // Everything goes out again from here, in order.
                self.recover = self.max;
                (self.recovering, self.resend) = (false, false);
            }
        }
        let from = if self.resend { self.una } else { self.next };
        let sent = from.wrapping_sub(self.una) as usize;
        let mut flags = ACK;
        let (mut skip, mut left) = (0, 0);
        if !self.open {
            if sent > 0 {
                return true;
            }
            flags = if self.outgoing { SYN } else { SYN | ACK };
        } else if sent < self.queued {
            let limit = self.flight.min(self.window.max(self.probe.into()));
            left = (self.queued - sent).min(self.mss).min(limit.saturating_sub(sent));
            // Do not cut a segment in pieces only because the window is almost full.
            if left < self.mss && left < self.queued - sent && sent > 0 {
                left = 0;
            }
            skip = self.head + sent;
            if sent + left == self.queued {
                flags |= PSH;
            }
            if self.window == 0 && self.timer.is_none() {
                self.timer = Some(now + self.patience());
            }
        } else if self.closing && !self.closed && sent == self.queued {
            flags |= FIN;
        }
        let len = left as u32 + u32::from(flags & (SYN | FIN) != 0);
        if len == 0 && !self.ack_due {
            return true;
        }
        let parts = self.out.iter().filter_map(|piece| {
            let start = skip.min(piece.len());
            skip -= start;
            let part = &piece[start..][..left.min(piece.len() - start)];
            left -= part.len();
            (!part.is_empty()).then_some(part)
        });
        let window = WINDOW - self.input.len();
        // Without room in the driver, the next round tries again.
        if self.path.send(from, self.rcv_next, flags, window, parts, tx) {
            (self.ack_due, self.resend) = (false, false);
            let end = from.wrapping_add(len);
            if before(from, self.max) {
                // Sent twice, so nobody knows which one gets confirmed.
                self.timed = None;
            } else if len > 0 {
                self.timed = self.timed.or(Some((end, now)));
            }
            if before(self.next, end) {
                self.next = end;
            }
            if before(self.max, end) {
                self.max = end;
            }
            if len > 0 && self.timer.is_none() {
                self.timer = Some(now + self.patience());
            }
        }
        true
    }

    /// May be dropped to make room: it has nothing to do.
    fn is_spare(&self) -> bool {
        // A quiet stream is still in use. One that we close must not stay because the end of it is
        // never confirmed.
        let done = if self.stream { self.closing } else { self.queued == 0 && (self.closing || self.input.is_empty()) };
        !self.outgoing && (!self.open || done)
    }
}

pub struct Tcp {
    pub(crate) port: u16,
    /// Whether connections stay open while they are quiet.
    streams: bool,
    connections: Vec<Connection>,
    last_id: u32,
    key: Key,
}

impl Tcp {
    pub(crate) fn new(port: u16) -> Self {
        Self { port, streams: false, connections: Vec::new(), last_id: 0, key: [0; 32] }
    }

    /// For connections that last for days.
    pub(crate) fn streams() -> Self {
        Self { streams: true, ..Self::new(0) }
    }

    /// `key` must be secret and random. It makes the first sequence numbers impossible to guess.
    pub(crate) fn start(&mut self, key: Key) {
        self.clear();
        self.key = key;
    }

    /// The first sequence number, RFC 6528. Whoever connects learns only the one of their own addresses. The
    /// clock keeps late segments of an earlier conversation out of a new one.
    fn first(&self, now: u64, path: &Path) -> u32 {
        let [a, b] = path.port.to_be_bytes();
        let [c, d] = path.peer.port.to_be_bytes();
        let [w, x, y, z, ..] = sha256(&[&self.key, &path.ip, &path.peer.ip, &[a, b, c, d]]);
        u32::from_be_bytes([w, x, y, z]).wrapping_add((now as u32).wrapping_mul(250))
    }

    pub(crate) fn clear(&mut self) {
        self.connections.clear();
    }

    /// Those that others opened to us.
    pub fn connections(&mut self) -> impl Iterator<Item = &mut Connection> {
        self.connections.iter_mut().filter(|c| !c.outgoing)
    }

    /// None if it is over in the meantime.
    pub fn connection(&mut self, id: u32) -> Option<&mut Connection> {
        self.connections.iter_mut().find(|c| c.id == id)
    }

    pub(crate) fn receive(&mut self, now: u64, path: Path, segment: &[u8], tx: &mut impl Transmit) {
        let Some(s) = Segment::parse(segment) else { return };
        let ends = |p: &Path| (p.port, p.peer.ip, p.peer.port);
        let known = self.connections.iter().position(|c| ends(&c.path) == ends(&path));
        if let Some(i) = known {
            if !self.connections[i].receive(now, &s) {
                // The last confirmation, if one is due. When it gets lost, a reset follows.
                self.connections[i].poll(now, tx);
                self.connections.remove(i);
            }
            return;
        }
        if path.port != self.port || s.flags & (SYN | ACK | RST) != SYN {
            path.reset(&s, tx);
            return;
        }
        if self.connections.len() >= if self.streams { STREAMS } else { CONNECTIONS } {
            let spare = self.connections.iter().enumerate().filter(|(_, c)| c.is_spare());
            // Without a spare one stay silent, the peer asks again in a second.
            let Some((oldest, _)) = spare.min_by_key(|(_, c)| c.active_at) else { return };
            self.connections.remove(oldest);
        }
        self.add(now, path, &s, false);
    }

    /// Opens a connection. It is gone when nobody answers or the other side refuses.
    pub(crate) fn connect(&mut self, now: u64, path: Path) -> u32 {
        // What we do not know yet comes with the answer.
        let s = Segment { seq: 0, ack: 0, flags: 0, window: 0, mss: MSS, gap: false, data: &[] };
        self.add(now, path, &s, true)
    }

    fn add(&mut self, now: u64, path: Path, s: &Segment, outgoing: bool) -> u32 {
        self.last_id = self.last_id.wrapping_add(1);
        let first = self.first(now, &path);
        self.connections.push(Connection {
            id: self.last_id,
            path,
            outgoing,
            stream: self.streams,
            ask_at: 0,
            open: false,
            input: Vec::new(),
            rcv_next: if outgoing { 0 } else { s.seq.wrapping_add(1) },
            peer_done: false,
            ack_due: false,
            out: VecDeque::new(),
            head: 0,
            queued: 0,
            closing: false,
            closed: false,
            una: first,
            next: first,
            max: first,
            window: s.window,
            flight: 4 * s.mss,
            mss: s.mss,
            recover: first,
            recovering: false,
            resend: false,
            timer: None,
            rto: RTO_START_MS,
            rtt: None,
            timed: None,
            tries: 0,
            probe: false,
            active_at: now,
            began: None,
        });
        self.last_id
    }

    /// Ends a connection without waiting for the other side.
    pub(crate) fn drop(&mut self, id: u32, tx: &mut impl Transmit) {
        if let Some(at) = self.connections.iter().position(|c| c.id == id) {
            let c = self.connections.remove(at);
            c.path.send(c.next, c.rcv_next, RST | ACK, 0, core::iter::empty(), tx);
        }
    }

    pub(crate) fn poll(&mut self, now: u64, tx: &mut impl Transmit) {
        self.connections.retain_mut(|c| c.poll(now, tx));
    }
}
