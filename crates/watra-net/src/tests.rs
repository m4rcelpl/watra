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
    m.extend([53, 1, kind, 54, 4, 10, 0, 0, 1, 51, 4, 0, 0, 0, 100]);
    m.extend([1, 4, 255, 255, 255, 0, 3, 4, 10, 0, 0, 1, 6, 8, 10, 0, 0, 1, 8, 8, 8, 8, 255]);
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
    s.link_up(0, [7; 32]);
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
    s.link_up(0, [7; 32]);
    let first = run(|mut tx| s.poll(0, &mut tx));
    let second = run(|mut tx| s.poll(1000, &mut tx));
    assert_eq!((first[0][HEADERS + 10], second[0][HEADERS + 10]), (0, 0x80));
    // The offer comes to our MAC and to the offered address, which is not ours yet.
    let mut offer = reply(&first[0], 2);
    offer[..6].copy_from_slice(&US);
    assert_eq!(run(|mut tx| assert!(s.receive(1001, &offer, &mut tx).is_none())).len(), 1);
}

#[test]
fn dhcp_tells_the_router_our_name() {
    let asks = |name: &str| {
        let mut s = Stack::new(US, 1, 80);
        s.name = name.into();
        s.link_up(0, [7; 32]);
        let discover = run(|mut tx| s.poll(0, &mut tx));
        let request = run(|mut tx| assert!(s.receive(1, &reply(&discover[0], 2), &mut tx).is_none()));
        [discover[0].clone(), request[0].clone()]
    };
    let option = |frame: &[u8]| {
        let mut rest = &frame[HEADERS + 240..];
        while rest[0] != 255 {
            let (this, next) = rest.split_at(2 + rest[1] as usize);
            if this[0] == 12 {
                return Some(this[2..].to_vec());
            }
            rest = next;
        }
        None
    };
    for frame in asks("watra-01020304") {
        assert_eq!(option(&frame).as_deref(), Some(&b"watra-01020304"[..]));
    }
    // The longest one that fits, and two that are left out.
    for (name, sent) in [("a".repeat(32), true), ("a".repeat(33), false), ("".into(), false)] {
        for frame in asks(&name) {
            assert_eq!(option(&frame), sent.then(|| name.clone().into_bytes()));
        }
    }
}

#[test]
fn dhcp_ignores_other_transactions_and_restarts_on_nak() {
    let mut s = Stack::new(US, 1, 80);
    s.link_up(0, [7; 32]);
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
    early: std::collections::BTreeMap<u32, Vec<u8>>,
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
        let mut c = Self {
            s,
            now: 100,
            seq: u32::MAX - 5,
            ack: 0,
            port,
            received: vec![],
            early: Default::default(),
            done: false,
        };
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
    /// Confirms everything in order, and tells about what waits behind a gap.
    fn confirm(&mut self) {
        let Some((from, data)) = self.early.iter().next() else {
            self.say(&[]);
            return;
        };
        let to = from.wrapping_add(data.len() as u32);
        let options = [&[1, 1, 5, 10], &from.to_be_bytes()[..], &to.to_be_bytes()].concat();
        let mut f = segment(self.port, 80, self.seq, self.ack, ACK, &options);
        f[46] = 8 << 4;
        f[50..52].fill(0);
        let sum = checksum(pseudo_sum(SERVER, IP, TCP, f.len() - 34), &f[34..]);
        f[50..52].copy_from_slice(&sum.to_be_bytes());
        self.give(&f);
    }
    /// Takes a segment like a real peer, which keeps those that came too early.
    fn take(&mut self, f: &[u8]) {
        let (seq, _, flags, data) = parts(f);
        if seq == self.ack {
            self.received.extend(data);
            self.ack = seq.wrapping_add(data.len() as u32 + u32::from(flags & 1));
            self.done |= flags & 1 != 0;
            while let Some(data) = self.early.remove(&self.ack) {
                self.received.extend(&data);
                self.ack = self.ack.wrapping_add(data.len() as u32);
            }
        } else if seq.wrapping_sub(self.ack) < 1 << 20 && !data.is_empty() {
            self.early.insert(seq, data.to_vec());
        }
    }
    fn conn(&mut self) -> &mut tcp::Connection {
        self.s.tcp.connections().next().unwrap()
    }
    /// One millisecond. `lost` decides the fate of every frame of ours.
    fn step(&mut self, mut lost: impl FnMut() -> bool) {
        self.now += 1;
        for f in run(|mut tx| self.s.poll(self.now, &mut tx)) {
            assert!(f.len() <= MAX_FRAME);
            if lost() {
                continue;
            }
            self.take(&f);
            if f.len() > 54 && !lost() || self.done {
                self.confirm();
            }
        }
    }
}

