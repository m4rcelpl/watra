use super::*;
use std::{vec, vec::Vec};

const US: Mac = [2, 0, 0, 0, 0, 1];
const PEER: Mac = [2, 0, 0, 0, 0, 2];
const IP: Ip = [10, 0, 0, 5];
const SERVER: Ip = [10, 0, 0, 1];

fn run(f: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool)) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    f(&mut |x: &[u8]| {
        out.push(x.to_vec());
        true
    });
    out
}

fn reply(discover: &[u8], kind: u8) -> Vec<u8> {
    let mut m = discover[HEADERS..].to_vec();
    m[0] = 2;
    m[16..20].copy_from_slice(&IP);
    m.truncate(240);
    m.extend([53, 1, kind, 54, 4, 10, 0, 0, 1, 51, 4, 0, 0, 0, 100, 255]);
    let mut frame = Vec::new();
    let to = Endpoint { mac: [0xff; 6], ip: [255; 4], port: 68 };
    wire::udp(PEER, SERVER, 67, to, &m, &mut |x: &[u8]| {
        frame = x.to_vec();
        true
    });
    frame
}

fn bound() -> Stack {
    let mut s = Stack::new(US, 40404, 80);
    s.link_up(0, 7);
    let d = run(|mut tx| s.poll(0, &mut tx));
    let r = run(|mut tx| assert!(s.receive(1, &reply(&d[0], 2), &mut tx).is_none()));
    assert_eq!(s.ip(), None);
    s.receive(2, &reply(&r[0], 5), &mut |_: &[u8]| true);
    assert_eq!(s.ip(), Some(IP));
    s
}

#[test]
fn dhcp_binds_renews_and_expires() {
    let mut s = bound();
    assert!(run(|mut tx| s.poll(49_000, &mut tx)).is_empty());
    let r = run(|mut tx| s.poll(51_000, &mut tx));
    assert_eq!(r.len(), 1);
    s.receive(51_010, &reply(&r[0], 5), &mut |_: &[u8]| true);
    assert!(run(|mut tx| s.poll(100_500, &mut tx)).is_empty());
    assert_eq!(s.ip(), Some(IP));
    s.poll(152_000, &mut |_: &[u8]| true);
    assert_eq!(s.ip(), None);
}

#[test]
fn dhcp_asks_for_unicast_first_and_accepts_it() {
    let mut s = Stack::new(US, 1, 80);
    s.link_up(0, 7);
    let first = run(|mut tx| s.poll(0, &mut tx));
    let second = run(|mut tx| s.poll(1000, &mut tx));
    assert_eq!((first[0][HEADERS + 10], second[0][HEADERS + 10]), (0, 0x80));
    // The offer comes to our MAC and to the offered address, which is not ours yet.
    let mut offer = reply(&first[0], 2);
    offer[..6].copy_from_slice(&US);
    assert_eq!(run(|mut tx| assert!(s.receive(1001, &offer, &mut tx).is_none())).len(), 1);
}

#[test]
fn dhcp_ignores_other_transactions_and_restarts_on_nak() {
    let mut s = Stack::new(US, 1, 80);
    s.link_up(0, 7);
    let d = run(|mut tx| s.poll(0, &mut tx));
    let mut other = d[0].clone();
    other[HEADERS + 7] ^= 1;
    assert!(
        run(|mut tx| {
            let _ = s.receive(1, &reply(&other, 2), &mut tx);
        })
        .is_empty()
    );
    let r = run(|mut tx| {
        let _ = s.receive(1, &reply(&d[0], 2), &mut tx);
    });
    s.receive(2, &reply(&r[0], 6), &mut |_: &[u8]| true);
    assert_eq!(run(|mut tx| s.poll(3, &mut tx)).len(), 1);
}

#[test]
fn udp_roundtrip_and_corruption() {
    let mut s = bound();
    let mut f = Vec::new();
    let to = Endpoint { mac: US, ip: IP, port: 40404 };
    wire::udp(PEER, SERVER, 999, to, b"hello", &mut |x: &[u8]| {
        f = x.to_vec();
        true
    });
    let (from, data) = s.receive(5, &f, &mut |_: &[u8]| true).unwrap();
    assert_eq!((from, data), (Endpoint { mac: PEER, ip: SERVER, port: 999 }, &b"hello"[..]));
    let back = run(|mut tx| s.send(from, b"yo", &mut tx));
    assert_eq!((&back[0][..6], &back[0][HEADERS..]), (&PEER[..], &b"yo"[..]));
    for i in 14..f.len() {
        let mut bad = f.clone();
        bad[i] ^= 0x10;
        assert!(s.receive(5, &bad, &mut |_: &[u8]| true).is_none(), "byte {i}");
    }
    for n in 0..f.len() {
        assert!(s.receive(5, &f[..n], &mut |_: &[u8]| true).is_none());
    }
}

