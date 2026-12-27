use super::*;
use std::{vec, vec::Vec};

const US: Mac = [2, 0, 0, 0, 0, 1];
const PEER: Mac = [2, 0, 0, 0, 0, 2];
const IP: Ip = [10, 0, 0, 5];
const SERVER: Ip = [10, 0, 0, 1];

fn run(f: impl FnOnce(&mut dyn FnMut(&[u8]))) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    f(&mut |x: &[u8]| out.push(x.to_vec()));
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
    wire::udp(PEER, SERVER, 67, to, &m, &mut |x: &[u8]| frame = x.to_vec());
    frame
}

fn bound() -> Stack {
    let mut s = Stack::new(US, 40404);
    s.link_up(0, 7);
    let d = run(|mut tx| s.poll(0, &mut tx));
    let r = run(|mut tx| assert!(s.receive(1, &reply(&d[0], 2), &mut tx).is_none()));
    assert_eq!(s.ip(), None);
    s.receive(2, &reply(&r[0], 5), &mut |_: &[u8]| ());
    assert_eq!(s.ip(), Some(IP));
    s
}

#[test]
fn dhcp_binds_renews_and_expires() {
    let mut s = bound();
    assert!(run(|mut tx| s.poll(49_000, &mut tx)).is_empty());
    let r = run(|mut tx| s.poll(51_000, &mut tx));
    assert_eq!(r.len(), 1);
    s.receive(51_010, &reply(&r[0], 5), &mut |_: &[u8]| ());
    assert!(run(|mut tx| s.poll(100_500, &mut tx)).is_empty());
    assert_eq!(s.ip(), Some(IP));
    s.poll(152_000, &mut |_: &[u8]| ());
    assert_eq!(s.ip(), None);
}

#[test]
fn dhcp_asks_for_unicast_first_and_accepts_it() {
    let mut s = Stack::new(US, 1);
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
    let mut s = Stack::new(US, 1);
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
    s.receive(2, &reply(&r[0], 6), &mut |_: &[u8]| ());
    assert_eq!(run(|mut tx| s.poll(3, &mut tx)).len(), 1);
}

#[test]
fn udp_roundtrip_and_corruption() {
    let mut s = bound();
    let mut f = Vec::new();
    let to = Endpoint { mac: US, ip: IP, port: 40404 };
    wire::udp(PEER, SERVER, 999, to, b"hello", &mut |x: &[u8]| f = x.to_vec());
    let (from, data) = s.receive(5, &f, &mut |_: &[u8]| ()).unwrap();
    assert_eq!((from, data), (Endpoint { mac: PEER, ip: SERVER, port: 999 }, &b"hello"[..]));
    let back = run(|mut tx| s.send(from, b"yo", &mut tx));
    assert_eq!((&back[0][..6], &back[0][HEADERS..]), (&PEER[..], &b"yo"[..]));
    for i in 14..f.len() {
        let mut bad = f.clone();
        bad[i] ^= 0x10;
        assert!(s.receive(5, &bad, &mut |_: &[u8]| ()).is_none(), "byte {i}");
    }
    for n in 0..f.len() {
        assert!(s.receive(5, &f[..n], &mut |_: &[u8]| ()).is_none());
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
}