#[test]
fn a_streaming_upload_learns_when_a_full_segment_fits_again() {
    let mut c = Client::connect(bound(), 5000);
    for _ in 0..3 {
        c.say(&[0; 1072]);
        c.seq = c.seq.wrapping_add(1072);
    }
    c.step(|| false);
    c.conn().consume(1072);
    let replies = run(|mut tx| c.s.poll(c.now + 1, &mut tx));
    assert_eq!(replies.len(), 1);
    assert_eq!(u16::from_be_bytes([replies[0][48], replies[0][49]]) as usize, tcp::WINDOW - 2 * 1072);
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
            assert!(c.now < 5_000, "{bad}% loss: {} bytes", c.received.len());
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
        assert!(c.s.tcp.connections().next().is_none());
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
        assert!(s.tcp.connections().count() <= 8);
    }
    for now in 5..14_000 {
        s.poll(now, &mut |_: &[u8]| true);
    }
    assert!(s.tcp.connections().next().is_none());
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
fn tcp_waits_only_so_long_for_a_whole_request() {
    let mut s = bound();
    s.serve(true);
    // Somebody takes all places and sends one byte now and then.
    let mut places = vec![];
    for port in 0..8 {
        s.receive(5, &segment(port, 80, 1, 0, SYN, &[]), &mut |_: &[u8]| true);
        let answer = run(|mut tx| s.poll(5, &mut tx));
        places.push((port, parts(&answer[0]).0.wrapping_add(1)));
    }
    let tell = |s: &mut Stack, now: u64, n: u32| {
        for (port, ack) in &places {
            s.receive(now, &segment(*port, 80, 2 + n, *ack, ACK, b"G"), &mut |_: &[u8]| true);
        }
        s.poll(now, &mut |_: &[u8]| true);
    };
    for n in 0..5 {
        tell(&mut s, 10 + u64::from(n) * 1000, n);
    }
    let guest = |s: &mut Stack, now| {
        s.receive(now, &segment(9000, 80, 1, 0, SYN, &[]), &mut |_: &[u8]| true);
        run(|mut tx| s.poll(now, &mut tx)).iter().any(|f| parts(f).2 == SYN | ACK)
    };
    assert!(!guest(&mut s, 4_500));
    tell(&mut s, 5_100, 5);
    assert!(guest(&mut s, 5_200));

    // A long answer may take longer than that, also when the next request is already here.
    let mut c = Client::connect(bound(), 5000);
    c.say(b"GET");
    c.conn().send(vec![1; 9000]);
    c.now += 6_000;
    run(|mut tx| c.s.poll(c.now, &mut tx));
    assert!(!c.conn().is_closing());
}