#[test]
fn arp_and_ping() {
    let mut s = bound();
    let mut arp = vec![0xff; 6];
    arp.extend(PEER);
    arp.extend([8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
    arp.extend(PEER);
    arp.extend(SERVER);
    arp.extend([0; 6]);
    arp.extend(IP);
    let r = run(|mut tx| {
        let _ = s.receive(5, &arp, &mut tx);
    });
    assert_eq!((&r[0][..6], &r[0][20..32]), (&PEER[..], &[0, 2, 2, 0, 0, 0, 0, 1, 10, 0, 0, 5][..]));

    let mut f = vec![0; 34];
    wire::headers(&mut f, PEER, US, SERVER, IP, 1, 12);
    let mut icmp = vec![8, 0, 0, 0, 1, 2, 3, 4, 9, 9, 9, 9];
    let sum = checksum(0, &icmp);
    icmp[2..4].copy_from_slice(&sum.to_be_bytes());
    f.extend(&icmp);
    let r = run(|mut tx| {
        let _ = s.receive(5, &f, &mut tx);
    });
    assert_eq!((r[0][34], checksum(0, &r[0][34..]), &r[0][38..]), (0, 0, &icmp[4..]));

    // The longest ping of an ordinary network. An answer would not fit into the driver.
    let mut icmp = vec![0; 1480];
    icmp[0] = 8;
    let sum = checksum(0, &icmp);
    icmp[2..4].copy_from_slice(&sum.to_be_bytes());
    let mut f = vec![0; 34];
    wire::headers(&mut f, PEER, US, SERVER, IP, 1, icmp.len());
    f.extend(&icmp);
    assert!(run(|mut tx| assert!(s.receive(5, &f, &mut tx).is_none())).is_empty());
}

/// A browser on the other end of a network that loses, repeats and reorders.
struct Client {
    s: Stack,
    now: u64,
    seq: u32,
    ack: u32,
    port: u16,
    received: Vec<u8>,
    done: bool,
}

const SYN: u8 = 2;
const ACK: u8 = 16;

fn segment(port: u16, dport: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0; 54];
    f.extend(data);
    let len = f.len() - 34;
    wire::headers(&mut f, PEER, US, SERVER, IP, TCP, len);
    let t = &mut f[34..];
    t[..2].copy_from_slice(&port.to_be_bytes());
    t[2..4].copy_from_slice(&dport.to_be_bytes());
    t[4..8].copy_from_slice(&seq.to_be_bytes());
    t[8..12].copy_from_slice(&ack.to_be_bytes());
    (t[12], t[13]) = (5 << 4, flags);
    t[14..16].copy_from_slice(&60_000u16.to_be_bytes());
    let sum = checksum(pseudo_sum(SERVER, IP, TCP, len), t);
    t[16..18].copy_from_slice(&sum.to_be_bytes());
    f
}

/// Sequence number, acknowledgement, flags and data.
fn parts(f: &[u8]) -> (u32, u32, u8, &[u8]) {
    let n = |at| wire::be32(f, at).unwrap();
    assert_eq!(checksum(pseudo_sum(IP, SERVER, TCP, f.len() - 34), &f[34..]), 0);
    (n(38), n(42), f[47], &f[34 + usize::from(f[46] >> 4) * 4..])
}

impl Client {
    fn connect(s: Stack, port: u16) -> Self {
        let mut c = Self { s, now: 100, seq: u32::MAX - 5, ack: 0, port, received: vec![], done: false };
        c.s.serve(true);
        let mut syn = segment(port, 80, c.seq, 0, SYN, &[]);
        // An offer of large segments, like the one of every real peer.
        syn.extend([2, 4, 0xff, 0xff]);
        wire::headers(&mut syn, PEER, US, SERVER, IP, TCP, 24);
        syn[46] = 6 << 4;
        syn[50..52].fill(0);
        let sum = checksum(pseudo_sum(SERVER, IP, TCP, 24), &syn[34..]);
        syn[50..52].copy_from_slice(&sum.to_be_bytes());
        assert!(c.give(&syn).is_empty());
        let answer = run(|mut tx| c.s.poll(c.now, &mut tx));
        let (seq, ack, flags, _) = parts(&answer[0]);
        assert_eq!((ack, flags), (c.seq.wrapping_add(1), SYN | ACK));
        (c.seq, c.ack) = (ack, seq.wrapping_add(1));
        c.say(&[]);
        c
    }
    fn give(&mut self, frame: &[u8]) -> Vec<Vec<u8>> {
        run(|mut tx| assert!(self.s.receive(self.now, frame, &mut tx).is_none()))
    }
    fn say(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let f = segment(self.port, 80, self.seq, self.ack, ACK, data);
        self.give(&f)
    }
    fn conn(&mut self) -> &mut tcp::Connection {
        &mut self.s.tcp.connections()[0]
    }
    /// One millisecond. `lost` decides the fate of every frame of ours.
    fn step(&mut self, mut lost: impl FnMut() -> bool) {
        self.now += 1;
        for f in run(|mut tx| self.s.poll(self.now, &mut tx)) {
            assert!(f.len() <= MAX_FRAME);
            if lost() {
                continue;
            }
            let (seq, _, flags, data) = parts(&f);
            if seq == self.ack {
                self.received.extend(data);
                self.ack = seq.wrapping_add(data.len() as u32 + u32::from(flags & 1));
                self.done |= flags & 1 != 0;
            }
            if (!data.is_empty() || flags & 1 != 0) && !lost() {
                self.say(&[]);
            }
        }
    }
}

#[test]
fn tcp_delivers_everything_over_a_bad_network() {
    let file: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
    for bad in [0, 3, 20] {
        let mut c = Client::connect(bound(), 5000);
        c.say(b"GET");
        c.say(b"GET"); // a repeated segment counts once
        assert_eq!(c.conn().input(), b"GET");
        c.conn().consume(3);
        c.seq = c.seq.wrapping_add(3);
        let (head, tail) = file.split_at(777);
        c.conn().send(head.to_vec());
        c.conn().send(tail.to_vec());
        c.conn().close();
        let mut random = 1u32;
        while !c.done {
            c.step(|| {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (random >> 16) % 100 < bad
            });
            assert!(c.now < 45_000, "{bad}% loss: {} bytes", c.received.len());
        }
        assert!(c.received == file, "{bad}% loss");
        if bad == 0 {
            // One full segment every millisecond, without pauses.
            assert!(c.now < 180, "{} ms", c.now);
        }
        // Our end of the conversation, and it is forgotten.
        let fin = segment(5000, 80, c.seq, c.ack, ACK | 1, &[]);
        let last = c.give(&fin);
        assert_eq!(parts(&last[0]).1, c.seq.wrapping_add(1));
        assert!(c.s.tcp.connections().is_empty());
    }
}

#[test]
fn tcp_takes_only_what_is_in_order_and_fits() {
    let mut c = Client::connect(bound(), 5000);
    let later = segment(5000, 80, c.seq.wrapping_add(4), c.ack, ACK, b"late");
    c.give(&later);
    assert!(c.conn().input().is_empty());
    let again = run(|mut tx| c.s.poll(c.now, &mut tx));
    assert_eq!(parts(&again[0]).1, c.seq, "asks for the missing part");
    c.say(b"soon");
    c.give(&later);
    assert_eq!(c.conn().input(), b"soonlate");
    c.seq = c.seq.wrapping_add(8);
    for _ in 0..5 {
        c.say(&[1; 1400]);
        c.seq = c.seq.wrapping_add(1400);
    }
    assert!(c.conn().input().len() <= tcp::WINDOW);
}

#[test]
fn tcp_forgets_silent_peers_and_survives_a_flood() {
    let mut s = bound();
    s.serve(true);
    for port in 0..1000 {
        s.receive(5, &segment(port, 80, 1, 0, SYN, &[]), &mut |_: &[u8]| true);
        assert!(s.tcp.connections().len() <= 8);
    }
    for now in 5..14_000 {
        s.poll(now, &mut |_: &[u8]| true);
    }
    assert!(s.tcp.connections().is_empty());
    // Finished requests give way to new connections, a running one does not.
    let mut c = Client::connect(s, 7000);
    c.conn().send(vec![1; 9000]);
    for port in 0..20 {
        c.give(&segment(port, 80, 1, 0, SYN, &[]));
    }
    assert_eq!(c.conn().input(), b"");
    assert!(!c.conn().is_idle());
}

#[test]
fn tcp_reset_needs_the_exact_number() {
    let mut c = Client::connect(bound(), 5000);
    c.give(&segment(5000, 80, c.seq.wrapping_add(1), 0, 4, &[]));
    assert_eq!(c.s.tcp.connections().len(), 1);
    c.give(&segment(5000, 80, c.seq, 0, 4, &[]));
    assert!(c.s.tcp.connections().is_empty());
}

#[test]
fn tcp_is_silent_until_it_serves() {
    let mut s = bound();
    let syn = segment(1, 80, 1, 0, SYN, &[]);
    let https = segment(1, 443, 1, 0, SYN, &[]);
    let mut c = Client { s: bound(), now: 5, seq: 0, ack: 0, port: 1, received: vec![], done: false };
    assert!(c.give(&syn).is_empty() && c.give(&https).is_empty());
    assert!(c.s.tcp.connections().is_empty());
    // A browser that tries HTTPS first must learn at once that there is none.
    s.serve(true);
    c.s = s;
    assert_eq!(parts(&c.give(&https)[0]).2, 4 | ACK);
}

#[test]
fn tcp_garbage_never_panics() {
    let mut c = Client::connect(bound(), 5000);
    c.conn().send(vec![1; 5000]);
    let mut random = 7u32;
    for _ in 0..50_000 {
        let mut next = || {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            random >> 8
        };
        let near = |base: u32, r: u32| base.wrapping_add(r % 6000).wrapping_sub(3000);
        let (seq, ack) = (near(c.seq, next()), near(c.ack, next()));
        let mut f = segment(5000, 80, seq, ack, next() as u8 & 0x1b, &vec![3; next() as usize % 1400]);
        f[46] = next() as u8; // the length of the options
        f[50..52].fill(0);
        let sum = checksum(pseudo_sum(SERVER, IP, TCP, f.len() - 34), &f[34..]);
        f[50..52].copy_from_slice(&sum.to_be_bytes());
        c.give(&f);
        c.now += u64::from(next() % 8 == 0);
        c.s.poll(c.now, &mut |_: &[u8]| true);
        if c.s.tcp.connections().is_empty() {
            let (now, s) = (c.now, c.s);
            c = Client::connect(s, 5000);
            c.now = c.now.max(now);
            c.conn().send(vec![1; 5000]);
        }
    }
}

#[test]
fn answers_to_its_name() {
    let mut s = bound();
    s.name = "watra-0a".into();
    s.serve(true);
    let hello = run(|mut tx| s.poll(3, &mut tx));
    assert_eq!((hello.len(), &hello[0][..6]), (1, &mdns::MAC[..]));
    assert!(hello[0].windows(4).any(|w| w == IP) && run(|mut tx| s.poll(4, &mut tx)).is_empty());
    let mut ask = |name: &[u8], from: u16, class: u8| {
        // An address question for IPv6 too, which points to the name of the first one.
        let q = [&[0, 9, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0], name, &[0, 28, class, 1, 0xc0, 12, 0, 1, class, 1]].concat();
        let mut f = Vec::new();
        wire::udp(PEER, SERVER, from, mdns::GROUP, &q, &mut |x: &[u8]| {
            f = x.to_vec();
            true
        });
        run(|mut tx| assert!(s.receive(9, &f, &mut tx).is_none()))
    };
    let answer = ask(b"\x08WATRA-0A\x05local\0", 5353, 0);
    assert_eq!((&answer[0][..6], &answer[0][30..34]), (&mdns::MAC[..], &mdns::GROUP.ip[..]));
    assert!(answer[0].windows(6).any(|w| w == [&[0, 4], &IP[..]].concat()));
    // Asked for a direct answer, and by a simple resolver, which gets its number back.
    assert_eq!(ask(b"\x08watra-0a\x05local\0", 5353, 0x80)[0][..6], PEER);
    let simple = ask(b"\x08watra-0a\x05local\0", 6000, 0);
    assert_eq!((&simple[0][36..38], &simple[0][HEADERS..HEADERS + 2]), (&6000u16.to_be_bytes()[..], &[0, 9][..]));
    assert!(ask(b"\x08watra-0b\x05local\0", 5353, 0).is_empty());
    assert!(ask(b"\x08watra-0a\0", 5353, 0).is_empty());
    assert!(ask(b"\xc0\x0c", 5353, 0).is_empty(), "a name that points to itself");
}

#[test]
fn tcp_does_not_repeat_itself_on_a_slow_way() {
    // Every answer takes 600 ms, more than the shortest time to wait for one.
    let mut c = Client::connect(bound(), 5000);
    c.conn().send(vec![7; 40_000]);
    let (mut late, mut bytes) = (std::collections::VecDeque::new(), 0);
    while c.received.len() < 40_000 {
        c.now += 1;
        for f in run(|mut tx| c.s.poll(c.now, &mut tx)) {
            bytes += parts(&f).3.len();
            late.push_back((c.now + 600, f));
        }
        while late.front().is_some_and(|l| l.0 <= c.now) {
            let f = late.pop_front().unwrap().1;
            let (seq, _, _, data) = parts(&f);
            if seq == c.ack {
                c.received.extend(data);
                c.ack = seq.wrapping_add(data.len() as u32);
            }
            c.say(&[]);
        }
        assert!(c.now < 10_000);
    }
    assert!(bytes < 60_000, "sent {bytes} bytes for 40000");
}
