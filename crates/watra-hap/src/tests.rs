//! A phone that does everything right, and several that try to get in without being allowed.

use super::*;
use alloc::string::ToString;
use ed25519_dalek::{Signer, SigningKey};
use watra_proto::crypto::{ct_eq, dh, public_key};

const CODE: &str = "482-19-375";
/// The numbers of the switch in the list that Apple Home gets.
const ON: &str = "\"aid\":1,\"iid\":11";

#[derive(Default)]
struct Lamp {
    randoms: u8,
    on: bool,
    writes: u32,
    blinks: u32,
    pairings: Vec<Pairing>,
    /// Neither the relay nor the flash works.
    worn: bool,
}

impl Device for Lamp {
    fn random(&mut self) -> Key {
        self.randoms += 1;
        [self.randoms; 32]
    }
    fn name(&self) -> String {
        "Brama \"1\"".into()
    }
    fn model(&self) -> &str {
        "Test"
    }
    fn firmware(&self) -> &str {
        "0.1.0"
    }
    fn is_on(&mut self) -> bool {
        self.on
    }
    fn switch(&mut self, on: bool) -> bool {
        self.on = on;
        self.writes += 1;
        !self.worn
    }
    fn identify(&mut self) {
        self.blinks += 1;
    }
    fn pairings(&self) -> &[Pairing] {
        &self.pairings
    }
    fn save(&mut self, pairings: Vec<Pairing>) -> bool {
        if !self.worn {
            self.pairings = pairings;
        }
        !self.worn
    }
}

struct Phone {
    id: &'static str,
    key: SigningKey,
}

impl Phone {
    fn new(id: &'static str, n: u8) -> Self {
        Self { id, key: SigningKey::from_bytes(&[n; 32]) }
    }

    fn pairing(&self, admin: bool) -> Pairing {
        Pairing { id: self.id.into(), key: self.key.verifying_key().to_bytes(), admin }
    }

    fn sign(&self, message: &[&[u8]]) -> [u8; 64] {
        self.key.sign(&message.concat()).to_bytes()
    }
}

struct World {
    s: Server,
    lamp: Lamp,
    now: u64,
}

fn world() -> World {
    World { s: Server::new(CODE, &[9; 32]), lamp: Lamp::default(), now: 0 }
}

/// With a phone that is paired and connected.
fn paired() -> (World, Channel) {
    let (mut w, phone) = (world(), Phone::new("owner", 40));
    w.lamp.pairings = vec![phone.pairing(true)];
    let channel = w.connect(1, &phone).unwrap();
    (w, channel)
}

