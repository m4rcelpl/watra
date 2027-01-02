//! A small server that speaks for Cloudflare, and lies on request.

use alloc::{boxed::Box, vec, vec::Vec};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use watra_proto::{
    crypto::{Key, hmac, sha256},
    msg::TunnelState,
};

use crate::{
    Carrier, Client, Credentials, Failure, QUEUE, Request, Session, Wire,
    cert::{self, Authority, Trust},
    crypto::{self, Cipher, expand},
    h2::Http2,
    hpack, rpc,
    tls::Tls,
};

const AUTHORITY: Key = [3; 32];
const SERVER: Key = [4; 32];

fn der(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let len = body.len();
    let head = if len < 128 { vec![kind, len as u8] } else { vec![kind, 0x82, (len >> 8) as u8, len as u8] };
    [head, body].concat()
}

fn sign(secret: &Key, message: &[u8]) -> Vec<u8> {
    let signature: Signature = SigningKey::from_slice(secret).unwrap().sign(message);
    signature.to_der().as_bytes().to_vec()
}

fn point(secret: &Key) -> Vec<u8> {
    crypto::public(&crypto::secret(secret).unwrap()).as_bytes().to_vec()
}

/// An extension, critical or not.
fn extension(id: u8, critical: bool, value: &[u8]) -> Vec<u8> {
    let critical = if critical { der(1, &[&[0xff]]) } else { Vec::new() };
    der(0x30, &[&der(6, &[&[0x55, 0x1d, id]]), &critical, &der(4, &[value])])
}

fn names(name: &str) -> Vec<u8> {
    extension(0x11, false, &der(0x30, &[&der(0x82, &[b"other.example"]), &der(0x82, &[name.as_bytes()])]))
}

fn purpose(last: u8) -> Vec<u8> {
    extension(0x25, false, &der(0x30, &[&der(6, &[&[0x2b, 6, 1, 5, 5, 7, 3, last]])]))
}

/// What an authority has: permission to sign, and how many others may stand below it.
fn may_sign(below: u8) -> Vec<u8> {
    let basic = der(0x30, &[&der(1, &[&[0xff]]), &der(2, &[&[below]])]);
    [extension(0x0f, true, &[3, 2, 1, 6]), extension(0x13, true, &basic)].concat()
}

fn issue(by: (&str, &Key), to: (&str, &Key), extensions: &[u8]) -> Vec<u8> {
    let algorithm =
        der(0x30, &[&[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7]]);
    issue_key(by, to.0, &der(0x30, &[&algorithm, &der(3, &[&[0], &point(to.1)])]), extensions)
}

fn server384() -> p384::ecdsa::SigningKey {
    p384::ecdsa::SigningKey::from_slice(&[4; 48]).unwrap()
}

/// As watra.cc does it: an authority between, and a server with a key on P-384.
fn long_chain(middle: &Key) -> Vec<Vec<u8>> {
    let algorithm = der(0x30, &[&[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 5, 0x2b, 0x81, 4, 0, 0x22]]);
    let point = server384().verifying_key().to_sec1_point(false);
    let key = der(0x30, &[&algorithm, &der(3, &[&[0], point.as_bytes()])]);
    vec![
        issue_key(("Middle", middle), "server", &key, &names("*.cftunnel.com")),
        issue(("Test Root", &AUTHORITY), ("Middle", &[5; 32]), &may_sign(0)),
    ]
}

fn issue_key(by: (&str, &Key), subject: &str, key: &[u8], extensions: &[u8]) -> Vec<u8> {
    let empty = der(0x30, &[]);
    let extensions = der(0xa3, &[&der(0x30, &[extensions])]);
    let version = der(0xa0, &[&[2, 1, 2]]);
    let (issuer, subject) = (der(0x30, &[by.0.as_bytes()]), der(0x30, &[subject.as_bytes()]));
    let signed = der(0x30, &[&version, &der(2, &[&[5]]), &empty, &issuer, &empty, &subject, key, &extensions]);
    der(0x30, &[&signed, &empty, &der(3, &[&[0], &sign(by.1, &signed)])])
}

fn certificate(authority: &Key, name: &str) -> Vec<u8> {
    let usage = extension(0x0f, true, &[3, 2, 7, 0x80]);
    issue(("Test Root", authority), ("server", &SERVER), &[usage, purpose(1), names(name)].concat())
}