#[test]
fn tcp_numbers_say_nothing_about_others() {
    let first = |seed: u8, port: u16| {
        let mut s = Stack::new(US, 40404, 80);
        s.host_up([seed; 32]);
        s.serve(true);
        let mut syn = segment(port, 80, 1, 0, SYN, &[]);
        wire::headers(&mut syn, PEER, US, SERVER, host::IP, TCP, 20);
        syn[50..52].fill(0);
        let sum = checksum(pseudo_sum(SERVER, host::IP, TCP, 20), &syn[34..]);
        syn[50..52].copy_from_slice(&sum.to_be_bytes());
        s.receive(5, &syn, &mut |_: &[u8]| true);
        wire::be32(&run(|mut tx| s.poll(5, &mut tx))[0], 38).unwrap()
    };
    assert_eq!(first(1, 1), first(1, 1));
    assert_ne!(first(1, 1), first(2, 1));
    // Neighbours are not a fixed step apart.
    assert_ne!(first(1, 2).wrapping_sub(first(1, 1)), first(1, 3).wrapping_sub(first(1, 2)));
}

#[test]
fn tcp_reset_needs_the_exact_number() {
    let mut c = Client::connect(bound(), 5000);
    c.give(&segment(5000, 80, c.seq.wrapping_add(1), 0, 4, &[]));
    assert_eq!(c.s.tcp.connections().count(), 1);
    c.give(&segment(5000, 80, c.seq, 0, 4, &[]));
    assert!(c.s.tcp.connections().next().is_none());
}

#[test]
fn tcp_is_silent_until_it_serves() {
    let mut s = bound();
    let syn = segment(1, 80, 1, 0, SYN, &[]);
    let https = segment(1, 443, 1, 0, SYN, &[]);
    let mut c = Client {
        s: bound(),
        now: 5,
        seq: 0,
        ack: 0,
        port: 1,
        received: vec![],
        early: Default::default(),
        done: false,
    };
    assert!(c.give(&syn).is_empty() && c.give(&https).is_empty());
    assert!(c.s.tcp.connections().next().is_none());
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
        if c.s.tcp.connections().next().is_none() {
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
            c.take(&f);
            c.confirm();
        }
        assert!(c.now < 10_000);
    }
    assert!(bytes < 60_000, "sent {bytes} bytes for 40000");
}

/// A frame from the router, which is also the name server.
fn from_router(port: u16, to: u16, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    wire::udp(PEER, SERVER, port, Endpoint { mac: US, ip: IP, port: to }, data, &mut |x: &[u8]| {
        f = x.to_vec();
        true
    });
    f
}

/// A segment from a server on the internet.
fn from_far(to: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut f = segment(7844, to, seq, ack, flags, data);
    let len = f.len() - 34;
    wire::headers(&mut f, PEER, US, FAR, IP, TCP, len);
    f[50..52].fill(0);
    let sum = checksum(pseudo_sum(FAR, IP, TCP, len), &f[34..]);
    f[50..52].copy_from_slice(&sum.to_be_bytes());
    f
}

const FAR: Ip = [198, 41, 192, 7];