fn post(path: &str, body: &[u8]) -> Vec<u8> {
    [format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
}

fn put(path: &str, body: &str) -> Vec<u8> {
    format!("PUT {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

fn body(answer: &[u8]) -> &[u8] {
    &answer[answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..]
}

impl World {
    /// What comes back at once, or after the computations. None when the connection ends.
    fn plain(&mut self, id: u32, request: &[u8]) -> Option<Vec<u8>> {
        self.s.receive(id, request);
        for _ in 0..2_000 {
            self.s.poll(self.now, &mut self.lamp);
            let out = self.s.output(id)?;
            if !out.is_empty() {
                return Some(out);
            }
        }
        panic!("no answer")
    }

    fn tlv(&mut self, id: u32, path: &str, items: &[(u8, &[u8])]) -> Tlv {
        Tlv::parse(body(&self.plain(id, &post(path, &tlv::encode(items))).unwrap())).unwrap()
    }

    fn error(&mut self, id: u32, path: &str, items: &[(u8, &[u8])]) -> u8 {
        self.tlv(id, path, items).byte(tlv::ERROR).unwrap()
    }

    /// Everything up to the proof. Returns the answer to it, and what the phone knows then.
    fn prove(&mut self, id: u32, code: &str) -> (Tlv, crypto::Hash) {
        let hello = self.tlv(id, "/pair-setup", &[(tlv::STATE, &[1]), (tlv::METHOD, &[0])]);
        assert_eq!(hello.byte(tlv::STATE), Ok(2));
        let salt = hello.array(tlv::SALT).unwrap();
        let device = srp::number(hello.get(tlv::PUBLIC_KEY).unwrap()).unwrap();
        let run = |mut p: srp::Power| core::iter::repeat_with(|| p.step()).flatten().next().unwrap();
        let (secret, x) = ([3; 32], srp::exponent(code, &salt));
        let phone = run(srp::power_of_generator(&secret));
        let u = srp::scramble(&phone, &device);
        // B - k * g^x, and then to the power of a + u * x.
        let base = device - srp::public(&run(srp::power_of_generator(&x)), &Default::default());
        let shared = run(srp::Power::new(base, &secret)) * run(srp::Power::new(run(srp::Power::new(base, &u)), &x));
        let agreed = srp::Agreed::new(&salt, phone, &device, &shared);
        let proof = agreed.expected;
        let items = [(tlv::STATE, &[3][..]), (tlv::PUBLIC_KEY, &srp::bytes(&phone)), (tlv::PROOF, &proof)];
        let answer = self.tlv(id, "/pair-setup", &items);
        if let Ok(theirs) = answer.get(tlv::PROOF) {
            assert!(ct_eq(theirs, &agreed.prove(&proof).unwrap()));
        }
        (answer, agreed.key)
    }

    /// The last part of the pairing. `signer` should be the phone itself.
    fn introduce(&mut self, id: u32, key: &crypto::Hash, phone: &Phone, signer: &Phone) -> Tlv {
        let x = crypto::derive(key, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info");
        let public = phone.pairing(true).key;
        let signature = signer.sign(&[&x, phone.id.as_bytes(), &public]);
        let inner = [(tlv::IDENTIFIER, phone.id.as_bytes()), (tlv::PUBLIC_KEY, &public), (tlv::SIGNATURE, &signature)];
        let key = crypto::derive(key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
        let sealed = crypto::seal(&key, b"PS-Msg05", tlv::encode(&inner));
        self.tlv(id, "/pair-setup", &[(tlv::STATE, &[5]), (tlv::ENCRYPTED, &sealed)])
    }

    /// Opens a connection and proves who the phone is.
    fn connect(&mut self, id: u32, phone: &Phone) -> Result<Channel, u8> {
        assert!(self.s.open(id, self.now));
        self.now += VERIFY_MS;
        let secret = [50 + id as u8; 32];
        let ours = public_key(&secret);
        let answer = self.tlv(id, "/pair-verify", &[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, &ours)]);
        let device: Key = answer.array(tlv::PUBLIC_KEY).unwrap();
        let shared = dh(&secret, &device).unwrap();
        let key = crypto::derive(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
        let inner = Tlv::parse(&crypto::open(&key, b"PV-Msg02", answer.get(tlv::ENCRYPTED).unwrap()).unwrap()).unwrap();
        let name = inner.get(tlv::IDENTIFIER).unwrap();
        assert_eq!(name, self.s.id().as_bytes());
        let signature = inner.array(tlv::SIGNATURE).unwrap();
        crypto::verify(&self.s.identity.public(), &[&device, name, &ours], &signature).unwrap();

        let signature = phone.sign(&[&ours, phone.id.as_bytes(), &device]);
        let inner = tlv::encode(&[(tlv::IDENTIFIER, phone.id.as_bytes()), (tlv::SIGNATURE, &signature)]);
        let sealed = crypto::seal(&key, b"PV-Msg03", inner);
        let answer = self.tlv(id, "/pair-verify", &[(tlv::STATE, &[3]), (tlv::ENCRYPTED, &sealed)]);
        answer.byte(tlv::ERROR).map_or(Ok(Channel::other_side(&shared)), Err)
    }

    fn open(&mut self, channel: &mut Channel, mut data: Vec<u8>) -> Vec<u8> {
        let mut all = Vec::new();
        while let Some(piece) = channel.open(&mut data).unwrap() {
            all.extend(piece);
        }
        assert!(data.is_empty());
        all
    }

    fn ask(&mut self, id: u32, channel: &mut Channel, request: &[u8]) -> String {
        let answer = self.plain(id, &channel.seal(request)).unwrap();
        String::from_utf8_lossy(&self.open(channel, answer)).into_owned()
    }

    fn switch(&mut self, id: u32, channel: &mut Channel, value: &str) -> String {
        assert!(self.ask(id, channel, &prepare()).ends_with("{\"status\":0}"));
        self.ask(id, channel, &switch(value))
    }

    fn manage(&mut self, id: u32, channel: &mut Channel, items: &[(u8, &[u8])]) -> Tlv {
        let answer = self.plain(id, &channel.seal(&post("/pairings", &tlv::encode(items)))).unwrap();
        Tlv::parse(body(&self.open(channel, answer))).unwrap()
    }
}

fn prepare() -> Vec<u8> {
    put("/prepare", "{\"ttl\":1000,\"pid\":77}")
}

/// Works only right after `prepare`.
fn switch(value: &str) -> Vec<u8> {
    put("/characteristics", &format!("{{\"characteristics\":[{{{ON},\"value\":{value}}}],\"pid\":77}}"))
}

#[test]
fn srp_agrees_with_another_implementation() {
    // From a few lines of Python with its own long numbers.
    let run = |mut p: srp::Power| core::iter::repeat_with(|| p.step()).flatten().next().unwrap();
    let (salt, a, b) = ([1; 16], [3; 32], [2; 32]);
    let verifier = run(srp::power_of_generator(&srp::exponent(CODE, &salt)));
    let device = srp::public(&verifier, &run(srp::power_of_generator(&b)));
    let phone = run(srp::power_of_generator(&a));
    let mixed = run(srp::Power::new(verifier, &srp::scramble(&phone, &device)));
    let agreed = srp::Agreed::new(&salt, phone, &device, &run(srp::Power::new(phone * mixed, &b)));
    assert_eq!(srp::bytes(&device)[..8], [0x93, 0xff, 0x88, 0xec, 0xeb, 0x95, 0xf1, 0x4d]);
    assert_eq!(agreed.key[..8], [0x4c, 0x84, 0xfb, 0x30, 0x04, 0xa8, 0x4f, 0xb4]);
    assert_eq!(agreed.expected[..8], [0xbb, 0x70, 0x69, 0xb6, 0x5a, 0x0f, 0x8c, 0xfe]);
    assert_eq!(agreed.prove(&agreed.expected).unwrap()[..8], [0xc6, 0xed, 0x16, 0x43, 0x27, 0x99, 0x9d, 0xc8]);
}

#[test]
fn a_phone_pairs_with_the_code_and_only_once() {
    let (mut w, phone) = (world(), Phone::new("owner", 40));
    assert!(w.s.text(&w.lamp).contains(&"sf=1".to_string()));
    w.s.open(1, 0);
    w.s.open(2, 0);
    let (answer, key) = w.prove(1, CODE);
    assert_eq!((answer.byte(tlv::STATE), answer.byte(tlv::ERROR)), (Ok(4), Err(Rejected)));
    // Meanwhile nobody else can.
    assert_eq!(w.error(2, "/pair-setup", &[(tlv::STATE, &[1])]), Error::Busy as u8);
    let last = w.introduce(1, &key, &phone, &phone);
    let key = crypto::derive(&key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
    let inner = Tlv::parse(&crypto::open(&key, b"PS-Msg06", last.get(tlv::ENCRYPTED).unwrap()).unwrap()).unwrap();
    assert_eq!(inner.get(tlv::IDENTIFIER).unwrap(), w.s.id().as_bytes());
    assert_eq!(w.lamp.pairings, [phone.pairing(true)]);
    assert!(w.s.text(&w.lamp).contains(&"sf=0".to_string()));

    // Neither now nor when the owner is gone, because the code was for one phone.
    let owner = core::mem::take(&mut w.lamp.pairings);
    assert_eq!(w.error(2, "/pair-setup", &[(tlv::STATE, &[1])]), Error::Unavailable as u8);
    w.lamp.pairings = owner;
    assert_eq!(w.error(2, "/pair-setup", &[(tlv::STATE, &[1])]), Error::Unavailable as u8);
    let mut channel = w.connect(3, &phone).unwrap();
    assert!(w.switch(3, &mut channel, "true").starts_with("HTTP/1.1 204"));
    assert!(w.lamp.on);
}

#[test]
fn a_wrong_code_counts_and_ends_at_the_limit() {
    let mut w = world();
    w.s.open(1, 0);
    w.s.failures = TRIES - 1;
    let (answer, key) = w.prove(1, "482-19-376");
    assert_eq!(answer.byte(tlv::ERROR), Ok(Error::Authentication as u8));
    assert_eq!(answer.get(tlv::PROOF), Err(Rejected), "nothing to try codes on later");
    // Going on as if nothing had happened does not help either.
    let phone = Phone::new("thief", 41);
    assert_eq!(w.introduce(1, &key, &phone, &phone).byte(tlv::ERROR), Ok(Error::Authentication as u8));
    assert_eq!(w.error(1, "/pair-setup", &[(tlv::STATE, &[1])]), Error::MaxTries as u8);
    assert!(w.lamp.pairings.is_empty());
}

#[test]
fn numbers_that_need_no_code_are_refused() {
    let mut w = world();
    let prime = {
        // One more than the largest number there is.
        let mut p = srp::bytes(&(srp::Number::default() - srp::number(&[1]).unwrap()));
        p[srp::SIZE - 1] += 1;
        p
    };
    for bad in [&[0; srp::SIZE][..], &prime, &[0xff; srp::SIZE], &[], &[1; srp::SIZE + 1]] {
        assert!(srp::number(bad).is_err());
    }
    // The way of the message, too: here the phone knows that the result is zero.
    w.s.open(1, 0);
    w.tlv(1, "/pair-setup", &[(tlv::STATE, &[1])]);
    let items = [(tlv::STATE, &[3][..]), (tlv::PUBLIC_KEY, &prime), (tlv::PROOF, &[0; 64])];
    assert_eq!(w.error(1, "/pair-setup", &items), Error::Authentication as u8);
    assert_eq!(w.error(1, "/pair-setup", &items), Error::Authentication as u8, "without a new start");
}

#[test]
fn a_pairing_needs_the_key_that_it_names_and_a_place_to_keep_it() {
    let (mut w, phone) = (world(), Phone::new("owner", 40));
    w.s.open(1, 0);
    let (_, key) = w.prove(1, CODE);
    let answer = w.introduce(1, &key, &phone, &Phone::new("thief", 41));
    assert_eq!(answer.byte(tlv::ERROR), Ok(Error::Authentication as u8));
    assert!(w.lamp.pairings.is_empty() && w.s.setup.is_none());
    w.lamp.worn = true;
    let (_, key) = w.prove(1, CODE);
    assert_eq!(w.introduce(1, &key, &phone, &phone).byte(tlv::ERROR), Ok(Error::Unknown as u8));
}

#[test]
fn an_abandoned_pairing_makes_room() {
    let mut w = world();
    w.s.open(1, 0);
    w.s.open(2, 0);
    w.tlv(1, "/pair-setup", &[(tlv::STATE, &[1])]);
    assert_eq!(w.error(2, "/pair-setup", &[(tlv::STATE, &[1])]), Error::Busy as u8);
    w.now = SETUP_MS;
    w.s.poll(w.now, &mut w.lamp);
    assert!(w.s.output(1).is_none());
    w.s.open(3, w.now);
    w.tlv(3, "/pair-setup", &[(tlv::STATE, &[1])]).get(tlv::SALT).unwrap();
    w.s.close(3);
    w.s.open(4, w.now);
    w.tlv(4, "/pair-setup", &[(tlv::STATE, &[1])]).get(tlv::SALT).unwrap();
}

#[test]
fn only_a_known_phone_with_its_key_gets_in() {
    let (mut w, _) = paired();
    let refused = Err(Error::Authentication as u8);
    assert_eq!(w.connect(2, &Phone::new("stranger", 41)).map(|_| ()), refused);
    assert_eq!(w.connect(3, &Phone::new("owner", 41)).map(|_| ()), refused, "the name alone is worth nothing");
    // A key that gives everybody the same secret.
    w.s.open(4, 0);
    w.now += VERIFY_MS;
    let items = [(tlv::STATE, &[1][..]), (tlv::PUBLIC_KEY, &[0; 32])];
    assert_eq!(w.error(4, "/pair-verify", &items), Error::Authentication as u8);
    // The end without the beginning.
    let end = tlv::encode(&[(tlv::STATE, &[3]), (tlv::ENCRYPTED, &[0; 40])]);
    assert!(w.plain(4, &post("/pair-verify", &end)).unwrap().starts_with(b"HTTP/1.1 400"));
}

#[test]
fn without_a_proof_nothing_can_be_read_or_switched() {
    let (mut w, _) = paired();
    w.s.open(2, 0);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\n\r\n").into_bytes();
    let requests = [
        get("/accessories"),
        get("/characteristics?id=1.11"),
        switch("true"),
        put("/prepare", "{\"pid\":1,\"ttl\":1}"),
        post("/pairings", &tlv::encode(&[(tlv::STATE, &[1]), (tlv::METHOD, &[5])])),
    ];
    for r in requests {
        let answer = w.plain(2, &r).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 470") && body(&answer).is_empty());
    }
    assert!(w.plain(2, &post("/identify", &[])).unwrap().starts_with(b"HTTP/1.1 400"));
    assert_eq!((w.lamp.writes, w.lamp.blinks), (0, 0));
    let mut free = world();
    free.s.open(1, 0);
    assert!(free.plain(1, &post("/identify", &[])).unwrap().starts_with(b"HTTP/1.1 204"));
    assert_eq!(free.lamp.blinks, 1);
}

#[test]
fn a_recorded_or_changed_message_ends_the_connection() {
    for change in [false, true] {
        let (mut w, mut c) = paired();
        w.ask(1, &mut c, &prepare());
        let mut sent = c.seal(&switch("true"));
        if change {
            sent[10] ^= 1;
        } else {
            w.plain(1, &sent).unwrap();
        }
        let before = w.lamp.writes;
        assert_eq!(w.plain(1, &sent), None);
        assert_eq!(w.lamp.writes, before);
    }
    // Nor does it work on another connection of the same phone, or in clear text.
    let (mut w, mut c) = paired();
    let sent = c.seal(&switch("true"));
    w.connect(2, &Phone::new("owner", 40)).unwrap();
    assert_eq!(w.plain(2, &sent), None);
    assert_eq!(w.plain(1, &switch("true")), None);
    assert_eq!(w.lamp.writes, 0);
}

#[test]
fn apple_home_reads_switches_and_hears_about_changes() {
    let (mut w, mut c) = paired();
    let all = w.ask(1, &mut c, b"GET /accessories HTTP/1.1\r\n\r\n");
    let list = Json::parse(all.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let services = list.get("accessories").list()[0].get("services").list().to_vec();
    assert_eq!(services.iter().map(|s| s.get("type").str().unwrap()).collect::<Vec<_>>(), ["3E", "A2", "49"]);
    assert_eq!(services[0].get("characteristics").list()[3].get("value").str(), Some("Brama \"1\""));
    let text = w.ask(1, &mut c, b"GET /characteristics?id=1.11&ev=1&perms=1 HTTP/1.1\r\n\r\n");
    assert!(
        text.ends_with(&format!("{{{ON},\"value\":false,\"perms\":[\"pr\",\"pw\",\"ev\",\"tw\"],\"ev\":false}}]}}"))
    );

    // Another phone listens.
    let mut other = w.connect(2, &Phone::new("owner", 40)).unwrap();
    let events = put("/characteristics", &format!("{{\"characteristics\":[{{{ON},\"ev\":true}}]}}"));
    for (id, c) in [(1, &mut c), (2, &mut other)] {
        assert!(w.ask(id, c, &events).starts_with("HTTP/1.1 204 No Content\r\n\r\n"));
    }
    assert!(w.switch(1, &mut c, "1").starts_with("HTTP/1.1 204"));
    assert!(w.lamp.on);
    let news = w.s.output(2).unwrap();
    let news = String::from_utf8(w.open(&mut other, news)).unwrap();
    assert!(news.starts_with("EVENT/1.0 200 OK") && news.ends_with(&format!("[{{{ON},\"value\":true}}]}}")));
    assert!(w.s.output(1).unwrap().is_empty(), "who switched knows it");
    // The end of a pulse is news for both.
    w.lamp.on = false;
    w.s.poll(0, &mut w.lamp);
    assert!(!w.s.output(1).unwrap().is_empty() && !w.s.output(2).unwrap().is_empty());
}

#[test]
fn errors_name_the_part_that_failed() {
    let (mut w, mut c) = paired();
    let two =
        format!("{{\"characteristics\":[{{{ON},\"value\":true}},{{\"aid\":1,\"iid\":5,\"value\":\"x\"}}],\"pid\":77}}");
    w.ask(1, &mut c, &prepare());
    let answer = w.ask(1, &mut c, &put("/characteristics", &two));
    assert!(answer.starts_with("HTTP/1.1 207"));
    assert!(answer.contains(&format!("{ON},\"status\":0")) && answer.contains("\"iid\":5,\"status\":-70410"));
    assert!(w.switch(1, &mut c, "2").contains("-70410"));
    let answer = w.ask(1, &mut c, b"GET /characteristics?id=1.11,1.2,1.99,2.11 HTTP/1.1\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 207") && answer.contains("-70405"));
    assert_eq!(answer.matches("-70409").count(), 2);
    assert!(w.ask(1, &mut c, b"GET /characteristics?id=x HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
    w.lamp.worn = true;
    assert!(w.switch(1, &mut c, "true").contains("-70402"));
}

#[test]
fn a_write_counts_once_and_only_right_after_its_announcement() {
    let (mut w, mut c) = paired();
    let bare = put("/characteristics", &format!("{{\"characteristics\":[{{{ON},\"value\":true}}]}}"));
    for write in [&bare, &switch("true")] {
        assert!(w.ask(1, &mut c, write).contains("-70410"), "never announced");
    }
    w.ask(1, &mut c, &prepare());
    assert!(w.ask(1, &mut c, &bare).contains("-70410"), "another write than the announced one");
    // The phone decides how long it waits, but never longer than any other phone may.
    for (ttl, most) in [("1000", 1000), ("4294967295", u64::from(PRESS_MS))] {
        let prepare = put("/prepare", &format!("{{\"ttl\":{ttl},\"pid\":77}}"));
        let before = w.lamp.writes;
        w.ask(1, &mut c, &prepare);
        w.now += most + 1;
        assert!(w.ask(1, &mut c, &switch("true")).contains("-70410"));
        assert_eq!(w.lamp.writes, before);
        w.ask(1, &mut c, &prepare);
        w.now += most;
        assert!(w.ask(1, &mut c, &switch("true")).starts_with("HTTP/1.1 204"));
        assert!(w.ask(1, &mut c, &switch("true")).contains("-70410"), "only once");
        assert_eq!(w.lamp.writes, before + 1);
    }
}

#[test]
fn the_owner_lets_people_in_and_out() {
    let (mut w, mut c) = paired();
    let guest = Phone::new("guest", 41);
    let key = guest.pairing(false).key;
    let named = |method: u8| [(tlv::STATE, vec![1]), (tlv::METHOD, vec![method]), (tlv::IDENTIFIER, b"guest".to_vec())];
    let [state, add, name] = named(3);
    let items = [state, add, name, (tlv::PUBLIC_KEY, key.to_vec()), (tlv::PERMISSIONS, vec![0])];
    let add: Vec<(u8, &[u8])> = items.iter().map(|(k, v)| (*k, &v[..])).collect();
    assert_eq!(w.manage(1, &mut c, &add).byte(tlv::ERROR), Err(Rejected));
    let mut g = w.connect(2, &guest).unwrap();
    w.switch(2, &mut g, "true");
    assert!(w.lamp.on);

    // A guest may switch, and nothing else.
    for method in [3, 4, 5] {
        let items = [(tlv::STATE, &[1][..]), (tlv::METHOD, &[method]), (tlv::IDENTIFIER, b"owner")];
        assert_eq!(w.manage(2, &mut g, &items).byte(tlv::ERROR), Ok(Error::Authentication as u8));
    }
    // The same name with another key is somebody else.
    let mut other = add.clone();
    other[3].1 = &[7; 32];
    assert_eq!(w.manage(1, &mut c, &other).byte(tlv::ERROR), Ok(Error::Unknown as u8));
    assert_eq!(w.manage(1, &mut c, &[(tlv::STATE, &[1]), (tlv::METHOD, &[5])]).0.len(), 1 + 3 + 1 + 3);

    let remove = |who: &'static [u8]| [(tlv::STATE, &[1][..]), (tlv::METHOD, &[4]), (tlv::IDENTIFIER, who)];
    w.manage(1, &mut c, &remove(b"guest"));
    assert_eq!(w.plain(2, &g.seal(&switch("false"))), None, "out at once");
    assert!(w.lamp.on && w.connect(3, &guest).is_err());

    // With the last owner everybody goes.
    w.manage(1, &mut c, &add);
    assert_eq!(w.manage(1, &mut c, &remove(b"owner")).byte(tlv::STATE), Ok(2));
    assert!(w.lamp.pairings.is_empty());
    w.s.poll(0, &mut w.lamp);
    assert!(w.s.output(1).is_none());
}

#[test]
fn there_is_room_for_sixteen_phones_and_no_more() {
    let (mut w, mut c) = paired();
    for n in 1..=PAIRINGS as u8 {
        let name = [b'a' + n];
        let items: [(u8, &[u8]); 5] = [
            (tlv::STATE, &[1]),
            (tlv::METHOD, &[3]),
            (tlv::IDENTIFIER, &name),
            (tlv::PUBLIC_KEY, &[n; 32]),
            (tlv::PERMISSIONS, &[0]),
        ];
        let full = n as usize == PAIRINGS;
        assert_eq!(w.manage(1, &mut c, &items).byte(tlv::ERROR).ok(), full.then_some(Error::MaxPeers as u8));
    }
    // The answer is longer than one encrypted piece.
    assert_eq!(w.manage(1, &mut c, &[(tlv::STATE, &[1]), (tlv::METHOD, &[5])]).0.len(), 4 * PAIRINGS);
}

#[test]
fn strangers_cannot_keep_everybody_else_out() {
    let (mut w, mut c) = paired();
    for id in 10..100 {
        w.now += 1;
        assert!(w.s.open(id, w.now));
        assert!(w.s.clients.iter().filter(|c| !c.closed).count() <= PLACES);
    }
    assert!(w.switch(1, &mut c, "true").starts_with("HTTP/1.1 204"), "a phone stays");
    w.now += STRANGER_MS;
    w.s.poll(w.now, &mut w.lamp);
    assert!(w.s.output(99).is_none() && w.s.output(1).is_some());
    // More than any request.
    w.s.close(99);
    w.s.open(100, w.now);
    assert_eq!(w.plain(100, &[b'x'; MAX_REQUEST]), None);
}

#[test]
fn a_guest_cannot_hold_all_places() {
    let (mut w, mut owner) = paired();
    let guest = Phone::new("guest", 41);
    w.lamp.pairings.push(guest.pairing(false));
    let mut last = None;
    for id in 2..12 {
        last = Some(w.connect(id, &guest).unwrap());
        assert!(w.s.clients.iter().filter(|c| !c.closed && c.secure.is_some()).count() <= CLIENTS);
    }
    assert!(w.switch(1, &mut owner, "true").starts_with("HTTP/1.1 204"), "the owner stays");
    assert!(w.switch(11, &mut last.unwrap(), "false").starts_with("HTTP/1.1 204"), "the newest one counts");
    // And comes in again, also when all places were taken before.
    w.s.close(1);
    w.connect(30, &guest).unwrap();
    let mut again = w.connect(31, &Phone::new("owner", 40)).unwrap();
    w.connect(32, &guest).unwrap();
    assert!(w.switch(31, &mut again, "true").starts_with("HTTP/1.1 204"));
}

#[test]
fn short_questions_do_not_cost_much_memory() {
    // Every one of these parts would have an answer of more than 100 bytes.
    let (mut w, mut c) = paired();
    let get =
        |n: usize| format!("GET /characteristics?meta=1&perms=1&id={} HTTP/1.1\r\n\r\n", vec!["1.5"; n].join(","));
    assert!(w.ask(1, &mut c, get(16).as_bytes()).starts_with("HTTP/1.1 200"));
    assert!(w.ask(1, &mut c, get(17).as_bytes()).starts_with("HTTP/1.1 400"));
    let write = |n: usize| put("/characteristics", &format!("{{\"characteristics\":[{}]}}", vec!["0"; n].join(",")));
    assert!(w.ask(1, &mut c, &write(16)).starts_with("HTTP/1.1 207"));
    assert!(w.ask(1, &mut c, &write(17)).starts_with("HTTP/1.1 400"));

    assert!(Tlv::parse(&[1, 0].repeat(64)).is_ok() && Tlv::parse(&[1, 0].repeat(65)).is_err());
    w.s.open(2, 0);
    w.s.receive(2, &[b'x'; STRANGER_INPUT]);
    assert!(w.s.output(2).is_some());
    w.s.receive(2, b"x");
    assert!(w.s.output(2).is_none());
}

#[test]
fn starting_again_gives_no_more_time_and_a_broken_proof_counts() {
    let mut w = world();
    w.s.open(1, 0);
    for _ in 0..4 {
        w.tlv(1, "/pair-setup", &[(tlv::STATE, &[1])]).get(tlv::SALT).unwrap();
        w.now += SETUP_MS / 4;
    }
    w.s.poll(w.now, &mut w.lamp);
    assert!(w.s.output(1).is_none());
    w.s.open(2, w.now);
    w.tlv(2, "/pair-setup", &[(tlv::STATE, &[1])]);
    assert_eq!(w.error(2, "/pair-setup", &[(tlv::STATE, &[3])]), Error::Authentication as u8);
    assert_eq!(w.s.failures, 1);
}

/// The computation for it holds up the relays, and nobody has proven anything before it.
#[test]
fn phones_say_who_they_are_one_after_another() {
    let (mut w, _) = paired();
    let hello = post("/pair-verify", &tlv::encode(&[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, &[9; 32])]));
    // The number of a connection says nothing about when it opens.
    for id in [4, 3, 2] {
        assert!(!w.s.knows(id) && w.s.open(id, w.now));
        w.s.receive(id, &[&hello[..], &hello].concat());
    }
    let mut order = Vec::new();
    for _ in 0..VERIFY_MS * 7 {
        w.now += 1;
        w.s.poll(w.now, &mut w.lamp);
        order.extend((2..=4).filter(|id| !w.s.output(*id).unwrap().is_empty()));
    }
    assert_eq!(order, [4, 3, 2, 4, 3, 2]);
}

#[test]
fn requests_arrive_in_any_pieces() {
    let (mut w, mut c) = paired();
    let (on, off) = ([prepare(), switch("true")].concat(), [prepare(), switch("false")].concat());
    let mut data = c.seal(&on[..30]);
    data.extend(c.seal(&[&on[30..], &off].concat()));
    let mut answers = Vec::new();
    for b in data {
        w.s.receive(1, &[b]);
        w.s.poll(0, &mut w.lamp);
        answers.extend(w.s.output(1).unwrap());
    }
    for _ in 0..3 {
        w.s.poll(0, &mut w.lamp);
        answers.extend(w.s.output(1).unwrap());
    }
    let text = w.open(&mut c, answers);
    assert_eq!(text.windows(12).filter(|p| *p == b"HTTP/1.1 204").count(), 2);
    assert_eq!((w.lamp.writes, w.lamp.on), (2, false));
}

#[test]
fn garbage_never_panics() {
    let mut seed = 1u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as u8
    };
    let good = [
        post("/pair-setup", &tlv::encode(&[(tlv::STATE, &[3]), (tlv::PUBLIC_KEY, &[1; 300]), (tlv::PROOF, &[1; 64])])),
        post("/pair-verify", &tlv::encode(&[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, &[9; 32])])),
        post("/pairings", &tlv::encode(&[(tlv::STATE, &[1]), (tlv::METHOD, &[3]), (tlv::IDENTIFIER, b"owner")])),
        put("/characteristics", &format!("{{\"characteristics\":[{{{ON},\"value\":true,\"ev\":true}}],\"pid\":1}}")),
        put("/prepare", "{\"ttl\":4294967295,\"pid\":1}"),
        b"GET /characteristics?id=1.11,1.5&meta=1&ev=1 HTTP/1.1\r\n\r\n".to_vec(),
    ];
    let (mut w, mut c) = paired();
    for i in 0..3_000 {
        let mut request = good[i % good.len()].clone();
        for _ in 0..next() % 4 {
            let at = (usize::from(next()) << 8 | usize::from(next())) % request.len();
            request[at] = next();
        }
        request.truncate(request.len() - usize::from(next() % 3));
        // Once in clear text, and once from a phone that was let in.
        w.s.retain(|id| id == 1);
        w.now += VERIFY_MS;
        w.s.open(2, w.now);
        w.s.receive(2, &request);
        w.s.receive(1, &c.seal(&request));
        w.s.poll(w.now, &mut w.lamp);
        if w.s.output(1).is_none() || w.s.clients.iter().any(|c| c.id == 1 && !c.input.is_empty()) {
            (w, c) = paired();
        }
    }
}

#[test]
fn the_code_and_the_qr_code_have_the_form_of_apple() {
    for bad in ["111-11-111", "123-45-678", "876-54-321", "48219375", "482-193-75", "482-19-37x", "", "482-19-3755"] {
        assert!(!is_code(bad), "{bad}");
    }
    // One above the limit, one that everybody tries first, and then a good one.
    let mut randoms = [u32::MAX, 4_112_345_678, 4_048_219_375].into_iter();
    let code = new_code(|| {
        let mut key = [0; 32];
        key[..4].copy_from_slice(&randoms.next().unwrap().to_le_bytes());
        key
    });
    assert_eq!((&code[..], randoms.next()), (CODE, None));
    let s = Server::new(CODE, &[9; 32]);
    let link = s.link();
    let number = u64::from_str_radix(link.strip_prefix("X-HM://").unwrap().get(..9).unwrap(), 36).unwrap();
    assert_eq!((number & 0x7ff_ffff, number >> 27 & 15, number >> 31), (48_219_375, 2, CATEGORY));
    assert_eq!((link.len(), s.id().len()), (7 + 9 + 4, 17));
    assert_eq!((base64(*b"Watr"), base64([0xff; 4])), ("V2F0cg==".into(), "/////w==".into()));
    // Another device is somebody else, and the same one stays the same.
    assert_eq!(s.id(), Server::new(CODE, &[9; 32]).id());
    assert_ne!(s.id(), Server::new(CODE, &[8; 32]).id());
}