fn trust() -> &'static Trust {
    let authorities = Box::leak(Box::new([Authority { name: "Test Root", key: point(&AUTHORITY).leak() }]));
    Box::leak(Box::new(Trust { authorities, name: "h2.cftunnel.com" }))
}

/// The key of the server, when everything is right.
fn checked(list: &[&[u8]]) -> Option<Vec<u8>> {
    let chain = cert::chain(list, trust()).ok()?;
    chain.signatures.iter().all(|s| s.check().is_ok()).then_some(chain.key)
}

fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    [&[kind, 0, (body.len() >> 8) as u8, body.len() as u8], body].concat()
}

fn plain(kind: u8, body: &[u8]) -> Vec<u8> {
    [&[kind, 3, 3, (body.len() >> 8) as u8, body.len() as u8], body].concat()
}

fn sealed(cipher: &mut Cipher, kind: u8, body: &[u8]) -> Vec<u8> {
    // With some padding.
    let mut data = [body, &[kind, 0, 0]].concat();
    let len = data.len() + 16;
    let head = [23, 3, 3, (len >> 8) as u8, len as u8];
    cipher.seal(&head, &mut data);
    [&head[..], &data].concat()
}

/// How the server lies.
#[derive(Clone, Copy, PartialEq)]
enum Lie {
    None,
    Authority,
    Name,
    /// Has the certificate, but not the key in it.
    Signature,
    Finished,
    NoCertificate,
    /// No lie, but a chain and P-384.
    Chain,
    /// The same, and only the certificate of the server is forged.
    Leaf,
    /// As many empty certificates as fit.
    Flood,
}

struct Server {
    reading: Cipher,
    writing: Cipher,
}

/// Runs the handshake up to the first failure.
fn handshake(lie: Lie) -> Result<(Tls, Server), Failure> {
    let mut tls = Tls::new(trust(), &[1; 32], &[2; 32]).unwrap();
    let hello = core::mem::take(tls.output());
    let mut transcript = hello[5..].to_vec();
    // The key of the client is at the very end.
    let shared = crypto::agree(&crypto::secret(&[9; 32]).unwrap(), &hello[hello.len() - 65..]).unwrap();
    let share = [&[0, 23, 0, 65], &point(&[9; 32])[..]].concat();
    let extensions = [&[0, 43, 0, 2, 3, 4, 0, 51, 0, share.len() as u8], &share[..]].concat();
    let body = [&[3, 3], &[7; 32][..], &[0, 0x13, 1, 0, 0, extensions.len() as u8], &extensions].concat();
    let answer = message(2, &body);
    transcript.extend(&answer);
    let early = hmac(&[0; 32], &[&[0; 32]]);
    let secret = hmac(&expand(&early, "derived", &sha256(&[]), 32), &[&shared]);
    let hash = sha256(&[&transcript]);
    let client = expand(&secret, "c hs traffic", &hash, 32);
    let server = expand(&secret, "s hs traffic", &hash, 32);
    let mut cipher = Cipher::new(server);

    let mut flight = message(8, &[0, 0]);
    transcript.extend(&flight);
    if lie != Lie::NoCertificate {
        let authority = if lie == Lie::Authority { [5; 32] } else { AUTHORITY };
        let long = matches!(lie, Lie::Chain | Lie::Leaf);
        let list = match lie {
            Lie::Chain => long_chain(&[5; 32]),
            Lie::Leaf => long_chain(&[6; 32]),
            Lie::Flood => vec![Vec::new(); 3000],
            Lie::Name => vec![certificate(&authority, "*.example.com")],
            _ => vec![certificate(&authority, "*.cftunnel.com")],
        };
        let entry: Vec<u8> =
            list.iter().flat_map(|c| [&[0, (c.len() >> 8) as u8, c.len() as u8], &c[..], &[0, 0]].concat()).collect();
        let m = message(11, &[&[0, 0, (entry.len() >> 8) as u8, entry.len() as u8], &entry[..]].concat());
        transcript.extend(&m);
        flight.extend(m);
        let signed = [&[b' '; 64][..], b"TLS 1.3, server CertificateVerify\0", &sha256(&[&transcript])].concat();
        let s = if long {
            let signature: p384::ecdsa::Signature = server384().sign(&signed);
            signature.to_der().as_bytes().to_vec()
        } else {
            sign(if lie == Lie::Signature { &[6; 32] } else { &SERVER }, &signed)
        };
        let m = message(15, &[&[if long { 5 } else { 4 }, 3, 0, s.len() as u8], &s[..]].concat());
        transcript.extend(&m);
        flight.extend(m);
    }
    let mut finished = hmac(&expand(&server, "finished", &[], 32), &[&sha256(&[&transcript])]);
    finished[0] ^= u8::from(lie == Lie::Finished);
    let m = message(20, &finished);
    transcript.extend(&m);
    flight.extend(m);

    tls.receive(&plain(22, &answer))?;
    tls.receive(&plain(20, &[1]))?;
    // Cut at a place that has nothing to do with messages.
    let (a, b) = flight.split_at(flight.len() / 3);
    let records = [sealed(&mut cipher, 22, a), sealed(&mut cipher, 22, b)].concat();
    // And delivered in small segments.
    for part in records.chunks(77) {
        tls.receive(part)?;
        while tls.poll()?.is_some() {}
    }
    assert!(tls.is_open());
    let hash = sha256(&[&transcript]);
    let master = hmac(&expand(&secret, "derived", &sha256(&[]), 32), &[&[0; 32]]);
    let out = core::mem::take(tls.output());
    let mut proof = out[5..].to_vec();
    Cipher::new(client).open(&out[..5], &mut proof).unwrap();
    let expected = hmac(&expand(&client, "finished", &[], 32), &[&hash]);
    assert_eq!(proof, [&[20, 0, 0, 32], &expected[..], &[22]].concat());
    let reading = Cipher::new(expand(&master, "c ap traffic", &hash, 32));
    Ok((tls, Server { reading, writing: Cipher::new(expand(&master, "s ap traffic", &hash, 32)) }))
}