#[test]
fn dials_a_name_on_the_internet() {
    let mut s = bound();
    s.serve(true);
    s.dial.start(10, "region1.example.com", 7844, [1, 2, 3, 4]);
    // Who is the router? A stranger answers for somebody else first.
    let ask = run(|mut tx| s.poll(10, &mut tx)).remove(0);
    assert_eq!((&ask[..6], &ask[20..22], &ask[38..42]), (&[0xff; 6][..], &[0, 1][..], &SERVER[..]));
    let arp = |ip: Ip, mac: Mac| [&US[..], &PEER, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2], &mac, &ip, &US, &IP].concat();
    s.receive(11, &arp([10, 0, 0, 9], [6; 6]), &mut |_: &[u8]| true);
    assert!(run(|mut tx| s.poll(12, &mut tx)).is_empty());
    s.receive(13, &arp(SERVER, PEER), &mut |_: &[u8]| true);

    let question = run(|mut tx| s.poll(14, &mut tx)).remove(0);
    let port = wire::be16(&question, 34).unwrap();
    assert_eq!((&question[..6], wire::be16(&question, 36)), (&PEER[..], Some(53)));
    let mut answer = question[HEADERS..].to_vec();
    (answer[2], answer[3], answer[7]) = (0x81, 0x80, 2);
    // An alias, then the address.
    answer.extend([0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 9, 0, 2, 0xc0, 12]);
    answer.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 9, 0, 4]);
    answer.extend(FAR);
    let mut guess = answer.clone();
    guess[1] ^= 1;
    for wrong in [from_router(53, port, &guess), from_router(53, port ^ 1, &answer)] {
        s.receive(15, &wrong, &mut |_: &[u8]| true);
        assert!(run(|mut tx| s.poll(15, &mut tx)).is_empty() && s.dial.is_looking());
    }
    for n in 0..answer.len() {
        assert!(dns::answer(&answer[..n], &question[HEADERS..]).is_none());
    }
    s.receive(16, &from_router(53, port, &answer), &mut |_: &[u8]| true);

    // The way to it leads through the router again.
    let syn = run(|mut tx| s.poll(17, &mut tx)).remove(0);
    let seq = wire::be32(&syn, 38).unwrap();
    assert_eq!((&syn[..6], &syn[30..34], syn[47]), (&PEER[..], &FAR[..], SYN));
    // A wrong number does not count, whatever it says.
    for flags in [SYN | ACK, 4 | ACK, 4] {
        s.receive(18, &from_far(port, 500, seq, flags, &[]), &mut |_: &[u8]| true);
        assert!(!s.dial.connection(&mut s.tcp).unwrap().is_open());
    }
    s.receive(19, &from_far(port, 500, seq.wrapping_add(1), SYN | ACK, &[]), &mut |_: &[u8]| true);
    let c = s.dial.connection(&mut s.tcp).unwrap();
    assert!(c.is_open());
    c.send(&b"hello"[..]);
    let out = run(|mut tx| s.poll(20, &mut tx)).remove(0);
    assert_eq!((wire::be32(&out, 42), out[47] & ACK, &out[54..]), (Some(501), ACK, &b"hello"[..]));
    s.receive(21, &from_far(port, 501, seq.wrapping_add(6), ACK, b"yes"), &mut |_: &[u8]| true);
    let c = s.dial.connection(&mut s.tcp).unwrap();
    assert_eq!((c.input(), c.waiting()), (&b"yes"[..], 0));
    // It does not look like a visitor, and does not have to make room for one.
    assert_eq!(s.tcp.connections().count(), 0);
    for port in 0..20 {
        s.receive(22, &segment(port, 80, 1, 0, SYN, &[]), &mut |_: &[u8]| true);
    }
    assert!(s.dial.connection(&mut s.tcp).is_some());
    let bye = run(|mut tx| s.dial.stop(&mut s.tcp, &mut tx));
    assert_eq!(bye[0][47], 4 | ACK);
}

#[test]
fn dial_gives_up_when_nobody_answers() {
    let mut s = bound();
    s.dial.start(10, "example.com", 1, [1, 2, 3, 4]);
    let sent = run(|mut tx| (10..11_000).for_each(|now| s.poll(now, &mut tx)));
    assert!(sent.len() == 15 && !s.dial.is_looking() && s.dial.connection(&mut s.tcp).is_none());
}