fn receive(tls: &mut Tls, record: &[u8]) -> Result<Vec<u8>, Failure> {
    tls.receive(record)?;
    let mut out = Vec::new();
    while let Some(data) = tls.poll()? {
        out.extend(data);
    }
    Ok(out)
}

#[test]
fn tls_talks_only_to_the_right_server() {
    assert!(handshake(Lie::None).is_ok());
    assert!(handshake(Lie::Chain).is_ok());
    for (lie, why) in [
        (Lie::Authority, "TlsCertificate"),
        (Lie::Name, "TlsCertificate"),
        (Lie::Signature, "TlsSignature"),
        (Lie::Finished, "TlsFinished"),
        (Lie::NoCertificate, "TlsMessage"),
        (Lie::Leaf, "TlsCertificate"),
        (Lie::Flood, "TlsCertificate"),
    ] {
        assert_eq!(handshake(lie).err().unwrap(), why);
    }
}

#[test]
fn full_records_share_tcp_reads_without_doubling_the_receive_buffer() {
    let (mut tls, mut server) = handshake(Lie::None).unwrap();
    let data = vec![19; 16384];
    let record = sealed(&mut server.writing, 23, &data);
    let next = sealed(&mut server.writing, 23, b"next");
    let stream = [record.clone(), next].concat();
    for piece in stream[..14128].chunks(3532) {
        tls.receive(piece).unwrap();
        assert!(tls.poll().unwrap().is_none());
    }
    tls.receive(&stream[14128..]).unwrap();
    let body = tls.poll().unwrap().unwrap();
    assert_eq!(body, data);
    assert_eq!(body.capacity(), stream.len());
    assert_eq!(tls.poll().unwrap().unwrap(), b"next");
}

#[test]
fn tls_data_key_updates_and_changed_records() {
    let (mut tls, mut server) = handshake(Lie::None).unwrap();
    assert_eq!(receive(&mut tls, &sealed(&mut server.writing, 23, b"hello")).unwrap(), b"hello");
    // A ticket, then new keys in both directions.
    assert_eq!(receive(&mut tls, &sealed(&mut server.writing, 22, &message(4, &[0; 20]))).unwrap(), b"");
    receive(&mut tls, &sealed(&mut server.writing, 22, &message(24, &[1]))).unwrap();
    server.writing = server.writing.next();
    assert_eq!(receive(&mut tls, &sealed(&mut server.writing, 23, b"again")).unwrap(), b"again");
    let out = core::mem::take(tls.output());
    let mut body = out[5..].to_vec();
    server.reading.open(&out[..5], &mut body).unwrap();
    assert_eq!(body, [24, 0, 0, 1, 0, 22]);
    server.reading = server.reading.next();
    tls.send(b"up");
    let out = core::mem::take(tls.output());
    let mut body = out[5..].to_vec();
    server.reading.open(&out[..5], &mut body).unwrap();
    assert_eq!(body, b"up\x17");

    // A repeated record, a changed one, and one without encryption.
    let good = sealed(&mut server.writing, 23, b"one");
    assert!(receive(&mut tls, &good).is_ok());
    assert!(receive(&mut tls, &good).is_err());
    for i in 0..good.len() {
        let (mut tls, mut server) = handshake(Lie::None).unwrap();
        let mut bad = sealed(&mut server.writing, 23, b"one");
        bad[i] ^= 1;
        let got = receive(&mut tls, &bad);
        // A longer length only waits for more.
        assert!(got.is_err() || got.unwrap().is_empty(), "byte {i}");
    }
    let (mut tls, _) = handshake(Lie::None).unwrap();
    assert!(receive(&mut tls, &plain(23, b"open")).is_err());
}