/// Both sides of the setup network are ours, so they can talk to each other.
#[test]
fn a_network_of_its_own_gives_addresses_and_leads_every_name_here() {
    let mut host = Stack::new(US, 40404, 80);
    host.host_up([1; 32]);
    host.serve(true);
    assert_eq!(host.ip(), Some(host::IP));
    let mut join = |mac: Mac| {
        let mut phone = Stack::new(mac, 1, 80);
        phone.link_up(0, [7; 32]);
        let mut frames = run(|mut tx| phone.poll(0, &mut tx));
        for _ in 0..2 {
            let answers: Vec<_> =
                frames.iter().flat_map(|f| run(|mut tx| assert!(host.receive(1, f, &mut tx).is_none()))).collect();
            frames =
                answers.iter().flat_map(|f| run(|mut tx| assert!(phone.receive(2, f, &mut tx).is_none()))).collect();
        }
        phone.dhcp.lease().unwrap()
    };
    let (a, b, again) = (join(PEER), join([2, 0, 0, 0, 0, 9]), join(PEER));
    assert_eq!((a.ip, b.ip, again.ip), ([192, 168, 4, 2], [192, 168, 4, 3], a.ip));
    assert_eq!((a.router, a.dns, a.mask), (Some(host::IP), Some(host::IP), [255, 255, 255, 0]));

    let mut ask = |question: &[u8]| {
        let mut f = Vec::new();
        wire::udp(PEER, a.ip, 5555, Endpoint { mac: US, ip: host::IP, port: 53 }, question, &mut |x: &[u8]| {
            f = x.to_vec();
            true
        });
        run(|mut tx| assert!(host.receive(5, &f, &mut tx).is_none())).pop().map(|f| f[HEADERS..].to_vec())
    };
    let question = dns::query(77, "captive.apple.com");
    assert_eq!(dns::answer(&ask(&question).unwrap(), &question), Some(host::IP));
    // An IPv6 address does not exist, which is an answer too.
    let mut v6 = question.clone();
    let at = v6.len() - 3;
    v6[at] = 28;
    let answer = ask(&v6).unwrap();
    assert_eq!((answer.len(), &answer[6..8]), (v6.len(), &[0, 0][..]));
    for cut in 0..question.len() {
        ask(&question[..cut]);
        assert!(host::dns(&question[..cut]).is_none());
    }
}

#[test]
fn garbage_for_the_setup_network_never_panics() {
    let mut h = host::Host::default();
    let mut m = vec![0u8; 240];
    m[..3].copy_from_slice(&[1, 1, 6]);
    m[236..].copy_from_slice(&[99, 130, 83, 99]);
    for code in 0..=255u8 {
        for len in 0..=6u8 {
            for tail in 0..=len {
                let bad = [&m[..], &[53, 1, 3, code, len], &vec![7; tail.into()]].concat();
                h.dhcp(US, &bad, &mut |_: &[u8]| true);
            }
        }
    }
    // More clients than addresses.
    for i in 0..=255u8 {
        m[33] = i;
        let discover = [&m[..], &[53, 1, 1, 255]].concat();
        let answered = run(|mut tx| {
            h.dhcp(US, &discover, &mut tx);
        });
        assert_eq!(answered.len(), usize::from(i < 100), "{i}");
    }
}

fn switch() -> Service {
    let text = vec!["sf=1".into(), "ci=8".into()];
    Service { kind: "_hap", name: "Brama \u{142}".into(), port: 8481, text }
}

/// Opens a connection to the service. Returns our next number, and theirs.
fn stream(s: &mut Stack, now: u64, port: u16) -> (u32, u32) {
    let give = |s: &mut Stack, f: &[u8]| assert!(s.receive(now, f, &mut |_: &[u8]| true).is_none());
    give(s, &segment(port, 8481, 9, 0, SYN, &[]));
    let answers = run(|mut tx| s.poll(now, &mut tx));
    let (seq, ack, ..) = answers.iter().map(|f| parts(f)).find(|p| p.2 == SYN | ACK).unwrap();
    give(s, &segment(port, 8481, ack, seq.wrapping_add(1), ACK, &[]));
    (ack, seq.wrapping_add(1))
}

#[test]
fn a_stream_lasts_as_long_as_somebody_answers() {
    let mut s = bound();
    s.offer(Some(switch()));
    let (seq, ack) = stream(&mut s, 10, 7000);
    // Somebody is there, and has nothing to say.
    let mut questions = 0;
    for now in (10..70_000).step_by(10) {
        for f in run(|mut tx| s.streams.poll(now, &mut tx)) {
            let (number, confirmed, flags, data) = parts(&f);
            // An old number, so that the other side has to answer.
            assert_eq!((number, confirmed, flags, data), (ack.wrapping_sub(1), seq, ACK, &[][..]));
            questions += 1;
            s.receive(now, &segment(7000, 8481, seq, ack, ACK, &[]), &mut |_: &[u8]| true);
        }
    }
    assert_eq!((questions, s.streams.connections().count()), (1, 1));
    // Nobody any more.
    let mut asked = 0;
    for now in (70_000..220_000).step_by(10) {
        asked += run(|mut tx| s.streams.poll(now, &mut tx)).len();
    }
    assert!((8..=10).contains(&asked), "{asked}");
    assert!(s.streams.connections().next().is_none());
}

#[test]
fn a_flood_does_not_end_streams_but_a_closed_one_gives_way() {
    let mut s = bound();
    s.offer(Some(switch()));
    for port in 0..10 {
        stream(&mut s, 10, port);
    }
    for port in 100..200 {
        s.receive(11, &segment(port, 8481, 1, 0, SYN, &[]), &mut |_: &[u8]| true);
    }
    assert_eq!(s.streams.connections().filter(|c| c.is_open()).count(), 10);
    // Its end is never confirmed.
    let id = s.streams.connections().next().unwrap().id();
    s.streams.connection(id).unwrap().close();
    stream(&mut s, 12, 300);
    assert!(s.streams.connection(id).is_none() && s.streams.connections().count() == 10);
    s.offer(None);
    assert!(s.streams.connections().next().is_none());
}

/// They confirm our end, but keep talking and never end their side.
#[test]
fn nobody_keeps_a_stream_that_we_closed() {
    let mut s = bound();
    s.offer(Some(switch()));
    let (seq, ack) = stream(&mut s, 10, 7000);
    s.streams.connections().next().unwrap().close();
    for now in (10..40_000).step_by(100) {
        run(|mut tx| s.streams.poll(now, &mut tx));
        s.receive(now, &segment(7000, 8481, seq, ack.wrapping_add(1), ACK, &[]), &mut |_: &[u8]| true);
    }
    assert!(s.streams.connections().next().is_none());
}

#[test]
fn the_service_is_only_for_neighbours() {
    let mut s = bound();
    s.name = "watra-0a".into();
    let syn = segment(1, 8481, 1, 0, SYN, &[]);
    let far = {
        let mut f = segment(1, 8481, 1, 0, SYN, &[]);
        let us = [10, 0, 1, 9];
        wire::headers(&mut f, PEER, US, us, IP, TCP, 20);
        f[50..52].fill(0);
        let sum = checksum(pseudo_sum(us, IP, TCP, 20), &f[34..]);
        f[50..52].copy_from_slice(&sum.to_be_bytes());
        f
    };
    let give = |s: &mut Stack, f: &[u8]| {
        run(|mut tx| assert!(s.receive(5, f, &mut tx).is_none())).len() + s.streams.connections().count()
    };
    assert_eq!(give(&mut s, &syn), 0, "not offered");
    s.offer(Some(switch()));
    assert_eq!((give(&mut s, &far), give(&mut s, &syn)), (0, 1));
    // The panel stays closed.
    assert!(give(&mut s, &segment(1, 80, 1, 0, SYN, &[])) == 1 && s.tcp.connections().next().is_none());
}