#[test]
fn certificates_that_are_cut_or_changed_are_refused() {
    let good = certificate(&AUTHORITY, "*.cftunnel.com");
    assert_eq!(checked(&[&good]).unwrap(), point(&SERVER));
    assert!(checked(&[&certificate(&AUTHORITY, "h2.cftunnel.com")]).is_some());
    for name in ["cftunnel.com", "*.com", "*.h2.cftunnel.com", "h2.cftunnel.com.evil.example", "*", ""] {
        assert!(checked(&[&certificate(&AUTHORITY, name)]).is_none(), "{name}");
    }
    for i in 0..good.len() {
        assert!(checked(&[&good[..i]]).is_none());
        let mut bad = good.clone();
        bad[i] ^= 1;
        assert!(checked(&[&bad]).is_none(), "byte {i}");
    }
    assert!(checked(&[]).is_none());
}

#[test]
fn only_an_authority_may_sign_for_others() {
    const MIDDLE: Key = [5; 32];
    const LOWER: Key = [6; 32];
    let name = names("h2.cftunnel.com");
    let root = ("Test Root", &AUTHORITY);
    let (middle, lower, server) = (("Middle", &MIDDLE), ("Lower", &LOWER), ("server", &SERVER));
    let leaf = issue(middle, server, &name);
    let with = |extensions: &[u8]| checked(&[&leaf, &issue(root, middle, extensions)]);
    assert_eq!(with(&may_sign(0)).unwrap(), point(&SERVER));
    assert!(with(&[may_sign(0), purpose(1)].concat()).is_some());

    // The owner of an ordinary certificate signs one for our name.
    let usage = extension(0x0f, true, &[3, 2, 1, 6]);
    let basic = |body: &[u8]| extension(0x13, true, &der(0x30, &[body]));
    for bad in [
        names("middle.example"),
        usage.clone(),
        [usage.clone(), basic(&[])].concat(),
        [usage.clone(), basic(&[1, 1, 0])].concat(),
        basic(&[1, 1, 0xff]),
        [extension(0x0f, true, &[3, 2, 7, 0x80]), basic(&[1, 1, 0xff])].concat(),
        // An authority for mail, one for some names only, and one with a rule we do not know.
        [may_sign(0), purpose(4)].concat(),
        [may_sign(0), extension(0x1e, false, &der(0x30, &[]))].concat(),
        [may_sign(0), extension(0x24, true, &der(0x30, &[]))].concat(),
    ] {
        assert!(with(&bad).is_none(), "{bad:x?}");
    }
    // A server certificate for something else than a server.
    assert!(checked(&[&issue(root, server, &[name.clone(), purpose(4)].concat())]).is_none());

    // Somebody else with the same name, a wrong order, and a missing certificate.
    let good = issue(root, middle, &may_sign(0));
    assert!(checked(&[&leaf, &issue(("Test Root", &LOWER), middle, &may_sign(0))]).is_none());
    assert!(checked(&[&issue(("Middle", &LOWER), server, &name), &good]).is_none());
    assert!(checked(&[&leaf, &issue(root, lower, &may_sign(0)), &good]).is_none());
    assert!(checked(&[&good, &leaf]).is_none());
    assert!(checked(&[&leaf]).is_none());

    // Two between, which the upper one has to allow.
    let leaf = issue(lower, server, &name);
    let below = issue(middle, lower, &may_sign(0));
    assert!(checked(&[&leaf, &below, &issue(root, middle, &may_sign(1))]).is_some());
    assert!(checked(&[&leaf, &below, &good]).is_none());

    // A chain that never ends costs nothing.
    let circle = issue(middle, middle, &may_sign(100));
    assert!(cert::chain(&[&[&issue(middle, server, &name)[..]][..], &[&circle[..]; 50]].concat(), trust()).is_err());
}

#[test]
fn knows_the_certificate_of_the_tunnel() {
    let chain = cert::chain(&[include_bytes!("testdata/cloudflare-leaf.der")], &crate::CLOUDFLARE).unwrap();
    assert!(chain.signatures.len() == 1 && chain.signatures[0].check().is_ok());
}

fn frame(kind: u8, flags: u8, stream: u32, body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32).to_be_bytes()[1..], &[kind, flags], &stream.to_be_bytes(), body].concat()
}

fn headers(list: &[(&str, &str)]) -> Vec<u8> {
    let mut block = Vec::new();
    list.iter().for_each(|(n, v)| hpack::encode(&mut block, n, v));
    block
}

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

fn greeted() -> Http2 {
    let mut h2 = Http2::new();
    h2.receive(&[PREFACE, &frame(4, 0, 0, &[])].concat()).unwrap();
    assert!(!h2.output().is_empty());
    h2
}

/// The frames in the output: kind, flags, stream and body.
fn frames(mut out: &[u8]) -> Vec<(u8, u8, u32, Vec<u8>)> {
    let mut list = Vec::new();
    while !out.is_empty() {
        let len = usize::from(out[1]) << 8 | usize::from(out[2]);
        list.push((out[3], out[4], u32::from(out[8]), out[9..9 + len].to_vec()));
        out = &out[9 + len..];
    }
    list
}

#[test]
fn http2_reads_requests_in_any_pieces() {
    let block = headers(&[(":method", "POST"), (":path", "/packet")]);
    let (a, b) = block.split_at(9);
    let padded = [&[2], &[0, 0, 0, 0, 1][..], a, &[0, 0]].concat();
    let all = [
        PREFACE.to_vec(),
        frame(4, 0, 0, &[]),
        frame(1, 8 | 32, 1, &padded),
        frame(9, 4, 1, b),
        frame(0, 0, 1, b"hel"),
        frame(0, 8 | 1, 1, b"\x01lo\0"),
    ]
    .concat();
    for size in [1, 7, 50, all.len()] {
        let mut h2 = Http2::new();
        let got: Vec<Request> = all.chunks(size).flat_map(|p| h2.receive(p).unwrap()).collect();
        assert_eq!(got.len(), 1);
        assert_eq!((&got[0].method[..], &got[0].path[..], &got[0].body[..]), ("POST", "/packet", &b"hello"[..]));
    }
}

#[test]
fn http2_shares_the_connection_and_respects_windows() {
    let mut h2 = greeted();
    // Room for 3000 bytes on every stream.
    h2.receive(&frame(4, 0, 0, &[0, 4, 0, 0, 11, 184])).unwrap();
    for id in [1, 3] {
        let get = headers(&[(":method", "GET"), (":path", "/")]);
        assert_eq!(h2.receive(&frame(1, 5, id, &get)).unwrap().len(), 1);
        h2.respond(id, &[(":status", "200")]);
        h2.send(id, vec![id as u8; 5000], true);
    }
    let run = |h2: &mut Http2| -> Vec<(u32, usize, u8)> {
        core::iter::from_fn(|| Some(h2.output()).filter(|o| !o.is_empty()))
            .flat_map(|o| frames(&o))
            .filter(|f| f.0 == 0)
            .map(|f| (f.2, f.3.len(), f.1))
            .collect()
    };
    assert_eq!(run(&mut h2), [(1, 2048, 0), (3, 2048, 0), (1, 952, 0), (3, 952, 0)]);
    h2.receive(&frame(8, 0, 3, &[0, 0, 100, 0])).unwrap();
    assert_eq!(run(&mut h2), [(3, 2000, 1)]);
    // The browser gave up.
    h2.receive(&frame(3, 0, 1, &[0; 4])).unwrap();
    h2.receive(&frame(8, 0, 1, &[0, 0, 100, 0])).unwrap();
    assert_eq!(run(&mut h2), []);
}