#[test]
fn tells_neighbours_about_its_service() {
    let mut s = bound();
    s.name = "watra-0a".into();
    s.offer(Some(switch()));
    let hello = run(|mut tx| s.poll(3, &mut tx));
    let has = |f: &[u8], part: &[u8]| f.windows(part.len()).any(|w| w == part);
    let kind = b"\x04_hap\x04_tcp\x05local\0";
    let own = [&[8], "Brama \u{142}".as_bytes(), kind].concat();
    // Where it is, and what it says: priority, weight, port and host.
    let place = [&[0, 0, 0, 0, 0x21, 0x21][..], b"\x08watra-0a\x05local\0"].concat();
    let ask = |s: &mut Stack, name: &[u8], kind: u8, from: Ip, port: u16| {
        let q = [&[0, 9, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0], name, &[0, kind, 0, 1]].concat();
        let mut f = Vec::new();
        wire::udp(PEER, from, port, mdns::GROUP, &q, &mut |x: &[u8]| {
            f = x.to_vec();
            true
        });
        run(|mut tx| assert!(s.receive(9, &f, &mut tx).is_none()))
    };
    for (name, number) in [(&kind[..], 12), (&own, 33), (&own, 16)] {
        let answer = ask(&mut s, name, number, SERVER, 5353);
        for f in [&answer[0], &hello[0]] {
            assert_eq!(f[HEADERS + 7], 5);
            assert!(has(f, &own) && has(f, &place) && has(f, b"\x04sf=1\x04ci=8") && has(f, &IP));
        }
    }
    assert!(ask(&mut s, b"\x05_http\x04_tcp\x05local\0", 12, SERVER, 5353).is_empty());
    assert!(ask(&mut s, kind, 12, [10, 0, 1, 9], 5353).is_empty(), "not a neighbour");
    // News go out at once, and nothing after the end.
    let paired = Service { text: vec!["sf=0".into()], ..switch() };
    s.offer(Some(paired));
    assert!(has(&run(|mut tx| s.poll(10, &mut tx))[0], b"\x04sf=0"));
    s.offer(None);
    assert!(ask(&mut s, kind, 12, SERVER, 5353).is_empty());
}

#[test]
fn takes_an_old_name_of_the_service_back() {
    let mut s = bound();
    s.name = "watra-0a".into();
    let named = |name: &str| Some(Service { name: name.into(), ..switch() });
    let kind = b"\x04_hap\x04_tcp\x05local\0";
    // Valid for zero seconds, and nothing else in the message.
    let bye = |name: &str| {
        let own = [&[name.len() as u8], name.as_bytes(), kind].concat();
        let head = [0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        [&head[..], kind, &[0, 12, 0, 1, 0, 0, 0, 0, 0, own.len() as u8], &own].concat()
    };
    let told = |s: &mut Stack, now: u64| {
        // Without the renewals of the address.
        let sent = run(|mut tx| s.poll(now, &mut tx));
        let ours = sent.iter().filter(|f| f[HEADERS - 6..][..2] == mdns::PORT.to_be_bytes());
        ours.map(|f| f[HEADERS..].to_vec()).collect::<Vec<_>>()
    };
    s.offer(named("Test"));
    assert_eq!((told(&mut s, 10).len(), told(&mut s, 1_010).len()), (1, 1));
    // Another name, and the old one goes first. Said twice, and never again.
    s.offer(named("Dioda"));
    for now in [2_000, 3_000] {
        let out = told(&mut s, now);
        assert!(out.len() == 2 && out[0] == bye("Test") && out[1][7] == 5, "{now}");
        assert!(told(&mut s, now + 999).is_empty());
    }
    assert_eq!(told(&mut s, 63_000).len(), 1);
    // Turned off while the panel is closed too: only the goodbye.
    s.offer(None);
    assert_eq!((told(&mut s, 64_000), told(&mut s, 65_000)), (vec![bye("Dioda")], vec![bye("Dioda")]));
    assert!(told(&mut s, 66_000).is_empty());
    // Off and on again under the same name: nobody may hear that it is gone after it is back.
    s.offer(named("Test"));
    told(&mut s, 66_001);
    s.offer(None);
    s.offer(named("Test"));
    let out = told(&mut s, 66_002);
    assert!(out.len() == 1 && out[0][7] == 5);
    // In other letters it is the same name, so it may not be taken back either.
    s.offer(named("TEST"));
    let out = told(&mut s, 66_003);
    assert!(out.len() == 1 && out[0][7] == 5);
    // Off, and then on under another one.
    s.offer(None);
    s.offer(named("Dioda"));
    assert!(told(&mut s, 66_004)[0] == bye("TEST"));
    // Not a word in the network that the device makes itself.
    s.link_down();
    s.host_up([1; 32]);
    s.offer(None);
    assert!(told(&mut s, 67_004).is_empty());
    s.offer(named("Test"));
    assert!(told(&mut s, 68_004).is_empty());
}