#[test]
fn http2_limits_and_garbage() {
    let post = headers(&[(":method", "POST"), (":path", "/packet")]);
    let mut h2 = greeted();
    h2.receive(&frame(1, 4, 1, &post)).unwrap();
    assert!(h2.receive(&frame(0, 0, 1, &[0; 1000])).unwrap().is_empty());
    let r = h2.receive(&frame(0, 0, 1, &[0; 5000])).unwrap();
    assert!(r[0].cut && r[0].body.len() == 1536);
    // The answer comes before the end of the request, and stops the rest of it.
    assert!(h2.receive(&frame(0, 0, 1, &[0; 5000])).unwrap().is_empty());
    h2.output();
    h2.respond(1, &[(":status", "413")]);
    h2.send(1, &b"no"[..], true);
    h2.output();
    assert_eq!(frames(&h2.output()).iter().map(|f| (f.0, f.2)).collect::<Vec<_>>(), [(0, 1), (3, 1)]);
    // Requests without an end give way to new ones. When all of them wait for us, a new one is
    // refused, but the connection goes on.
    for i in 1..40 {
        h2.receive(&frame(1, 4, 1 + 2 * i, &post)).unwrap();
    }
    let gone = |h2: &mut Http2| frames(&h2.output()).iter().filter(|f| f.0 == 3).map(|f| f.2).collect::<Vec<_>>();
    assert_eq!(gone(&mut h2), (1..32).map(|i| 1 + 2 * i).collect::<Vec<_>>());
    for i in 40..75 {
        h2.receive(&frame(1, 5, 1 + 2 * i, &post)).unwrap();
    }
    assert_eq!(gone(&mut h2), [65, 67, 69, 71, 73, 75, 77, 79, 145, 147, 149]);
    // A WebSocket has no end, so it gets its answer at once.
    let socket = headers(&[(":path", "/"), ("cf-cloudflared-proxy-connection-upgrade", "websocket")]);
    assert_eq!(greeted().receive(&frame(1, 4, 1, &socket)).unwrap().len(), 1);
    // An old number, a header inside of another one, a frame that is too long.
    assert!(greeted().receive(&frame(1, 4, 2, &post)).is_err());
    assert!(greeted().receive(&[frame(1, 0, 1, &post), frame(6, 0, 0, &[0; 8])].concat()).is_err());
    assert!(greeted().receive(&[0, 0x40, 1, 0, 0, 0, 0, 0, 1]).is_err());
    assert!(Http2::new().receive(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n").is_err());
    let mut random = 1u32;
    for _ in 0..20_000 {
        let mut next = || {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (random >> 16) as u8
        };
        let mut h2 = greeted();
        for _ in 0..4 {
            let body: Vec<u8> = (0..next() % 30).map(|_| next()).collect();
            if h2.receive(&frame(next() % 10, next(), (next() % 4).into(), &body)).is_err() {
                break;
            }
        }
    }
}

#[test]
fn http2_keeps_little_of_what_strangers_send() {
    let long = "x".repeat(5000);
    let upgrade = "cf-cloudflared-proxy-connection-upgrade";
    let list = [(":method", &long[..]), (":path", &long), ("if-none-match", &long), (upgrade, &long)];
    let r = greeted().receive(&frame(1, 5, 1, &headers(&list[..3]))).unwrap().remove(0);
    assert_eq!((&r.method[..], &r.path[..], &r.known[..]), ("", "", ""));
    // Still no request from the internet.
    assert_eq!(greeted().receive(&frame(1, 5, 1, &headers(&list[3..]))).unwrap()[0].upgrade.as_deref(), Some(""));
    // Started and given up, many times in one piece.
    let get = headers(&[(":method", "GET"), (":path", "/")]);
    let burst: Vec<u8> =
        (0..500).flat_map(|i| [frame(1, 5, 1 + 2 * i, &get), frame(3, 0, 1 + 2 * i, &[0; 4])]).flatten().collect();
    assert!(greeted().receive(&burst).unwrap().is_empty());
}

#[test]
fn http2_one_visitor_does_not_end_the_connection() {
    let gone = |h2: &mut Http2| frames(&h2.output()).iter().filter(|f| f.0 == 3).map(|f| f.2).collect::<Vec<_>>();
    let get = headers(&[(":method", "GET"), (":path", "/")]);
    // Headers that are much too long, in as many frames as they need.
    let long = "x".repeat(15_000);
    let many = headers(&[(":path", "/"), ("a", &long), ("b", &long), ("c", &long), ("d", &long), ("e", &long)]);
    let huge = [&headers(&[(":path", "/")])[..], &[0, 1, b'a', 127, 0xa1, 0x8c, 0x06], &[b'x'; 100_000]].concat();
    for block in [many, huge] {
        let mut h2 = greeted();
        let last = block.chunks(16_000).count() - 1;
        for (i, part) in block.chunks(16_000).enumerate() {
            let (kind, flags) = (if i == 0 { 1 } else { 9 }, 1 | if i == last { 4 } else { 0 });
            assert!(h2.receive(&frame(kind, flags, 1, part)).unwrap().is_empty());
        }
        assert_eq!(gone(&mut h2), [1]);
        assert_eq!(h2.receive(&frame(1, 5, 3, &get)).unwrap()[0].path, "/");
        // What came after the end of the first one, when it was on the way already.
        assert!(h2.receive(&frame(1, 5, 1, &get)).unwrap().is_empty());
    }
    // Headers that end in the middle.
    assert!(greeted().receive(&frame(1, 5, 1, &get[..get.len() - 1])).is_err());

    // Visitors who never take their answers give way.
    let mut h2 = greeted();
    h2.receive(&frame(4, 0, 0, &[0, 4, 0, 0, 0, 10])).unwrap();
    let control = headers(&[("cf-cloudflared-proxy-connection-upgrade", crate::CONTROL)]);
    assert_eq!(h2.receive(&frame(1, 4, 1, &control)).unwrap().len(), 1);
    h2.send(1, vec![0; 100], false);
    for i in 1..32 {
        assert_eq!(h2.receive(&frame(1, 5, 1 + 2 * i, &get)).unwrap().len(), 1);
        h2.send(1 + 2 * i, vec![0; 100], true);
    }
    while !h2.output().is_empty() {}
    for i in 32..40 {
        assert_eq!(h2.receive(&frame(1, 5, 1 + 2 * i, &get)).unwrap().len(), 1);
    }
    assert_eq!(gone(&mut h2), (1..9).map(|i| 1 + 2 * i).collect::<Vec<_>>());

    // Only the first control stream collects data.
    assert_eq!(h2.receive(&frame(1, 4, 101, &control)).unwrap().len(), 1);
    h2.receive(&[frame(0, 0, 1, b"one"), frame(0, 0, 101, b"two")].concat()).unwrap();
    assert_eq!((h2.take(1), h2.take(101)), (b"one".to_vec(), Vec::new()));
}

fn answer(words: &[[u8; 8]]) -> Vec<u8> {
    [&[0; 4], &(words.len() as u32).to_le_bytes()[..], words.as_flattened()].concat()
}

/// Return of question 1 with results, down to the union in `ConnectionResponse`.
fn response(which: u8, rest: &[[u8; 8]]) -> Vec<u8> {
    let mut words = vec![
        [0, 0, 0, 0, 1, 0, 1, 0],
        [3, 0, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 2, 0, 1, 0],
        [1, 0, 0, 0, 0, 0, 0, 0],
        [0; 8],
        [0, 0, 0, 0, 0, 0, 2, 0],
        [4, 0, 0, 0, 0, 0, 1, 0],
        [0; 8],
        [0, 0, 0, 0, 1, 0, 1, 0],
        [which, 0, 0, 0, 0, 0, 0, 0],
    ];
    words.extend(rest);
    answer(&words)
}

const REFUSED: [[u8; 8]; 5] = [[0, 0, 0, 0, 2, 0, 1, 0], [0; 8], [0; 8], [1, 0, 0, 0, 0x2a, 0, 0, 0], *b"nope\0\0\0\0"];

#[test]
fn registration_answers() {
    let refused = response(0, &REFUSED);
    let accepted = response(1, &[[0; 8]]);
    assert_eq!(rpc::receive(&mut refused.clone()).unwrap_err(), "nope");
    for cut in 0..accepted.len() {
        let mut input = accepted[..cut].to_vec();
        assert_eq!(rpc::receive(&mut input), Ok(false));
        input.extend(&accepted[cut..]);
        assert_eq!(rpc::receive(&mut input), Ok(true));
        assert!(input.is_empty());
    }
    // A long reason is cut, also in the middle of a letter.
    let text: Vec<[u8; 8]> = vec![*b"a\xc5\xbc\xc5\xbca\xc5\xbc"; 100];
    let mut long = REFUSED[..3].to_vec();
    long.push([1, 0, 0, 0, 0x02, 0x19, 0, 0]);
    long.extend(text);
    let reason = rpc::receive(&mut response(0, &long)).unwrap_err();
    assert!(reason.len() > 190 && reason.len() <= 200 && reason.starts_with("ażża"), "{reason}");
    // Many segments together are not longer than one.
    let mut segments: Vec<u8> = 15u32.to_le_bytes().to_vec();
    (0..16).for_each(|_| segments.extend(2048u32.to_le_bytes()));
    assert!(rpc::receive(&mut segments).is_err());
    // Pointers may lead anywhere.
    for good in [&refused, &accepted] {
        for i in 0..good.len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[i] ^= 1 << bit;
                let _ = rpc::receive(&mut bad);
            }
        }
    }
}

/// Plays the network and Cloudflare for a whole [`Client`].
#[derive(Default)]
pub(super) struct Net {
    open: bool,
    opened: usize,
    arrived: Vec<u8>,
    /// Written, but not taken by the other side.
    stuck: usize,
}

pub(super) fn download_session() -> (Tls, Net) {
    let (tls, mut server) = handshake(Lie::None).unwrap();
    let mut record = |data: &[u8]| sealed(&mut server.writing, 23, data);
    let arrived =
        [record(b"HTTP/1.1 200 OK\r\nContent-Length: 128\r\n"), record(&[b"\r\n".as_slice(), &[1; 128]].concat())]
            .concat();
    (tls, Net { open: true, arrived, ..Default::default() })
}

impl Carrier for Net {
    fn open(&mut self, host: &str, port: u16, _: Key) {
        assert!(host.ends_with(".argotunnel.com") && port == 7844);
        (self.open, self.opened) = (true, self.opened + 1);
    }
    fn wire(&mut self) -> Wire {
        if self.open { Wire::Open } else { Wire::Closed }
    }
    fn read(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.arrived)
    }
    fn waiting(&mut self) -> usize {
        self.stuck
    }
    fn write(&mut self, data: Vec<u8>) {
        assert!(!data.windows(4).any(|w| w == [0xab; 4]), "the secret of the tunnel left without encryption");
    }
    fn close(&mut self) {
        self.open = false;
    }
}

#[test]
fn data_waits_in_tcp_until_there_is_time_for_it() {
    let (tls, mut server) = handshake(Lie::None).unwrap();
    let mut session = Session {
        tls,
        h2: Http2::new(),
        control: None,
        answer: Vec::new(),
        registered: true,
        started: 0,
        heard: 0,
        asked: false,
    };
    let credentials = Credentials { account: "a", secret: &[0xab; 32], id: &[1; 16] };
    let mut record = |data: &[u8]| sealed(&mut server.writing, 23, data);
    let mut net = Net { open: true, arrived: record(PREFACE), ..Default::default() };
    (0..9).for_each(|_| net.arrived.extend(record(&frame(6, 0, 0, &[0; 8]))));
    let next = record(&frame(6, 0, 0, &[0; 8]));
    for _ in 0..10 {
        session.poll(1, credentials, &mut net).unwrap();
        net.arrived.clone_from(&next);
    }
    assert!(!net.arrived.is_empty());
    session.poll(1, credentials, &mut net).unwrap();
    assert!(net.arrived.is_empty());

    // Questions from somebody who takes no answers.
    net.stuck = QUEUE;
    for _ in 0..100 {
        net.arrived = record(&frame(6, 0, 0, &[0; 8]).repeat(200));
        session.poll(1, credentials, &mut net).unwrap();
        if session.h2.waiting() >= QUEUE {
            break;
        }
    }
    let most = session.h2.waiting();
    net.arrived = record(&frame(6, 0, 0, &[0; 8]));
    session.poll(1, credentials, &mut net).unwrap();
    assert!(session.h2.waiting() == most && most < 2 * QUEUE && !net.arrived.is_empty());
    net.stuck = 0;
    session.poll(1, credentials, &mut net).unwrap();
    session.poll(1, credentials, &mut net).unwrap();
    assert!(session.h2.waiting() == 0 && net.arrived.is_empty());
}

#[test]
fn client_tries_again_later_and_later() {
    let credentials = Credentials { account: "a", secret: &[0xab; 32], id: &[1; 16] };
    let (mut client, mut net) = (Client::default(), Net::default());
    let mut attempts = Vec::new();
    for now in 0..200_000 {
        let before = net.opened;
        client.poll(now, credentials, &mut || [1; 32], &mut net);
        if net.opened > before {
            attempts.push(now / 1000);
        }
        // Someone else answers, or nobody.
        if attempts.len() < 5 {
            net.arrived = b"HTTP/1.1 400 Bad Request\r\n".to_vec();
        }
    }
    assert_eq!(attempts, [0, 2, 6, 14, 30, 62, 137]);
    assert_eq!((client.state(), &client.failure[..]), (TunnelState::Connecting, "Timeout"));
    client.stop(&mut net);
    assert!(client.state() == TunnelState::Off && !net.open);
}
