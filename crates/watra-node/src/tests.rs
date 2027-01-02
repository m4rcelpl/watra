use super::*;
use core::cell::Cell;
use watra_proto::{PHONE_PROLOGUE, noise::Initiator};

const PIN_A: u8 = 100;
const PIN_B: u8 = 101;
const PIN_START: u8 = 102;
const PIN_LED: u8 = 103;
const fn pin(id: u8, flags: u8) -> Entity<'static> {
    Entity { id, kind: Kind::Gpio as u8, unit: 0, flags, name: "g" }
}

const ENTITIES: [Entity; 7] = [
    Entity { id: 1, kind: Kind::Sensor as u8, unit: 0, flags: 0, name: "t" },
    Entity { id: 2, kind: Kind::Light as u8, unit: 0, flags: 0, name: "l" },
    Entity { id: msg::POWER_SAVE, kind: Kind::Switch as u8, unit: 0, flags: 0, name: "p" },
    pin(PIN_A, 0),
    pin(PIN_B, 0),
    pin(PIN_START, msg::START),
    Entity { name: msg::LED, ..pin(PIN_LED, 0) },
];

fn network(state: NetState, detail: &str) -> Net {
    Net {
        state,
        ip: [0; 4],
        ssid: String::new(),
        detail: detail.into(),
        tunnel: TunnelState::Off,
        tunnel_detail: String::new(),
    }
}

#[derive(Default)]
struct Fake {
    download: VecDeque<Vec<u8>>,
    download_error: Option<NoDownload>,
    now: Cell<u64>,
    rng: u8,
    sent: Vec<(Link, Vec<u8>)>,
    saved: Option<(Config, bool)>,
    light: i32,
    pins: [i32; 4],
    /// The flash does not work.
    worn: bool,
    writes: u32,
    rebooted: bool,
    slept: u32,
    tries: tries::Kept,
    net: Option<Net>,
    applied: Vec<Option<String>>,
    /// The place for new firmware.
    image: Vec<u8>,
    installed: Option<u32>,
    confirmed: bool,
}

impl Platform for Fake {
    const ONLINE_UPDATES: bool = true;
    fn download(&mut self, target: Option<(u32, u32)>) -> Result<Option<Vec<u8>>, NoDownload> {
        if target.is_none() {
            self.download.clear();
            return Ok(None);
        }
        if let Some(error) = self.download_error.take() {
            return Err(error);
        }
        // An empty one stands for a file that the server does not have.
        let bytes = self.download.pop_front().ok_or(NoDownload::Failed)?;
        if bytes.is_empty() { Err(NoDownload::Missing) } else { Ok(Some(bytes)) }
    }
    const MODEL: &'static str = "fake";
    const KEY: &'static [u8] = include_bytes!("test.pub");
    const IMAGE_SIZE: u32 = 0x4000;
    fn firmware(&self) -> &str {
        "3"
    }
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
    fn random(&mut self) -> Key {
        self.rng += 1;
        [self.rng; 32]
    }
    fn mac(&self) -> [u8; 6] {
        [0; 6]
    }
    fn send(&mut self, link: Link, packet: &[u8]) {
        self.sent.push((link, packet.to_vec()));
    }
    fn save(&mut self, config: &Config, wipe: bool) -> bool {
        self.saved = Some((config.clone(), wipe));
        !self.worn
    }
    fn image_erase(&mut self, offset: u32) -> bool {
        self.image.resize(Self::IMAGE_SIZE as usize, 0);
        self.image[offset as usize..][..4096].fill(0xff);
        !self.worn
    }
    fn image_write(&mut self, offset: u32, data: &[u8]) -> bool {
        let place = &mut self.image[offset as usize..][..data.len()];
        place.iter_mut().zip(data).for_each(|(old, new)| *old &= new);
        place == data && !self.worn
    }
    fn image_select(&mut self, number: u32) -> bool {
        self.installed = Some(number);
        !self.worn
    }
    fn image_confirm(&mut self) -> bool {
        self.confirmed = !self.worn;
        self.confirmed
    }
    fn reboot(&mut self) {
        self.rebooted = true;
    }
    fn sleep(&mut self, seconds: u32) {
        self.slept = seconds;
    }
    fn tries(&mut self) -> tries::Kept {
        self.tries
    }
    fn keep_tries(&mut self, tries: tries::Kept) {
        self.tries = tries;
    }
    fn entities(&self) -> &'static [Entity<'static>] {
        &ENTITIES
    }
    fn read(&mut self, entity: u8) -> i32 {
        match entity {
            2 => self.light,
            PIN_A..=PIN_LED => self.pins[(entity - PIN_A) as usize],
            _ => 20,
        }
    }
    fn write(&mut self, entity: u8, value: i32) -> Status {
        match entity {
            PIN_A..=PIN_LED => self.pins[(entity - PIN_A) as usize] = value,
            _ => self.light = value,
        }
        self.writes += 1;
        Status::Ok
    }
    fn identify(&mut self) {}
    fn net(&self) -> Net {
        self.net.clone().unwrap_or(network(NetState::Off, ""))
    }
    fn wifi_apply(&mut self, wifi: Option<&Wifi>) {
        self.net = Some(network(NetState::Connecting, ""));
        self.applied.push(wifi.map(|w| w.ssid.clone()));
    }
    fn tunnel_apply(&mut self, _: Option<&Tunnel>) {}
    fn wifi_scan(&mut self) {}
    fn wifi_scan_result(&mut self) -> Option<Vec<AccessPoint>> {
        None
    }
}

struct Rig {
    node: Node<Fake>,
    hub: Keypair,
}

impl Rig {
    fn new() -> Self {
        let platform = Fake { now: Cell::new(1000), ..Default::default() };
        Rig { node: Node::new(platform, Config::new([42; 32])), hub: Keypair::from_secret([7; 32]) }
    }
    fn paired() -> Self {
        let mut r = Self::new();
        let mut set = vec![packet::PAIR_SET];
        set.extend(r.hub.public);
        r.node.receive(Link::Usb, &mut set);
        r.node.platform.sent.clear();
        r
    }
    fn hello(&self, link: Link, stamp: u64, id: u32) -> (Initiator, Vec<u8>) {
        let mut out = vec![0; 5 + 8 + noise::OVERHEAD];
        out[0] = packet::HELLO;
        out[1..5].copy_from_slice(&id.to_le_bytes());
        let (i, _) = Initiator::start(
            &self.hub,
            &self.node.keys.public,
            [(stamp as u8).wrapping_add(100); 32],
            &link.prologue(),
            &stamp.to_le_bytes(),
            &mut out[5..],
        )
        .unwrap();
        (i, out)
    }
    fn connect(&mut self, link: Link, stamp: u64) -> Session {
        let (i, mut m) = self.hello(link, stamp, stamp as u32);
        assert!(!self.node.receive(link, &mut m), "a hello alone may be an old one");
        let (to, mut a) = self.node.platform.sent.pop().unwrap();
        assert_eq!((to, a[0]), (link, packet::ANSWER));
        let (keys, _) = i.finish(&mut a[5..]).unwrap();
        self.tick(300);
        Session::new(stamp as u32, keys)
    }
    fn tick(&self, ms: u64) {
        self.node.platform.now.set(self.node.platform.now.get() + ms);
    }
    fn request(&mut self, link: Link, s: &mut Session, id: u64, op: Op, args: &[u8]) -> Status {
        let mut plain = vec![msg::REQ];
        plain.extend(id.to_le_bytes());
        plain.push(op as u8);
        plain.extend(args);
        let mut p = vec![0; MAX_PACKET];
        let n = s.seal(&plain, &mut p).unwrap();
        assert!(self.node.receive(link, &mut p[..n]));
        let (_, mut a) = self.node.platform.sent.pop().unwrap();
        let a = s.open(&mut a).unwrap();
        assert_eq!((a[0], &a[1..9]), (msg::RESP, &id.to_le_bytes()[..]));
        [Status::Ok, Status::BadRequest, Status::Unsupported, Status::Stale, Status::Failed][a[9] as usize]
    }
}

#[test]
fn pairs_only_over_usb_and_only_once() {
    let mut r = Rig::new();
    let mut set = vec![packet::PAIR_SET];
    set.extend(r.hub.public);
    for link in [Link::Wifi, Link::Ble] {
        assert!(!r.node.receive(link, &mut set.clone()));
        assert!(!r.node.receive(link, &mut [packet::PAIR_QUERY]));
        assert!(!r.node.receive(link, &mut [&[packet::FACTORY_RESET], packet::RESET_MAGIC].concat()));
    }
    assert!(!r.node.is_paired() && r.node.platform.sent.is_empty());
    r.node.receive(Link::Usb, &mut set);
    assert!(r.node.is_paired());

    let mut other = vec![packet::PAIR_SET];
    other.extend([1; 32]);
    r.node.receive(Link::Usb, &mut other);
    assert_eq!(r.node.config.hub, Some(r.hub.public));
}

#[test]
fn unpaired_device_is_silent() {
    let mut r = Rig::new();
    let (_, mut m) = r.hello(Link::Wifi, 1, 1);
    assert!(!r.node.receive(Link::Wifi, &mut m));
    assert!(r.node.platform.sent.is_empty());
}

#[test]
fn hello_cannot_be_replayed_or_moved_to_another_link() {
    let mut r = Rig::paired();
    let (_, m) = r.hello(Link::Wifi, 5, 1);
    assert!(!r.node.receive(Link::Ble, &mut m.clone()));
    assert!(!r.node.receive(Link::Wifi, &mut m.clone()));
    assert_eq!(r.node.platform.sent.len(), 1);
    r.tick(1000);
    r.node.platform.sent.clear();
    assert!(!r.node.receive(Link::Wifi, &mut m.clone()));
    assert!(r.node.platform.sent.is_empty());
}

#[test]
fn unfinished_handshake_keeps_the_active_session() {
    let mut r = Rig::paired();
    let mut s = r.connect(Link::Wifi, 1);
    assert_eq!(r.request(Link::Wifi, &mut s, 1, Op::Identify, &[]), Status::Ok);
    let (_, mut m) = r.hello(Link::Wifi, 2, 2);
    r.node.receive(Link::Wifi, &mut m);
    assert_eq!(r.request(Link::Wifi, &mut s, 2, Op::Identify, &[]), Status::Ok);
}

#[test]
fn repeated_request_on_another_link_runs_once() {
    let mut r = Rig::paired();
    let (mut usb, mut ble) = (r.connect(Link::Usb, 1), r.connect(Link::Ble, 2));
    let on = [2, 1, 2, 3, 4];
    assert_eq!(r.request(Link::Usb, &mut usb, 10, Op::Set, &on), Status::Ok);
    assert_eq!(r.request(Link::Ble, &mut ble, 10, Op::Set, &on), Status::Ok);
    assert_eq!(r.node.platform.writes, 1);
    // A request held back by an attacker and released later is refused.
    assert_eq!(r.request(Link::Ble, &mut ble, 9, Op::Set, &on), Status::Stale);
    assert_eq!(r.node.platform.writes, 1);
}

#[test]
fn a_request_held_back_on_the_way_does_nothing() {
    const HUB: u64 = 1_800_000_000_000;
    const LIMIT: u64 = msg::PRESS_MS as u64;
    // A pin without a control, and what else the hub may ask for. With `proven` the session has
    // been used before, otherwise the held packet is its first one.
    let on = [&[PIN_A][..], &1i32.to_le_bytes()].concat();
    for (op, args) in [(Op::Set, &on[..]), (Op::Reset, &[])] {
        for (proven, pings, wait, done) in [
            (true, false, LIMIT, true),
            (true, false, LIMIT + 1, false),
            (true, false, 7_200_000, false),
            // The attacker lets the pings through, so the session never looks dead.
            (true, true, 20_000, false),
            (false, false, LIMIT, true),
            (false, false, LIMIT + 1, false),
        ] {
            let mut r = Rig::paired();
            let (start, mut s) = (r.node.platform.now_ms(), r.connect(Link::Wifi, HUB));
            let hub_now = |r: &Rig| HUB + r.node.platform.now_ms() - start;
            if proven {
                let id = hub_now(&r);
                assert_eq!(r.request(Link::Wifi, &mut s, id, Op::Info, &[]), Status::Ok);
                r.tick(1);
            }
            let id = hub_now(&r);
            let mut held = web_packet(&mut s, id, op, args);
            for _ in 0..if pings { wait / 2000 } else { 0 } {
                r.tick(2000);
                let mut ping = vec![0; 64];
                let n = s.seal(&[msg::PING, 0, 0, 0, 0], &mut ping).unwrap();
                assert!(r.node.receive(Link::Wifi, &mut ping[..n]));
            }
            r.tick(id + wait - hub_now(&r));
            // A newer hello whose answer never arrives makes nothing younger.
            if proven {
                let (_, mut m) = r.hello(Link::Wifi, hub_now(&r), 7);
                r.node.receive(Link::Wifi, &mut m);
            }
            r.node.platform.sent.clear();
            r.node.receive(Link::Wifi, &mut held);
            let (_, mut a) = r.node.platform.sent.pop().unwrap();
            let status = if done { Status::Ok } else { Status::Stale };
            assert_eq!(s.open(&mut a).unwrap()[9], status as u8, "{op:?} {proven} {pings} {wait}");
            assert_eq!(r.node.platform.pins[0] == 1 || r.node.erased, done);
        }
    }
}

#[test]
fn state_goes_out_on_every_live_link() {
    let mut r = Rig::paired();
    let (mut usb, mut ble) = (r.connect(Link::Usb, 1), r.connect(Link::Ble, 2));
    r.node.poll();
    assert!(r.node.platform.sent.is_empty(), "nothing before the hub has proven itself");
    r.request(Link::Usb, &mut usb, 1, Op::Refresh, &[]);
    r.request(Link::Ble, &mut ble, 2, Op::Refresh, &[]);
    r.node.poll();
    let links: Vec<Link> = r.node.platform.sent.iter().map(|s| s.0).collect();
    assert_eq!(links, [Link::Usb, Link::Ble, Link::Usb, Link::Ble]); // NET, then STATE
    r.tick(LINK_TIMEOUT_MS);
    r.node.platform.sent.clear();
    r.node.poll();
    assert!(r.node.platform.sent.is_empty());
}

#[test]
fn rejects_malformed_history_cursors() {
    let mut r = Rig::paired();
    let mut s = r.connect(Link::Usb, 1);
    assert_eq!(r.request(Link::Usb, &mut s, 1, Op::History, &[0; 3]), Status::BadRequest);
    assert_eq!(r.request(Link::Usb, &mut s, 2, Op::History, &[0; 5]), Status::BadRequest);
}

#[test]
fn bad_requests_and_unpair() {
    let mut r = Rig::paired();
    let mut s = r.connect(Link::Usb, 1);
    assert_eq!(r.request(Link::Usb, &mut s, 1, Op::Set, &[1]), Status::BadRequest);
    assert_eq!(r.request(Link::Usb, &mut s, 2, Op::WifiSet, b"\x01a\x05short"), Status::BadRequest);
    assert_eq!(r.request(Link::Usb, &mut s, 3, Op::Info, &[]), Status::Ok);
    assert_eq!(r.request(Link::Usb, &mut s, 4, Op::Unpair, &[]), Status::Ok);
    let (config, wipe) = r.node.platform.saved.take().unwrap();
    assert!(wipe && config.hub.is_none() && config.secret != [42; 32]);
    r.tick(301);
    r.node.poll();
    assert!(r.node.platform.rebooted);
}

/// Whether the device announces its sleep now. The hub pings, as it does all the time.
fn says_goodbye(r: &mut Rig, link: Link, s: &mut Session) -> bool {
    let mut ping = vec![0; 64];
    let n = s.seal(&[msg::PING, 0, 0, 0, 0], &mut ping).unwrap();
    assert!(r.node.receive(link, &mut ping[..n]));
    r.node.platform.sent.clear();
    r.node.poll();
    let mut goodbye = false;
    for (_, mut p) in core::mem::take(&mut r.node.platform.sent) {
        goodbye |= s.open(&mut p).is_ok_and(|m| m == [&[msg::SLEEP][..], &SLEEP_SECONDS.to_le_bytes()].concat());
    }
    goodbye
}

#[test]
fn sleeps_after_a_report_and_later_after_a_command() {
    let mut r = Rig::paired();
    let mut s = r.connect(Link::Ble, 1);
    let switch = |on: i32| [&[msg::POWER_SAVE][..], &on.to_le_bytes()].concat();
    assert_eq!(r.request(Link::Ble, &mut s, 1, Op::Set, &switch(2)), Status::BadRequest);
    // Off by default, however long nobody asks for anything.
    r.tick(SEARCH_MS + COMMAND_MS);
    assert!(!says_goodbye(&mut r, Link::Ble, &mut s));

    // The hub numbers its requests with the time.
    let later = SEARCH_MS + COMMAND_MS;
    assert_eq!(r.request(Link::Ble, &mut s, later, Op::Set, &switch(1)), Status::Ok);
    let config = r.node.platform.saved.take().unwrap().0;
    assert!(config.power_save && r.node.platform.writes == 0);
    r.tick(COMMAND_MS - 1);
    assert!(!says_goodbye(&mut r, Link::Ble, &mut s));
    r.tick(1);
    assert!(says_goodbye(&mut r, Link::Ble, &mut s));
    // It keeps its word: a hello in the last moment gets no answer.
    let (_, mut m) = r.hello(Link::Ble, 2, 2);
    assert!(!r.node.receive(Link::Ble, &mut m) && r.node.platform.sent.is_empty());
    // One lost packet must not make the hub think that the device is broken.
    r.tick(FAREWELL_STEP_MS);
    r.node.poll();
    assert_eq!((r.node.platform.sent.len(), r.node.platform.slept), (1, 0));
    r.tick(FAREWELL_MS);
    r.node.poll();
    assert_eq!(r.node.platform.slept, SLEEP_SECONDS);

    // The next start: only a report this time, then a change of mind.
    r.node = Node::new(Fake { now: Cell::new(0), ..Default::default() }, config);
    let mut s = r.connect(Link::Wifi, 3);
    assert_eq!(r.request(Link::Wifi, &mut s, 3, Op::Refresh, &[]), Status::Ok);
    // The hub asks this every time too. More than the question is a command.
    assert_eq!(r.request(Link::Wifi, &mut s, 4, Op::Update, &[]), Status::Ok);
    assert_eq!(r.node.awake_until, r.node.platform.now_ms() + REPORT_MS);
    r.tick(REPORT_MS - 1);
    assert!(!says_goodbye(&mut r, Link::Wifi, &mut s));
    assert_eq!(r.request(Link::Wifi, &mut s, 5, Op::Set, &switch(0)), Status::Ok);
    r.tick(SEARCH_MS);
    assert!(!says_goodbye(&mut r, Link::Wifi, &mut s));
}

#[test]
fn strangers_cannot_keep_it_awake() {
    let mut r = Rig::paired();
    r.node.config.power_save = true;
    let mut s = r.connect(Link::Wifi, 1);
    let mut plain = vec![msg::REQ];
    plain.extend(5u64.to_le_bytes());
    plain.push(Op::Identify as u8);
    let mut recorded = vec![0; 256];
    let n = s.seal(&plain, &mut recorded).unwrap();
    recorded.truncate(n);
    assert!(r.node.receive(Link::Wifi, &mut recorded.clone()));
    // Replays, hellos and garbage arrive until the last moment.
    for i in 0..COMMAND_MS / 500 {
        assert!(!r.node.receive(Link::Wifi, &mut recorded.clone()));
        r.node.receive(Link::Wifi, &mut [packet::DATA; 60]);
        let (_, mut m) = r.hello(Link::Wifi, 2 + i, 2);
        r.node.receive(Link::Wifi, &mut m);
        r.tick(500);
    }
    r.node.poll();
    r.tick(FAREWELL_MS);
    r.node.poll();
    assert_eq!(r.node.platform.slept, SLEEP_SECONDS);
}

#[test]
fn sleeps_even_without_a_hub() {
    let mut r = Rig::paired();
    r.node.config.power_save = true;
    r.tick(SEARCH_MS);
    r.node.poll();
    r.tick(FAREWELL_MS);
    r.node.poll();
    assert_eq!(r.node.platform.slept, SLEEP_SECONDS);
}

#[test]
fn unproven_firmware_stays_awake_and_ends_in_time() {
    let mut r = Rig::paired();
    r.node.config.power_save = true;
    r.node.on_trial();
    r.tick(PROVE_MS - 1);
    r.node.poll();
    r.tick(0);
    r.node.poll();
    assert!(!r.node.platform.rebooted && r.node.platform.slept == 0);
    r.tick(1);
    r.node.poll();
    assert!(r.node.platform.rebooted && r.node.platform.slept == 0);
}

const PIN: &str = "284617";

/// `[length][text]` for each of them.
fn texts(parts: &[&str]) -> Vec<u8> {
    parts.iter().flat_map(|p| [&[p.len() as u8], p.as_bytes()].concat()).collect()
}

/// A phone, or a browser.
struct Phone {
    keys: Keypair,
    last_id: u32,
}

/// Why a login did not work: nothing came back, or this many seconds to wait.
#[derive(PartialEq, Debug)]
enum No {
    Answer,
    Until(u32),
}

impl Phone {
    fn new(n: u8) -> Self {
        Self { keys: Keypair::from_secret([n; 32]), last_id: u32::from(n) * 1000 }
    }
    fn login(&mut self, r: &mut Rig, place: Place, password: &str) -> Result<(), No> {
        r.tick(HELLO_INTERVAL_MS);
        self.last_id += 1;
        let id = self.last_id.to_le_bytes();
        let phone = login::Phone::start(password, &[self.last_id as u8 | 1; 32]).unwrap();
        let read = |a: Option<Vec<u8>>, kind: u8| match a {
            None => Err(No::Answer),
            Some(a) if a[0] == packet::LOGIN_REFUSED => Err(No::Until(u32::from_le_bytes(a[1..].try_into().unwrap()))),
            Some(a) => {
                assert_eq!((a[0], &a[1..5]), (kind, &id[..]));
                Ok(a[5..].to_vec())
            }
        };
        let mut ask = [&[packet::LOGIN], &id[..], phone.point()].concat();
        let answer = read(r.node.receive_web(place, &mut ask), packet::LOGIN_ANSWER)?;
        let (proof, waiting) = phone.prove(&answer.try_into().unwrap(), &self.keys.public).unwrap();
        let mut ask = [&[packet::LOGIN_PROOF], &id[..], &proof].concat();
        let done = read(r.node.receive_web(place, &mut ask), packet::LOGIN_DONE)?;
        assert_eq!(waiting.finish(&done.try_into().unwrap()).unwrap(), r.node.keys.public);
        // The same proof again is worthless.
        assert!(r.node.receive_web(place, &mut ask).is_none());
        Ok(())
    }
    fn hello(&mut self, r: &Rig, prologue: &[u8]) -> (Initiator, Vec<u8>) {
        self.last_id += 1;
        let mut out = vec![0; 9 + noise::OVERHEAD];
        out[0] = packet::PHONE_HELLO;
        out[1..5].copy_from_slice(&self.last_id.to_le_bytes());
        out[5..9].copy_from_slice(&device_id(&self.keys.public));
        let fresh = [(self.last_id as u8).wrapping_add(150); 32];
        let device = &r.node.keys.public;
        (Initiator::start(&self.keys, device, fresh, prologue, &[], &mut out[9..]).unwrap().0, out)
    }
    fn try_connect(&mut self, r: &mut Rig, place: Place) -> Option<Session> {
        r.tick(HELLO_INTERVAL_MS);
        let (i, mut m) = self.hello(r, &PHONE_PROLOGUE);
        let mut a = r.node.receive_web(place, &mut m)?;
        Some(Session::new(self.last_id, i.finish(&mut a[5..]).unwrap().0))
    }
    fn connect(&mut self, r: &mut Rig) -> Session {
        self.try_connect(r, near(r)).unwrap()
    }
}

/// Where a phone next to the device is: in the network of the device while there is one.
fn near(r: &Rig) -> Place {
    if r.node.wants_setup_network() { Place::Setup } else { Place::Home }
}

fn web_packet(s: &mut Session, id: u64, op: Op, args: &[u8]) -> Vec<u8> {
    let mut p = vec![0; MAX_PACKET];
    let n = s.seal(&[&[msg::REQ], &id.to_le_bytes()[..], &[op as u8], args].concat(), &mut p).unwrap();
    p.truncate(n);
    p
}
fn web(r: &mut Rig, s: &mut Session, id: u64, op: Op, args: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut a = r.node.receive_web(near(r), &mut web_packet(s, id, op, args))?;
    let a = s.open(&mut a).unwrap();
    assert_eq!((a[0], &a[1..9]), (msg::RESP, &id.to_le_bytes()[..]));
    Some((a[9], a[10..].to_vec()))
}
const LIGHT: [u8; 5] = [2, 9, 0, 0, 0];

/// A login that only lacks its last packet, which this returns.
fn unfinished(r: &mut Rig, place: Place, password: &str, n: u8) -> Vec<u8> {
    r.tick(HELLO_INTERVAL_MS);
    let phone = login::Phone::start(password, &[n; 32]).unwrap();
    let mut ask = [&[packet::LOGIN], &[n; 4][..], phone.point()].concat();
    let a = r.node.receive_web(place, &mut ask.clone()).unwrap();
    assert!(r.node.receive_web(place, &mut ask).is_none(), "not faster than that");
    let key = Keypair::from_secret([n; 32]).public;
    [&[packet::LOGIN_PROOF], &[n; 4][..], &phone.prove(&a[5..].try_into().unwrap(), &key).unwrap().0].concat()
}

/// The network that is being tried works.
fn comes_online(r: &mut Rig) {
    r.tick(GOODBYE_MS);
    r.node.poll();
    r.node.platform.net = Some(network(NetState::Online, ""));
    r.node.poll();
}

/// A device that works alone, and a phone that knows its PIN.
fn alone() -> (Rig, Phone) {
    let mut r = Rig::new();
    r.node.config.pin = Some(login::verifier(PIN));
    let mut p = Phone::new(1);
    p.login(&mut r, Place::Home, PIN).unwrap();
    (r, p)
}

#[test]
fn a_new_device_lets_a_phone_do_only_the_setup() {
    let mut r = Rig::new();
    assert!(r.node.is_new() && r.node.wants_setup_network() && !r.node.uses_bluetooth());
    let (mut owner, mut stranger) = (Phone::new(1), Phone::new(2));
    let about = |r: &mut Rig| r.node.receive_web(Place::Setup, &mut [packet::ASK]).unwrap();
    assert_eq!(about(&mut r), [&[packet::ABOUT], &r.node.id()[..], &[1]].concat());
    for place in [Place::Home, Place::Internet, Place::Bluetooth] {
        assert_eq!(owner.login(&mut r, place, ""), Err(No::Answer));
    }
    stranger.login(&mut r, Place::Setup, "").unwrap();
    owner.login(&mut r, Place::Setup, "").unwrap();
    let mut other = stranger.connect(&mut r);
    assert!(web(&mut r, &mut other, 1, Op::Net, &[]).is_some());
    let mut s = owner.connect(&mut r);
    for (i, op) in
        [Op::Set, Op::Pin, Op::WifiSet, Op::Bluetooth, Op::Tunnel, Op::Reset, Op::History].into_iter().enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 1 + i as u64, op, &LIGHT).unwrap().0, Status::Unsupported as u8);
    }
    for (i, bad) in [
        ["Brama", "dom", "haslo123", "123456", ""],
        ["Brama", "dom", "haslo123", "", ""],
        ["Brama", "dom", "haslo123", PIN, "abc"],
        ["Brama", "dom", "short", PIN, ""],
        ["Brama", "", "haslo123", PIN, ""],
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 10 + i as u64, Op::Setup, &texts(bad)).unwrap().0, Status::BadRequest as u8);
    }
    assert!(r.node.platform.saved.is_none() && r.node.platform.applied.is_empty());

    // A wrong password for the network: nothing is kept, and the phone learns why.
    let setup = texts(&["Brama", "dom", "haslo123", PIN, "garaz-77"]);
    assert_eq!(web(&mut r, &mut s, 20, Op::Setup, &setup).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    r.node.platform.net = Some(network(NetState::Failed, "HandshakeTimeout"));
    r.node.poll();
    assert!(r.node.trial.is_some(), "the first failure may be bad luck");
    r.tick(TRIAL_MIN_MS);
    r.node.poll();
    assert!(r.node.is_new() && r.node.platform.saved.is_none());
    assert_eq!(r.node.platform.applied, [Some("dom".into()), None]);
    let mut s = owner.connect(&mut r);
    let (_, net) = web(&mut r, &mut s, 1, Op::Net, &[]).unwrap();
    assert!(net.ends_with(&[&[0, 0][..], &texts(&["dom", "HandshakeTimeout"])].concat()));

    // The right one: everything is kept at once.
    assert_eq!(web(&mut r, &mut s, 2, Op::Setup, &setup).unwrap().0, 0);
    let mut late = unfinished(&mut r, Place::Setup, "", 77);
    comes_online(&mut r);
    let (config, wipe) = r.node.platform.saved.take().unwrap();
    assert!(wipe && config.name == "Brama" && config.wifi.is_some_and(|w| w.ssid == "dom" && w.password == "haslo123"));
    assert!(config.pin == Some(login::verifier(PIN)) && config.bluetooth == Some(login::verifier("garaz-77")));
    assert!(!r.node.is_new() && r.node.uses_bluetooth() && about(&mut r).last() == Some(&0));
    // The other guest is out, also with a login that had begun before.
    assert!(web(&mut r, &mut other, 2, Op::Net, &[]).is_none());
    assert!(stranger.try_connect(&mut r, Place::Setup).is_none());
    assert!(stranger.login(&mut r, Place::Setup, "").is_err());
    // The network is still open, so it is no place to guess the new PIN, or to tell it.
    assert_eq!(stranger.login(&mut r, Place::Setup, PIN), Err(No::Answer));
    assert!(r.node.receive_web(Place::Setup, &mut late).is_none());
    // The same session goes on, but only so that the phone sees the new address.
    assert_eq!(web(&mut r, &mut s, 3, Op::Net, &[]).unwrap().0, 0);
    let more = [Op::Set, Op::Pin, Op::Tunnel, Op::Reset, Op::Setup, Op::Identify, Op::WifiScan, Op::History];
    for (i, op) in more.into_iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 4 + i as u64, op, &LIGHT).unwrap().0, Status::Unsupported as u8);
    }
    let mut s = owner.connect(&mut r);
    r.tick(SETUP_LINGER_MS - web::QUIET_MS);
    assert!(r.node.wants_setup_network() && web(&mut r, &mut s, 1, Op::Net, &[]).is_none());
    let mut s = owner.connect(&mut r);
    assert!(web(&mut r, &mut s, 1, Op::Net, &[]).is_some());
    r.tick(r.node.setup_until - r.node.platform.now_ms() - 1);
    assert!(web(&mut r, &mut s, 2, Op::Net, &[]).is_some());
    r.tick(1);
    assert!(!r.node.wants_setup_network() && web(&mut r, &mut s, 3, Op::Net, &[]).is_none());
    assert!(owner.try_connect(&mut r, Place::Home).is_none());
    assert!(r.node.config.phones.is_empty());
    owner.login(&mut r, Place::Home, PIN).unwrap();
    assert!(owner.try_connect(&mut r, Place::Home).is_some());
}

#[test]
fn a_new_network_replaces_the_old_one_only_when_it_works() {
    let (mut r, mut p) = alone();
    r.node.config.wifi = Some(Wifi { ssid: "stara".into(), password: "haslo123".into() });
    let mut s = p.connect(&mut r);
    r.node.platform.saved = None;
    assert_eq!(web(&mut r, &mut s, 1, Op::WifiSet, &texts(&["nowa", "haslo123"])).unwrap().0, 0);
    r.node.poll();
    assert!(r.node.platform.applied.is_empty(), "the answer has to get out first");
    r.tick(GOODBYE_MS + TRIAL_MS - 1);
    r.node.poll();
    assert!(r.node.trial.is_some());
    r.tick(1);
    r.node.poll();
    assert_eq!(r.node.platform.applied, [Some("nowa".into()), Some("stara".into())]);
    assert_eq!(r.node.failed, ("nowa".into(), "NoAddress".into()));
    assert!(r.node.platform.saved.is_none() && r.node.config.wifi.as_ref().unwrap().ssid == "stara");
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::WifiSet, &texts(&["nowa", "haslo123"])).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    r.node.platform.net = Some(network(NetState::Online, ""));
    r.node.poll();
    assert_eq!(r.node.platform.saved.take().unwrap().0.wifi.unwrap().ssid, "nowa");
}

#[test]
fn a_login_ends_with_the_password_that_it_started_with() {
    let (mut r, mut p) = alone();
    r.node.config.bluetooth = Some(login::verifier("garaz-77"));
    let phones = r.node.config.phones.clone();
    let mut pin = unfinished(&mut r, Place::Internet, PIN, 7);
    let mut bluetooth = unfinished(&mut r, Place::Bluetooth, "garaz-77", 8);
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Pin, &texts(&["nowy-pin"])).unwrap().0, 0);
    assert_eq!(web(&mut r, &mut s, 2, Op::Bluetooth, &texts(&["garaz-78"])).unwrap().0, 0);
    assert!(r.node.receive_web(Place::Internet, &mut pin).is_none());
    assert!(r.node.receive_web(Place::Bluetooth, &mut bluetooth).is_none());
    assert!(r.node.config.phones == phones);
    // Also when the other password changes, or when a hub comes.
    let mut bluetooth = unfinished(&mut r, Place::Bluetooth, "garaz-78", 9);
    assert_eq!(web(&mut r, &mut s, 3, Op::Pin, &texts(&["inny-pin"])).unwrap().0, 0);
    assert!(r.node.receive_web(Place::Bluetooth, &mut bluetooth).is_none());
    let mut pin = unfinished(&mut r, Place::Home, "inny-pin", 10);
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &[9; 32][..]].concat());
    assert!(r.node.is_paired() && r.node.receive_web(Place::Home, &mut pin).is_none());
}

#[test]
fn a_phone_that_was_thrown_out_changes_no_network() {
    let (mut r, mut lost) = alone();
    r.node.config.wifi = Some(Wifi { ssid: "stara".into(), password: "haslo123".into() });
    let mut s = lost.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::WifiSet, &texts(&["obca", "haslo123"])).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    let mut mine = Phone::new(2);
    mine.login(&mut r, Place::Home, PIN).unwrap();
    let mut s = mine.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Pin, &texts(&["nowy-pin"])).unwrap().0, 0);
    comes_online(&mut r);
    assert_eq!(r.node.platform.applied, [Some("obca".into()), Some("stara".into())]);
    assert!(r.node.trial.is_none() && r.node.config.wifi.as_ref().unwrap().ssid == "stara");
}

#[test]
fn the_cable_ends_a_setup_by_somebody_else() {
    let mut r = Rig::new();
    let mut guest = Phone::new(1);
    guest.login(&mut r, Place::Setup, "").unwrap();
    let mut s = guest.connect(&mut r);
    let setup = texts(&["Cudza", "obca", "haslo123", PIN, "garaz-77"]);
    assert_eq!(web(&mut r, &mut s, 1, Op::Setup, &setup).unwrap().0, 0);
    let mut late = unfinished(&mut r, Place::Setup, "", 7);
    r.tick(GOODBYE_MS);
    r.node.poll();
    // A second try that has not started yet does not hide the first one.
    assert_eq!(web(&mut r, &mut s, 2, Op::Setup, &setup).unwrap().0, 0);
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &[9; 32][..]].concat());
    comes_online(&mut r);
    assert_eq!(r.node.platform.applied, [Some("obca".into()), None]);
    let c = &r.node.config;
    assert!(c.hub == Some([9; 32]) && c.wifi.is_none() && c.pin.is_none() && c.bluetooth.is_none());
    assert!(c.phones.is_empty() && c.name.is_empty());
    assert!(web(&mut r, &mut s, 3, Op::Net, &[]).is_none());
    assert!(r.node.receive_web(Place::Setup, &mut late).is_none());
}

#[test]
fn nothing_is_saved_after_a_reset() {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::WifiSet, &texts(&["nowa", "haslo123"])).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert_eq!(web(&mut r, &mut s, 2, Op::Reset, &[]).unwrap().0, 0);
    assert!(r.node.platform.saved.take().unwrap().0.pin.is_none());
    r.node.platform.net = Some(network(NetState::Online, ""));
    r.node.poll();
    assert!(web(&mut r, &mut s, 3, Op::Rename, &texts(&["Brama"])).is_none());
    assert_eq!(Phone::new(2).login(&mut r, Place::Home, ""), Err(No::Answer));
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &[9; 32][..]].concat());
    r.node.reset();
    assert!(r.node.platform.saved.is_none() && !r.node.platform.rebooted);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert!(r.node.platform.rebooted);

    // The same for a hub, which still has a session.
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    assert_eq!(r.request(Link::Usb, &mut hub, 1, Op::Reset, &[]), Status::Ok);
    assert!(r.node.platform.saved.take().unwrap().0.hub.is_none());
    assert_eq!(r.request(Link::Usb, &mut hub, 2, Op::Rename, &texts(&["Brama"])), Status::Stale);
    r.tick(GOODBYE_MS - 1);
    r.node.poll();
    assert!(r.node.platform.saved.is_none() && r.node.platform.sent.is_empty(), "no news either");
}

#[test]
fn what_cannot_be_saved_does_not_happen() {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    let before = r.node.config.clone();
    r.node.platform.worn = true;
    let tunnel = [&texts(&["a.pl", "konto", "sekret"])[..], &[7; 16]].concat();
    let changes = [
        (Op::Pin, texts(&["nowy-pin"])),
        (Op::Bluetooth, texts(&["garaz-77"])),
        (Op::Rename, texts(&["Brama"])),
        (Op::Tunnel, tunnel),
        (Op::Apple, vec![0]),
        (Op::Reset, vec![]),
    ];
    for (i, (op, args)) in changes.iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 1 + i as u64, *op, args).unwrap().0, Status::Failed as u8, "{i}");
    }
    // The same for a network that works, and for the cable.
    assert_eq!(web(&mut r, &mut s, 9, Op::WifiSet, &texts(&["nowa", "haslo123"])).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    r.node.platform.net = Some(network(NetState::Online, ""));
    r.node.poll();
    assert!(r.node.trial.is_none() && r.node.failed.1 == "NotSaved");
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &[9; 32][..]].concat());
    assert!(before == r.node.config && !r.node.erased && r.node.reboot_at.is_none());
    // A paired one stays with its hub.
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    r.node.platform.worn = true;
    for (i, op) in [Op::Unpair, Op::Reset, Op::WifiClear].into_iter().enumerate() {
        assert_eq!(r.request(Link::Usb, &mut hub, 1 + i as u64, op, &[]), Status::Failed);
    }
    assert!(r.node.is_paired() && !r.node.erased);
}

/// The older firmware has to find its settings as they were.
#[test]
fn unproven_firmware_changes_no_settings() {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    let before = r.node.config.clone();
    r.node.platform.saved = None;
    r.node.on_trial();
    let changes = [
        (Op::Pin, texts(&["nowy-pin"])),
        (Op::Bluetooth, texts(&["garaz-77"])),
        (Op::Rename, texts(&["Brama"])),
        (Op::Tunnel, vec![]),
        (Op::WifiSet, texts(&["nowa", "haslo123"])),
        (Op::Control, [&[0, PIN_A, 0, 0, 0], &texts(&["Brama"])[..]].concat()),
        (Op::Apple, vec![0]),
        (Op::Reset, vec![]),
    ];
    for (i, (op, args)) in changes.iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 1 + i as u64, *op, args).unwrap().0, Status::Failed as u8, "{i}");
    }
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &[9; 32][..]].concat());
    r.node.receive(Link::Usb, &mut [&[packet::FACTORY_RESET], packet::RESET_MAGIC].concat());
    assert!(before == r.node.config && r.node.trial.is_none() && !r.node.erased);
    // Whoever knows the PIN still gets in, perhaps to confirm.
    let mut other = Phone::new(3);
    other.login(&mut r, Place::Home, PIN).unwrap();
    other.connect(&mut r);
    assert!(r.node.platform.saved.is_none());
}

#[test]
fn guessing_the_pin_takes_ages() {
    let (mut r, mut owner) = alone();
    owner.login(&mut r, Place::Internet, PIN).unwrap();
    let mut thief = Phone::new(9);
    for _ in 1..5 {
        assert_eq!(thief.login(&mut r, Place::Internet, "111112"), Err(No::Until(0)));
    }
    assert_eq!(thief.login(&mut r, Place::Internet, "111112"), Err(No::Until(30)));
    // Now even the right one has to wait, but only for those who come the same way.
    assert!(matches!(thief.login(&mut r, Place::Internet, PIN), Err(No::Until(1..=30))));
    assert!(Phone::new(3).login(&mut r, Place::Home, PIN).is_ok());
    assert!(owner.try_connect(&mut r, Place::Internet).is_some(), "a known phone needs no login");
    for pause in [60, 120, 240, 480, 960, 1920, 3600, 3600] {
        r.tick(LONGEST);
        assert_eq!(thief.login(&mut r, Place::Internet, "111112"), Err(No::Until(pause)));
    }
    r.tick(LONGEST);
    assert!(thief.login(&mut r, Place::Internet, PIN).is_ok());
    assert_eq!(Phone::new(4).login(&mut r, Place::Internet, "111112"), Err(No::Until(0)));
}
const LONGEST: u64 = 3_600_000;

/// What the device does after a sleep or a restart.
fn starts_again(r: &mut Rig) {
    let platform = Fake { rng: 90, tries: r.node.platform.tries, ..Default::default() };
    platform.now.set(1000);
    r.node = Node::new(platform, r.node.config.clone());
}

#[test]
fn a_sleep_gives_no_new_guesses() {
    let (mut r, mut owner) = alone();
    r.node.config.power_save = true;
    r.node.config.bluetooth = Some(login::verifier("garaz-77"));
    let mut thief = Phone::new(9);
    let mut waits = vec![];
    for _ in 0..8 {
        waits.push(thief.login(&mut r, Place::Internet, "111112").unwrap_err());
        starts_again(&mut r);
        let left = thief.login(&mut r, Place::Internet, PIN);
        if waits.last() != Some(&No::Until(0)) {
            assert!(matches!(left, Err(No::Until(1..))), "{waits:?}");
            r.tick(LONGEST);
        } else {
            // The right one would have ended the count, so this row goes on without it.
            r.node.phones = web::Phones::new(tries::load(r.node.platform.tries), 0);
            let n = waits.len() as u32;
            r.node.platform.tries = tries::keep([1, 1, 1].map(|_| tries::Tries { failures: n, pause_ms: 0 }));
            starts_again(&mut r);
        }
    }
    assert_eq!(waits, [0, 0, 0, 0, 30, 60, 120, 240].map(No::Until));

    // The time asleep counts, and only for the way that was closed.
    let (mut r, _) = alone();
    r.node.config.power_save = true;
    for _ in 0..9 {
        r.tick(LONGEST);
        thief.login(&mut r, Place::Internet, "111112").unwrap_err();
    }
    r.node.awake_until = 0;
    r.node.poll();
    r.tick(FAREWELL_MS);
    r.node.poll();
    assert!(r.node.platform.slept > 0);
    starts_again(&mut r);
    let Err(No::Until(left)) = thief.login(&mut r, Place::Internet, PIN) else { panic!("still closed") };
    assert!(left <= 480 - SLEEP_SECONDS && left > 470 - SLEEP_SECONDS, "{left}");
    assert!(owner.login(&mut r, Place::Home, PIN).is_ok());
    // A reset ends it, because there is no PIN any more.
    r.node.reset();
    assert_eq!(tries::load(r.node.platform.tries), [tries::Tries::default(); 3]);
}

#[test]
fn a_key_from_a_page_without_https_works_only_at_home() {
    let (mut r, mut home) = alone();
    r.node.config.bluetooth = Some(login::verifier("garaz-77"));
    let mut everywhere = Phone::new(2);
    everywhere.login(&mut r, Place::Internet, PIN).unwrap();
    for place in [Place::Internet, Place::Bluetooth] {
        assert!(home.try_connect(&mut r, place).is_none() && everywhere.try_connect(&mut r, place).is_some());
    }
    assert!(home.try_connect(&mut r, Place::Home).is_some() && everywhere.try_connect(&mut r, Place::Home).is_some());
    // It is in the settings, and also after another login of the same phone only once.
    home.login(&mut r, Place::Home, PIN).unwrap();
    assert!(r.node.platform.saved.as_ref().unwrap().0.at_home == [device_id(&home.keys.public)]);
    // Settings from before have no mark, and nobody has to log in again.
    let marks = core::mem::take(&mut r.node.config.at_home);
    assert!(home.try_connect(&mut r, Place::Internet).is_some());
    // The phone that changes the PIN stays, and so does its mark.
    r.node.config.at_home = marks;
    let mut s = home.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Pin, &texts(&["nowy-pin"])).unwrap().0, 0);
    assert!(home.try_connect(&mut r, Place::Internet).is_none() && r.node.config.at_home.len() == 1);
    // The password of Bluetooth says nothing about the PIN, so it does not free a key from its mark.
    r.node.config.bluetooth = Some(login::verifier("garaz-77"));
    home.login(&mut r, Place::Bluetooth, "garaz-77").unwrap();
    assert!(home.try_connect(&mut r, Place::Internet).is_none() && r.node.config.at_home.len() == 1);
    // With HTTPS the same key may become one for everywhere, and the other way round.
    home.login(&mut r, Place::Internet, "nowy-pin").unwrap();
    assert!(home.try_connect(&mut r, Place::Internet).is_some() && r.node.config.at_home.is_empty());
}

#[test]
fn a_link_made_at_home_works_only_there() {
    let (mut r, _, mut s, gate, _) = gate_and_lamp();
    let (mut near, mut far) = (Phone::new(8), Phone::new(9));
    let link = [share(&near.keys.public, gate, "Mama"), vec![1]].concat();
    assert_eq!(web(&mut r, &mut s, 3, Op::Share, &link).unwrap().0, 0);
    let link = [share(&far.keys.public, gate, "Tata"), vec![0]].concat();
    assert_eq!(web(&mut r, &mut s, 4, Op::Share, &link).unwrap().0, 0);
    assert!(near.try_connect(&mut r, Place::Home).is_some() && far.try_connect(&mut r, Place::Home).is_some());
    assert!(near.try_connect(&mut r, Place::Internet).is_none() && far.try_connect(&mut r, Place::Internet).is_some());
    let id = device_id(&near.keys.public);
    assert!(r.node.config.at_home.contains(&id));
    assert_eq!(web(&mut r, &mut s, 5, Op::Share, &id).unwrap().0, 0);
    assert!(!r.node.config.at_home.contains(&id));
}

#[test]
fn a_guest_cannot_throw_the_others_out() {
    let (mut r, _, mut s, gate, _) = gate_and_lamp();
    let mut guest = Phone::new(9);
    assert_eq!(web(&mut r, &mut s, 3, Op::Share, &share(&guest.keys.public, gate, "Mama")).unwrap().0, 0);
    for _ in 0..20 {
        let mut g = guest.connect(&mut r);
        assert!(web(&mut r, &mut g, 1, Op::State, &[]).is_some());
        assert!(r.node.phones.active.len() <= 8);
    }
    assert!(web(&mut r, &mut s, 4, Op::State, &[]).is_some());
    // Nor take the place of a hello that waits for its first request.
    let mut owner = Phone { keys: Keypair::from_secret([1; 32]), last_id: 7000 };
    let mut new = owner.connect(&mut r);
    for _ in 0..10 {
        guest.connect(&mut r);
    }
    assert!(web(&mut r, &mut new, 1, Op::State, &[]).is_some());
    // Nor end a session by taking its number.
    guest.last_id = owner.last_id - 1;
    assert!(guest.try_connect(&mut r, Place::Home).is_none());
    assert!(web(&mut r, &mut new, 2, Op::State, &[]).is_some());
}

#[test]
fn strangers_do_not_use_the_turn_of_a_phone() {
    let (mut r, mut p) = alone();
    r.tick(HELLO_INTERVAL_MS);
    let (_, mut unknown) = Phone::new(66).hello(&r, &PHONE_PROLOGUE);
    assert!(r.node.receive_web(Place::Home, &mut unknown).is_none());
    let (_, mut m) = p.hello(&r, &PHONE_PROLOGUE);
    assert!(r.node.receive_web(Place::Home, &mut m).is_some());
}

#[test]
fn many_logins_at_once_give_no_more_guesses() {
    let (mut r, _) = alone();
    let mut open: Vec<_> = (1..=10).map(|n| unfinished(&mut r, Place::Home, "111112", n)).collect();
    let checked = open.iter_mut().filter_map(|p| r.node.receive_web(Place::Home, p)).count();
    assert_eq!(checked, 4);
}

#[test]
fn a_phone_reads_switches_and_changes_settings() {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Set, &LIGHT), Some((0, vec![])));
    let (_, state) = web(&mut r, &mut s, 2, Op::State, &[]).unwrap();
    assert_eq!(state[..16], [7, 1, 20, 0, 0, 0, 2, 9, 0, 0, 0, msg::POWER_SAVE, 0, 0, 0, 0]);
    // The clock and the revision at the end.
    assert_eq!(state[36..], [&r.node.clock().to_le_bytes()[..], &[r.node.revision]].concat());
    assert_eq!(web(&mut r, &mut s, 3, Op::Info, &[]).unwrap().0, 0);
    assert_eq!(web(&mut r, &mut s, 4, Op::Rename, &texts(&["Brama"])).unwrap().0, 0);
    assert_eq!(r.node.platform.saved.take().unwrap().0.name, "Brama");
    // What would lock its owner out.
    let saving = [msg::POWER_SAVE, 1, 0, 0, 0];
    for (i, (op, args)) in
        [(Op::Set, &saving[..]), (Op::Pin, &[0]), (Op::WifiClear, &[]), (Op::Unpair, &[]), (Op::Setup, &[])]
            .into_iter()
            .enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 5 + i as u64, op, args).unwrap().0, Status::Unsupported as u8);
    }
    assert!(r.node.platform.saved.is_none());
    assert_eq!(web(&mut r, &mut s, 20, Op::Reset, &[]).unwrap().0, 0);
    let (config, wipe) = r.node.platform.saved.take().unwrap();
    assert!(wipe && config.pin.is_none() && config.phones.is_empty() && config.secret != [42; 32]);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert!(r.node.platform.rebooted);
}

#[test]
fn a_new_pin_throws_everybody_else_out() {
    let (mut r, mut lost) = alone();
    let mut mine = Phone::new(2);
    mine.login(&mut r, Place::Home, PIN).unwrap();
    let mut theirs = lost.connect(&mut r);
    assert!(web(&mut r, &mut theirs, 1, Op::State, &[]).is_some());
    let mut s = mine.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Pin, &texts(&["12345"])).unwrap().0, Status::BadRequest as u8);
    assert_eq!(web(&mut r, &mut s, 2, Op::Pin, &texts(&["nowy-pin"])).unwrap().0, 0);
    assert!(web(&mut r, &mut s, 3, Op::State, &[]).is_some());
    assert!(web(&mut r, &mut theirs, 2, Op::State, &[]).is_none());
    assert!(lost.try_connect(&mut r, Place::Home).is_none());
    assert_eq!(lost.login(&mut r, Place::Home, PIN), Err(No::Until(0)));
    assert!(lost.login(&mut r, Place::Home, "nowy-pin").is_ok());
}

#[test]
fn bluetooth_has_a_password_of_its_own_and_can_be_off() {
    let (mut r, mut p) = alone();
    assert!(!r.node.uses_bluetooth() && p.try_connect(&mut r, Place::Bluetooth).is_none());
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Bluetooth, &texts(&["garaz-77"])).unwrap().0, 0);
    let mut new = Phone::new(2);
    assert_eq!(new.login(&mut r, Place::Bluetooth, PIN), Err(No::Until(0)));
    new.login(&mut r, Place::Bluetooth, "garaz-77").unwrap();
    assert!(new.try_connect(&mut r, Place::Bluetooth).is_some());
    // It opens nothing else, also not with a session that began over Bluetooth.
    for place in [Place::Home, Place::Internet] {
        assert!(r.node.serves(place) && new.try_connect(&mut r, place).is_none());
    }
    let mut over = new.try_connect(&mut r, Place::Bluetooth).unwrap();
    assert!(web(&mut r, &mut over, 1, Op::State, &[]).is_none());
    let ask = |r: &mut Rig, s: &mut Session, id: u64, op: Op, args: &[u8]| {
        let mut a = r.node.receive_web(Place::Bluetooth, &mut web_packet(s, id, op, args))?;
        Some(s.open(&mut a).unwrap()[9])
    };
    // It uses the device and changes nothing about it.
    r.node.platform.saved = None;
    for (i, (op, args)) in
        [(Op::Info, &[][..]), (Op::State, &[]), (Op::Net, &[]), (Op::Identify, &[]), (Op::Set, &LIGHT)]
            .into_iter()
            .enumerate()
    {
        assert_eq!(ask(&mut r, &mut over, 2 + i as u64, op, args), Some(0));
    }
    let wifi = texts(&["obca", "haslo123"]);
    for (i, op) in (0..=255).filter_map(Op::from_u8).enumerate() {
        if !matches!(op, Op::Info | Op::State | Op::Net | Op::Identify | Op::Set) {
            assert_eq!(ask(&mut r, &mut over, 10 + i as u64, op, &wifi), Some(Status::Unsupported as u8));
        }
    }
    let saving = [msg::POWER_SAVE, 1, 0, 0, 0];
    assert_eq!(ask(&mut r, &mut over, 50, Op::Set, &saving), Some(Status::Unsupported as u8));
    assert!(r.node.platform.saved.is_none() && r.node.trial.is_none());
    // The one with the PIN may do everything here too, if the page came over HTTPS.
    p.login(&mut r, Place::Internet, PIN).unwrap();
    let mut s = p.try_connect(&mut r, Place::Bluetooth).unwrap();
    assert_eq!(ask(&mut r, &mut s, 1, Op::Rename, &texts(&["Brama"])), Some(0));
    // Without a PIN there is only Bluetooth.
    let pin = r.node.config.pin.take();
    assert!(!r.node.is_new() && !r.node.serves(Place::Home) && !r.node.serves(Place::Internet));
    r.node.config.pin = pin;

    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Bluetooth, &texts(&["garaz-78"])).unwrap().0, 0);
    assert!(ask(&mut r, &mut over, 60, Op::State, &[]).is_none(), "out with the old password");
    assert!(new.try_connect(&mut r, Place::Bluetooth).is_none());
    new.login(&mut r, Place::Bluetooth, "garaz-78").unwrap();
    let mut s = p.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Bluetooth, &[0]).unwrap().0, 0);
    assert!(!r.node.uses_bluetooth() && new.try_connect(&mut r, Place::Bluetooth).is_none());
    for place in [Place::Home, Place::Internet] {
        assert!(new.try_connect(&mut r, place).is_none());
    }
}

#[test]
fn leaving_the_hub_keeps_a_device_with_a_pin() {
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    assert_eq!(r.request(Link::Usb, &mut hub, 1, Op::Pin, &texts(&[PIN])), Status::Ok);
    let mut p = Phone::new(1);
    p.login(&mut r, Place::Home, PIN).unwrap();
    r.node.config.wifi = Some(Wifi { ssid: "stara".into(), password: "haslo123".into() });
    assert_eq!(r.request(Link::Usb, &mut hub, 2, Op::WifiSet, &texts(&["cudza", "haslo123"])), Status::Ok);
    r.tick(GOODBYE_MS);
    r.node.poll();
    r.node.platform.sent.clear();
    assert_eq!(r.request(Link::Usb, &mut hub, 3, Op::Unpair, &[]), Status::Ok);
    r.node.platform.saved = None;
    r.node.platform.net = Some(network(NetState::Online, ""));
    r.node.poll();
    assert!(r.node.platform.sent.is_empty(), "news for a hub that is gone");
    assert_eq!(r.node.platform.applied, [Some("cudza".into())], "the last answer may need it");
    assert_eq!(r.request(Link::Usb, &mut hub, 4, Op::Pin, &texts(&["cudzy-pin"])), Status::Stale);
    assert_eq!(r.request(Link::Usb, &mut hub, 3, Op::Unpair, &[]), Status::Ok, "the answer got lost");
    assert!(r.node.platform.saved.is_none());
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert_eq!(r.node.platform.applied, [Some("cudza".into()), Some("stara".into())]);
    assert!(r.node.trial.is_none() && r.node.config.wifi.as_ref().unwrap().ssid == "stara");
    assert!(!r.node.platform.rebooted && !r.node.is_paired() && !r.node.is_new());
    // The hub is out, also with the session that it had.
    let mut ping = vec![0; 64];
    let n = hub.seal(&[msg::PING, 0, 0, 0, 0], &mut ping).unwrap();
    assert!(!r.node.receive(Link::Usb, &mut ping[..n]));
    assert!(p.try_connect(&mut r, Place::Home).is_some());
}

#[test]
fn a_new_hub_inherits_nothing_from_the_old_one() {
    let mut r = Rig::paired();
    let mut old = r.connect(Link::Usb, 100);
    assert_eq!(r.request(Link::Usb, &mut old, 900, Op::Pin, &texts(&[PIN])), Status::Ok);
    // The first setup is not for a hub.
    let setup = texts(&["Brama", "dom", "haslo123", "inny-pin", ""]);
    assert_eq!(r.request(Link::Usb, &mut old, 901, Op::Setup, &setup), Status::Unsupported);
    assert_eq!(r.request(Link::Usb, &mut old, 902, Op::WifiSet, &texts(&["cudza", "haslo123"])), Status::Ok);
    assert_eq!(r.request(Link::Usb, &mut old, 903, Op::Unpair, &[]), Status::Ok);
    // At once, while the old one still waits for its last answers.
    r.hub = Keypair::from_secret([77; 32]);
    r.node.receive(Link::Usb, &mut [&[packet::PAIR_SET], &r.hub.public[..]].concat());
    assert!(r.node.trial.is_none());
    r.node.platform.sent.clear();
    // Its clock is behind, and it uses the number of an answer that the old one got.
    let mut new = r.connect(Link::Usb, 1);
    assert_eq!(r.request(Link::Usb, &mut new, 900, Op::Rename, &texts(&["Brama"])), Status::Ok);
    assert!(r.node.config.name == "Brama");
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert_eq!(r.request(Link::Usb, &mut new, 901, Op::Rename, &texts(&["Furtka"])), Status::Ok);
    let mut ping = vec![0; 64];
    let n = old.seal(&[msg::PING, 0, 0, 0, 0], &mut ping).unwrap();
    assert!(!r.node.receive(Link::Usb, &mut ping[..n]));
}

#[test]
fn the_panel_needs_a_known_key() {
    let (mut r, mut p) = alone();
    let mut refused = |b: &mut Phone, prologue: &[u8]| {
        r.tick(HELLO_INTERVAL_MS);
        let (_, mut m) = b.hello(&r, prologue);
        r.node.receive_web(Place::Home, &mut m).is_none()
    };
    assert!(refused(&mut Phone::new(5), &PHONE_PROLOGUE));
    assert!(refused(&mut p, &Link::Wifi.prologue()));
    assert!(!refused(&mut p, &PHONE_PROLOGUE));
    // Somebody who knows the public name of a phone still has no key.
    let (_, mut m) = Phone::new(5).hello(&r, &PHONE_PROLOGUE);
    m[5..9].copy_from_slice(&device_id(&p.keys.public));
    r.tick(HELLO_INTERVAL_MS);
    assert!(r.node.receive_web(Place::Home, &mut m).is_none());
}

#[test]
fn web_commands_cannot_be_repeated_or_held_back() {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    let once = web_packet(&mut s, 1, Op::Set, &LIGHT);
    assert!(r.node.receive_web(Place::Home, &mut once.clone()).is_some());
    assert!(r.node.receive_web(Place::Home, &mut once.clone()).is_none());
    // Overtaken by a later request: too old.
    let late = web_packet(&mut s, 2, Op::Set, &LIGHT);
    assert!(web(&mut r, &mut s, 3, Op::State, &[]).is_some());
    r.node.receive_web(Place::Home, &mut late.clone());
    assert_eq!(r.node.platform.writes, 1);
    // The phone gave up and left, somebody delivers its command later.
    let held = web_packet(&mut s, 4, Op::Set, &LIGHT);
    r.tick(web::QUIET_MS);
    assert!(r.node.receive_web(Place::Home, &mut held.clone()).is_none());
    assert_eq!(r.node.platform.writes, 1);
    // The same with the first command of a session.
    let mut s = p.connect(&mut r);
    let first = web_packet(&mut s, 1, Op::Set, &LIGHT);
    r.tick(web::QUIET_MS);
    assert!(r.node.receive_web(Place::Home, &mut first.clone()).is_none());
    assert_eq!(r.node.platform.writes, 1);

    // A recorded hello gets an answer that nobody can use, and disturbs no session.
    let mut s = p.connect(&mut r);
    assert!(web(&mut r, &mut s, 1, Op::State, &[]).is_some());
    let (_, m) = p.hello(&r, &PHONE_PROLOGUE);
    for n in 0..10 {
        r.tick(HELLO_INTERVAL_MS);
        assert_eq!(r.node.receive_web(Place::Home, &mut m.clone()).is_some(), n == 0, "its number is taken");
    }
    assert!(web(&mut r, &mut s, 2, Op::State, &[]).is_some());
}

#[test]
fn the_quietest_session_and_the_oldest_phone_go_first() {
    let (mut r, mut p) = alone();
    let mut first = p.connect(&mut r);
    assert!(web(&mut r, &mut first, 1, Op::State, &[]).is_some());
    let mut others: Vec<Session> = (0..8)
        .map(|_| {
            let mut s = p.connect(&mut r);
            assert!(web(&mut r, &mut s, 1, Op::State, &[]).is_some());
            s
        })
        .collect();
    assert!(web(&mut r, &mut first, 2, Op::State, &[]).is_none());
    for s in &mut others {
        assert!(web(&mut r, s, 2, Op::State, &[]).is_some());
    }
    for n in 0..config::PHONES as u8 {
        assert!(web(&mut r, &mut others[7], 3 + u64::from(n), Op::State, &[]).is_some());
        Phone::new(20 + n).login(&mut r, Place::Home, PIN).unwrap();
    }
    assert!(web(&mut r, &mut others[7], 100, Op::State, &[]).is_none(), "forgotten with its session");
    assert!(p.try_connect(&mut r, Place::Home).is_none());
    assert!(Phone::new(20).try_connect(&mut r, Place::Home).is_some());
}

#[test]
fn garbage_never_panics() {
    let mut r = Rig::paired();
    for link in Link::ALL {
        for kind in 0..=255u8 {
            for len in [0, 1, 4, 5, 12, 30, 61, 100] {
                let mut p = vec![kind; len + 1];
                r.node.receive(link, &mut p);
                r.tick(300);
            }
        }
    }
    r.node.receive(Link::Usb, &mut []);
    r.node.config.phones = vec![[3; 32]];
    r.node.config.pin = Some([3; 32]);
    for kind in 0..=255u8 {
        for len in [0, 1, 4, 5, 9, 12, 30, 61, 70, 85, 100].into_iter().filter(|_| kind != packet::ASK) {
            assert_eq!(r.node.receive_web(Place::Home, &mut vec![kind; len]), None, "{kind} {len}");
            r.tick(300);
        }
    }
}

#[test]
fn tunnel_settings_are_checked_and_erased() {
    let mut r = Rig::paired();
    let args = |domain: &str, account: &str, secret: &[u8]| {
        let mut buf = vec![0; 400];
        let len = Writer::new(&mut buf)
            .bytes(domain.as_bytes())
            .bytes(account.as_bytes())
            .bytes(secret)
            .raw(&[1; 16])
            .finish()
            .unwrap();
        buf.truncate(len);
        buf
    };
    let mut run = |args: &[u8]| {
        let mut out = [0; 16];
        r.node.execute(Op::Tunnel as u8, None, None, &mut Reader(args), &mut Writer::new(&mut out))
    };
    let good = args("gate.example.com", "0a", &[9; 32]);
    for bad in [
        args("", "0a", &[9; 32]),
        args("a/#b", "0a", &[9; 32]),
        args("a.b", "0a", &[]),
        args(&"a".repeat(200), "0a", &[9; 32]),
    ] {
        assert_eq!(run(&bad), Err(Rejected));
    }
    for cut in 1..good.len() {
        assert_eq!(run(&good[..cut]), Err(Rejected));
    }
    assert_eq!(run(&good), Ok(Status::Ok));
    assert!(r.node.config.tunnel.as_ref().is_some_and(|t| t.secret == [9; 32]));
    let mut out = [0; 16];
    assert_eq!(
        r.node.execute(Op::Tunnel as u8, None, None, &mut Reader(&[]), &mut Writer::new(&mut out)),
        Ok(Status::Ok)
    );
    assert!(r.node.config.tunnel.is_none());
}

#[test]
fn the_light_tells_how_it_is_doing() {
    let mut r = Rig::new();
    assert_eq!(r.node.health(), Health::Setup);
    r.node.config.pin = Some([3; 32]);
    r.node.config.wifi = Some(Wifi { ssid: "home".into(), password: String::new() });
    let mut now = |state, tunnel, detail: &str| {
        r.node.platform.net = Some(Net { tunnel, tunnel_detail: detail.into(), ..network(state, "") });
        r.node.health()
    };
    assert_eq!(now(NetState::Connecting, TunnelState::Off, ""), Health::Busy);
    assert_eq!(now(NetState::Failed, TunnelState::Off, ""), Health::Failed);
    assert_eq!(now(NetState::Online, TunnelState::Off, ""), Health::Ok);
    r.node.config.tunnel = Some(Tunnel { domain: "a.b".into(), account: "c".into(), secret: vec![1; 32], id: [2; 16] });
    let mut now = |state, tunnel, detail: &str| {
        r.node.platform.net = Some(Net { tunnel, tunnel_detail: detail.into(), ..network(state, "") });
        r.node.health()
    };
    assert_eq!(now(NetState::Online, TunnelState::Connecting, ""), Health::Busy);
    assert_eq!(now(NetState::Online, TunnelState::Connecting, "Lost"), Health::Partial);
    assert_eq!(now(NetState::Online, TunnelState::Online, ""), Health::Ok);

    // No network at all: only the hub is left, and it gets a while to appear.
    let mut r = Rig::paired();
    assert_eq!(r.node.health(), Health::Busy);
    r.tick(SEARCH_MS);
    assert_eq!(r.node.health(), Health::Failed);
    let mut s = r.connect(Link::Usb, 1);
    r.request(Link::Usb, &mut s, 1, Op::Refresh, &[]);
    assert_eq!(r.node.health(), Health::Ok);
}

/// `[entity][value][until]`, the way a page asks for it.
fn press(r: &Rig, id: u8, value: i32) -> Vec<u8> {
    let until = r.node.clock() + msg::PRESS_MS;
    [&[id][..], &value.to_le_bytes(), &until.to_le_bytes()].concat()
}
fn control(id: u8, pin: u8, inverted: bool, pulse_ms: u16, name: &str) -> Vec<u8> {
    [&[id, pin, inverted as u8][..], &pulse_ms.to_le_bytes(), &texts(&[name])].concat()
}
fn share(key: &Key, control: u8, name: &str) -> Vec<u8> {
    [&key[..], &[control], &texts(&[name])].concat()
}
const OUT_LOW: i32 = msg::gpio::OUTPUT as i32;
const OUT_HIGH: i32 = msg::gpio::OUTPUT as i32 | 1 << 8;

/// A gate on the first pin with a pulse of half a second, a lamp on the second, and their owner.
fn gate_and_lamp() -> (Rig, Phone, Session, u8, u8) {
    let (mut r, mut p) = alone();
    let mut s = p.connect(&mut r);
    let (_, gate) = web(&mut r, &mut s, 1, Op::Control, &control(0, PIN_A, true, 500, "Brama")).unwrap();
    let (_, lamp) = web(&mut r, &mut s, 2, Op::Control, &control(0, PIN_B, false, 0, "Lampa")).unwrap();
    (r, p, s, gate[0], lamp[0])
}

#[test]
fn the_light_on_the_board_is_dark_when_its_control_is_off() {
    let (mut r, _, mut s, ..) = gate_and_lamp();
    // What the form of an older hub sends.
    let (status, id) = web(&mut r, &mut s, 3, Op::Control, &control(0, PIN_LED, true, 0, "Dioda")).unwrap();
    assert_eq!((status, r.node.platform.pins[3]), (0, OUT_LOW));
    let on = press(&r, id[0], 1);
    assert_eq!(web(&mut r, &mut s, 4, Op::Set, &on).unwrap().0, 0);
    assert_eq!(r.node.platform.pins[3], OUT_HIGH);
    assert_eq!(web(&mut r, &mut s, 5, Op::Control, &control(id[0], PIN_LED, true, 500, "Dioda")).unwrap().0, 0);
    assert_eq!(r.node.platform.pins[3], OUT_LOW);
}

#[test]
fn a_pulse_ends_on_the_device() {
    let (mut r, _, mut s, gate, lamp) = gate_and_lamp();
    // Off at once, and for a module that switches with a low level that means high.
    assert_eq!(r.node.platform.pins[..2], [OUT_HIGH, OUT_LOW]);
    let on = press(&r, gate, msg::PRESS);
    assert_eq!(web(&mut r, &mut s, 3, Op::Set, &on).unwrap().0, 0);
    assert_eq!((r.node.platform.pins[0], r.node.read(gate)), (OUT_LOW, 1));
    // Pressing it again and again does not hold it.
    r.tick(499);
    r.node.poll();
    let again = press(&r, gate, msg::PRESS);
    assert_eq!(web(&mut r, &mut s, 4, Op::Set, &again).unwrap().0, 0);
    assert_eq!(r.node.platform.pins[0], OUT_LOW);
    r.tick(1);
    r.node.poll();
    assert_eq!((r.node.platform.pins[0], r.node.read(gate)), (OUT_HIGH, 0));
    // The lamp stays as it was told.
    let on = press(&r, lamp, 1);
    assert_eq!(web(&mut r, &mut s, 5, Op::Set, &on).unwrap().0, 0);
    r.tick(5_000);
    r.node.poll();
    assert_eq!((r.node.platform.pins[1], r.node.read(lamp)), (OUT_HIGH, 1));
    // A page that takes a button for a switch, or a switch for a button, and a way around the control.
    let wrong = [press(&r, gate, 1), press(&r, gate, 0), press(&r, lamp, msg::PRESS), press(&r, PIN_A, OUT_LOW)];
    for (i, bad) in wrong.iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 6 + i as u64, Op::Set, bad).unwrap().0, Status::BadRequest as u8);
    }
    assert_eq!(r.node.platform.pins[..2], [OUT_HIGH, OUT_HIGH]);
    // A restart leaves nothing on, before it and after it.
    assert_eq!(web(&mut r, &mut s, 10, Op::Reboot, &[]).unwrap().0, 0);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert_eq!((r.node.platform.rebooted, &r.node.platform.pins[..2]), (true, &[OUT_HIGH, OUT_LOW][..]));
    let node = Node::new(Fake::default(), r.node.platform.saved.unwrap().0);
    assert_eq!(node.platform.pins[..2], [OUT_HIGH, OUT_LOW]);
}

#[test]
fn a_press_that_comes_late_does_nothing() {
    let (mut r, _, mut s, gate, _) = gate_and_lamp();
    let held = press(&r, gate, msg::PRESS);
    for (i, late) in [
        // Without a time, or with one that a phone made up.
        held[..5].to_vec(),
        [&held[..5], &u32::MAX.to_le_bytes()].concat(),
        [&held[..5], &(r.node.clock() + msg::PRESS_MS + 1).to_le_bytes()].concat(),
        [&held[..5], &(r.node.clock() - 1).to_le_bytes()].concat(),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 3 + i as u64, Op::Set, late).unwrap().0, Status::Stale as u8);
    }
    // Held back on the way, in a session that is still good.
    let mut packet = web_packet(&mut s, 7, Op::Set, &held);
    r.tick(u64::from(msg::PRESS_MS) + 1);
    let mut a = r.node.receive_web(Place::Home, &mut packet).unwrap();
    assert_eq!(s.open(&mut a).unwrap()[9], Status::Stale as u8);
    // The hub repeats a request, also to a device that restarted in between, even after the same time.
    let old = press(&r, gate, msg::PRESS);
    let (now, config) = (r.node.platform.now.get(), r.node.config.clone());
    let platform = Fake { rng: 50, ..Default::default() };
    platform.now.set(now);
    r.node = Node::new(platform, config);
    let run = r.node.execute(Op::Set as u8, None, None, &mut Reader(&old), &mut Writer::new(&mut []));
    assert!(run == Ok(Status::Stale) && r.node.platform.pins[0] == OUT_HIGH);
}

#[test]
fn a_link_opens_one_control_and_nothing_else() {
    let (mut r, _, mut s, gate, lamp) = gate_and_lamp();
    let mut guest = Phone::new(9);
    assert!(guest.try_connect(&mut r, Place::Internet).is_none());
    let link = share(&guest.keys.public, gate, "Mama");
    assert_eq!(web(&mut r, &mut s, 3, Op::Share, &link).unwrap().0, 0);
    // Twice, to nowhere, without a name, or the key of the owner.
    let owner = r.node.config.phones[0];
    for (i, bad) in [
        link.clone(),
        share(&[8; 32], 199, "Mama"),
        share(&[8; 32], gate, " "),
        share(&owner, gate, "Mama"),
        [&share(&[8; 32], gate, "Mama")[..], &[2]].concat(),
        [&share(&[8; 32], gate, "Mama")[..], &[1, 1]].concat(),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 4 + i as u64, Op::Share, bad).unwrap().0, Status::BadRequest as u8);
    }

    let mut g = guest.connect(&mut r);
    let (_, info) = web(&mut r, &mut g, 1, Op::Info, &[]).unwrap();
    let mut seen = Vec::new();
    let about = msg::decode_info(&info, |e| seen.push((e.id, e.kind, String::from(e.name)))).unwrap();
    assert_eq!((about.name, about.model, about.firmware, about.mac), ("", "", "", [0; 6]));
    assert_eq!(seen, [(gate, Kind::Button as u8, "Brama".into())]);
    let (_, state) = web(&mut r, &mut g, 2, Op::State, &[]).unwrap();
    assert_eq!(state[..6], [1, gate, 0, 0, 0, 0]);
    let on = press(&r, gate, msg::PRESS);
    assert_eq!(web(&mut r, &mut g, 3, Op::Set, &on).unwrap().0, 0);
    assert_eq!(r.node.platform.pins[0], OUT_LOW);
    // Everything else is closed, whatever may be added later.
    r.node.platform.saved = None;
    let before = (r.node.platform.pins, r.node.platform.light, r.node.platform.writes);
    let mut id = 10;
    for op in 0..=255 {
        if ![Op::Info as u8, Op::State as u8, Op::Set as u8].contains(&op) {
            id += 1;
            let mut p = web_packet(&mut g, id, Op::Info, &link);
            // The same packet with another number of the operation.
            let plain = [&[msg::REQ], &id.to_le_bytes()[..], &[op], &link].concat();
            p.resize(256, 0);
            let n = g.seal(&plain, &mut p).unwrap();
            let mut a = r.node.receive_web(Place::Home, &mut p[..n]).unwrap();
            assert_eq!(g.open(&mut a).unwrap()[9], Status::Unsupported as u8, "{op}");
        }
    }
    for entity in 0..=255 {
        if entity != gate {
            id += 1;
            let other = press(&r, entity, 1);
            assert_eq!(web(&mut r, &mut g, id, Op::Set, &other).unwrap().0, Status::Unsupported as u8, "{entity}");
        }
    }
    assert!(r.node.platform.saved.is_none() && r.node.trial.is_none() && r.node.reboot_at.is_none());
    assert!(before == (r.node.platform.pins, r.node.platform.light, r.node.platform.writes));

    // The owner ends it, and the open page of the guest is worthless at once.
    let mut s = Phone::connect(&mut Phone { keys: Keypair::from_secret([1; 32]), last_id: 5000 }, &mut r);
    let id = device_id(&guest.keys.public);
    assert_eq!(web(&mut r, &mut s, 1, Op::Share, &[0; 4]).unwrap().0, Status::BadRequest as u8);
    assert_eq!(web(&mut r, &mut s, 2, Op::Share, &id).unwrap().0, 0);
    let on = press(&r, gate, msg::PRESS);
    assert!(web(&mut r, &mut g, 900, Op::Set, &on).is_none());
    assert!(guest.try_connect(&mut r, Place::Home).is_none());
    assert!(r.node.platform.saved.as_ref().unwrap().1, "the key is gone from flash");

    // A link goes with its control, and the next control never gets the old number.
    assert_eq!(web(&mut r, &mut s, 3, Op::Share, &share(&guest.keys.public, lamp, "Mama")).unwrap().0, 0);
    assert_eq!(web(&mut r, &mut s, 4, Op::Control, &[lamp]).unwrap().0, 0);
    assert!(r.node.config.shares.is_empty() && r.node.platform.pins[1] == 0);
    let (_, new) = web(&mut r, &mut s, 5, Op::Control, &control(0, PIN_B, false, 0, "Pompa")).unwrap();
    assert!(new[0] != lamp && new[0] != gate);
    let stale = press(&r, lamp, 1);
    web(&mut r, &mut s, 6, Op::Set, &stale);
    assert_eq!(r.node.platform.pins[1], OUT_LOW);
}

/// The control in Apple Home, how many phones are in, the code and the link.
fn in_apple(answer: &(u8, Vec<u8>)) -> (u8, u8, String, String) {
    let mut r = Reader(&answer.1);
    let all = (r.u8().unwrap(), r.u8().unwrap(), r.str().unwrap().into(), r.str().unwrap().into());
    assert!(answer.0 == 0 && r.0.is_empty());
    all
}

#[test]
fn apple_home_gets_one_control_and_only_the_owner_says_which() {
    use watra_hap::{Device, Pairing};
    let (mut r, _, mut s, gate, lamp) = gate_and_lamp();
    let off = (0, 0, String::new(), String::new());
    assert!(in_apple(&web(&mut r, &mut s, 3, Op::Apple, &[]).unwrap()) == off && r.node.apple_service().is_none());
    // A pin, somebody else, and too much.
    for (i, bad) in [&[PIN_A][..], &[199], &[gate, 0]].into_iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 4 + i as u64, Op::Apple, bad).unwrap().0, Status::BadRequest as u8);
    }
    let mut guest = Phone::new(9);
    web(&mut r, &mut s, 7, Op::Share, &share(&guest.keys.public, gate, "Mama")).unwrap();
    let mut g = guest.connect(&mut r);
    for (i, args) in [&[][..], &[gate], &[0]].into_iter().enumerate() {
        assert_eq!(web(&mut r, &mut g, 1 + i as u64, Op::Apple, args).unwrap().0, Status::Unsupported as u8);
    }
    let (id, phones, code, link) = in_apple(&web(&mut r, &mut s, 8, Op::Apple, &[gate]).unwrap());
    assert_eq!((id, phones, code.len(), &link[..7]), (gate, 0, 10, "X-HM://"));
    // Another try is another code.
    assert_ne!(in_apple(&web(&mut r, &mut s, 9, Op::Apple, &[gate]).unwrap()).2, code);
    assert_eq!(r.node.apple_service().unwrap().0, "Brama");

    // A pulse as short as ever. Neither "off" nor a second "on" changes it.
    assert!(r.node.switch(true) && r.node.is_on() && r.node.switch(false) && r.node.switch(true));
    assert_eq!(r.node.platform.pins[..2], [OUT_LOW, OUT_LOW]);
    r.tick(500);
    r.node.poll();
    assert!(!r.node.is_on() && r.node.platform.pins[0] == OUT_HIGH);

    // The first phone needs the code, and then it is gone from the flash too.
    let phone = |admin| vec![Pairing { id: "phone".into(), key: [5; 32], admin }];
    assert!(Device::save(&mut r.node, phone(true)));
    let (config, wiped) = r.node.platform.saved.clone().unwrap();
    assert!(wiped && config.apple.as_ref().is_some_and(|a| a.code.is_empty() && a.pairings == phone(true)));
    let shown = in_apple(&web(&mut r, &mut s, 10, Op::Apple, &[]).unwrap());
    assert_eq!(shown, (gate, 1, String::new(), String::new()));
    let node = Node::new(Fake::default(), config);
    assert!(node.apple.is_some() && node.pairings() == phone(true), "after a restart");
    // Flash that does not work lets nobody in or out.
    r.node.platform.worn = true;
    assert!(!Device::save(&mut r.node, phone(false)) && r.node.pairings() == phone(true));
    assert_eq!(web(&mut r, &mut s, 11, Op::Apple, &[0]).unwrap().0, Status::Failed as u8);
    assert!(r.node.apple.is_some());
    r.node.platform.worn = false;

    // Another control is a new beginning, without the old phones.
    assert_eq!(in_apple(&web(&mut r, &mut s, 12, Op::Apple, &[lamp]).unwrap()).1, 0);
    assert!(r.node.switch(true) && r.node.platform.pins[..2] == [OUT_HIGH, OUT_HIGH] && r.node.switch(false));
    assert_eq!(r.node.platform.pins[1], OUT_LOW);
    // It ends with the last owner, with the control, and with a reset.
    assert!(Device::save(&mut r.node, phone(true)) && Device::save(&mut r.node, vec![]));
    r.node.poll();
    assert!(in_apple(&web(&mut r, &mut s, 13, Op::Apple, &[]).unwrap()) == off && r.node.apple.is_none());
    for (i, op, args) in [(20, Op::Control, vec![lamp]), (30, Op::Reset, vec![])] {
        web(&mut r, &mut s, i, Op::Apple, &[if i == 20 { lamp } else { gate }]).unwrap();
        assert!(r.node.apple.is_some());
        assert_eq!(web(&mut r, &mut s, i + 1, op, &args).unwrap().0, 0);
        r.node.poll();
        assert!(r.node.apple_service().is_none() && r.node.apple.is_none());
    }
}

#[test]
fn refuses_controls_that_make_no_sense() {
    let (mut r, _, mut s, gate, _) = gate_and_lamp();
    let revision = r.node.revision;
    for (i, bad) in [
        control(0, PIN_A, false, 0, "taken"),
        control(0, PIN_START, false, 0, "holds the chip"),
        control(0, 1, false, 0, "a sensor"),
        control(0, 99, false, 0, "nothing"),
        control(199, PIN_B, false, 0, "unknown"),
        // Its links would lead to something else.
        control(gate, PIN_B, false, 0, "another pin"),
        control(gate, PIN_A, false, 99, "short"),
        control(gate, PIN_A, false, 10_001, "long"),
        control(gate, PIN_A, false, 500, ""),
        control(gate, PIN_A, false, 500, &"x".repeat(NAME + 1)),
        [&control(gate, PIN_A, false, 500, "more")[..], &[0]].concat(),
        vec![199],
        vec![],
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(web(&mut r, &mut s, 3 + i as u64, Op::Control, bad).unwrap().0, Status::BadRequest as u8, "{i}");
    }
    assert!(r.node.revision == revision && r.node.platform.pins[..2] == [OUT_HIGH, OUT_LOW]);
    // A change keeps the number, and lets go of a running pulse.
    let on = press(&r, gate, msg::PRESS);
    assert_eq!(web(&mut r, &mut s, 20, Op::Set, &on).unwrap().0, 0);
    let (status, id) = web(&mut r, &mut s, 21, Op::Control, &control(gate, PIN_A, false, 800, "Garaż")).unwrap();
    assert_eq!((status, &id[..], r.node.platform.pins[0]), (0, &[gate][..], OUT_LOW));
    assert!(r.node.revision != revision && r.node.pulses.is_empty());
    // Whoever cannot write it down says so, and nothing changes until it works.
    assert_eq!(web(&mut r, &mut s, 22, Op::Share, &share(&[8; 32], gate, "Mama")).unwrap().0, 0);
    let before = (r.node.config.clone(), r.node.platform.pins, r.node.revision);
    r.node.platform.worn = true;
    let link = device_id(&[8; 32]);
    let changes = [
        (Op::Control, control(gate, PIN_A, true, 900, "Garaż")),
        (Op::Control, vec![gate]),
        (Op::Share, link.to_vec()),
        (Op::Share, share(&[7; 32], gate, "Tata")),
    ];
    for (i, (op, args)) in changes.iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 23 + i as u64, *op, args).unwrap().0, Status::Failed as u8, "{i}");
    }
    assert!(before == (r.node.config.clone(), r.node.platform.pins, r.node.revision));
    r.node.platform.worn = false;
    assert_eq!(web(&mut r, &mut s, 40, Op::Share, &link).unwrap().0, 0);
    assert!(r.node.config.shares.is_empty());
}

#[test]
fn the_most_controls_fit_into_one_answer() {
    let (mut r, mut p) = alone();
    let name = "x".repeat(NAME);
    let control = |id| controls::Control { id, pin: id, inverted: false, pulse_ms: 500, name: name.clone() };
    let share = |n| controls::Share { key: [n; 32], control: 200, name: name.clone() };
    r.node.config.controls = (200..200 + controls::CONTROLS as u8).map(control).collect();
    r.node.config.shares = (0..controls::SHARES as u8).map(share).collect();
    let mut s = p.connect(&mut r);
    for (i, op) in [Op::Controls, Op::Info, Op::State].into_iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 1 + i as u64, op, &[]).unwrap().0, 0);
    }
}

/// An image that is no multiple of a piece or a sector.
fn image() -> Vec<u8> {
    (0..9 * 1024 + 20).map(|i| (i * 7 / 3) as u8).collect()
}

fn head(number: u32, image: &[u8], model: &str) -> Vec<u8> {
    let key = p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap();
    let signed = release::Release::new(number, image).unwrap().encode(model).unwrap();
    release::tests::sign(&key, &signed).to_vec()
}

/// What an answer says: the refusal, the seconds left, the number that runs, the one that comes, and
/// how much of it is here.
type Report = (u8, u16, u32, u32, u32);
const NO_REFUSAL: u8 = 0;

/// Somebody with the PIN who sends updates.
struct Sender {
    phone: Session,
    id: u64,
}

impl Sender {
    fn new() -> (Rig, Self) {
        let (mut r, mut p) = alone();
        let phone = p.connect(&mut r);
        (r, Self { phone, id: 0 })
    }
    fn send(&mut self, r: &mut Rig, step: u8, args: &[&[u8]]) -> Report {
        let args = [&[step][..], &args.concat()].concat();
        self.report(r, &args)
    }
    fn report(&mut self, r: &mut Rig, args: &[u8]) -> Report {
        self.id += 1;
        let (status, answer) = web(r, &mut self.phone, self.id, Op::Update, args).unwrap();
        assert_eq!(status, Status::Ok as u8);
        let mut a = Reader(&answer);
        let left = |a: &mut Reader| a.array().map(u16::from_le_bytes).unwrap();
        let out = (a.u8().unwrap(), left(&mut a), a.u32().unwrap(), a.u32().unwrap(), a.u32().unwrap());
        assert_eq!(a.0.len(), 10);
        out
    }
    fn piece(&mut self, r: &mut Rig, number: u32, offset: usize, piece: &[u8]) -> Report {
        self.send(r, update::WRITE, &[&number.to_le_bytes(), &(offset as u32).to_le_bytes(), piece])
    }
    /// Sends everything from this offset on.
    fn rest(&mut self, r: &mut Rig, number: u32, from: usize, image: &[u8]) {
        for (i, piece) in image[from..].chunks(update::PIECE).enumerate() {
            let at = from + i * update::PIECE;
            assert_eq!(self.piece(r, number, at, piece), (NO_REFUSAL, 0, 3, number, (at + piece.len()) as u32));
        }
    }
}

use msg::update::{self, Refusal};

#[test]
fn new_firmware_starts_only_when_all_of_it_is_there() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    let four = 4u32.to_le_bytes();
    assert_eq!(s.report(&mut r, &[]), (NO_REFUSAL, 0, 3, 0, 0));
    assert_eq!(s.send(&mut r, update::BEGIN, &[&head(4, &image, "fake")]), (NO_REFUSAL, 0, 3, 4, 0));
    s.rest(&mut r, 4, 0, &image[..4096]);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&four]).0, Refusal::Unexpected as u8);

    // The connection breaks, and somebody else goes on: the hub, on the cable.
    r.node.config.hub = Some(r.hub.public);
    let mut hub = r.connect(Link::Usb, 1);
    let begin = [&[update::BEGIN][..], &head(4, &image, "fake")].concat();
    assert_eq!(r.request(Link::Usb, &mut hub, 1, Op::Update, &begin), Status::Ok);
    assert_eq!(s.report(&mut r, &[]), (NO_REFUSAL, 0, 3, 4, 4096));
    s.rest(&mut r, 4, 4096, &image);

    // The boot loader would not start it yet, whatever happens.
    assert_eq!(r.node.platform.image[..4], [0xff; 4]);
    assert_eq!(r.node.platform.image[4..image.len()], image[4..]);
    assert!(r.node.platform.installed.is_none());
    assert_eq!(s.send(&mut r, update::INSTALL, &[&5u32.to_le_bytes()]).0, Refusal::Unexpected as u8);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&four]), (NO_REFUSAL, 0, 3, 0, 0));
    assert_eq!(r.node.platform.image[..image.len()], image);
    assert_eq!(r.node.platform.installed, Some(4));

    // Nobody touches it before the restart, which waits for the answer.
    assert_eq!(s.send(&mut r, update::BEGIN, &[&head(5, &image, "fake")]).0, Refusal::Busy as u8);
    r.node.poll();
    assert!(!r.node.platform.rebooted);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert!(r.node.platform.rebooted);
}

#[test]
fn firmware_that_the_owner_did_not_sign_goes_nowhere() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    let good = head(4, &image, "fake");
    let mut forged = good.clone();
    forged[30] ^= 1;
    let too_big = vec![0; Fake::IMAGE_SIZE as usize + 4];
    for (head, refusal) in [
        (forged, Refusal::NotSigned),
        (head(4, &image, "ESP32-C6"), Refusal::OtherModel),
        (head(3, &image, "fake"), Refusal::Old),
        (head(4, &too_big, "fake"), Refusal::TooBig),
        (head(4, &[], "fake"), Refusal::TooBig),
        (head(4, &image[..5], "fake"), Refusal::TooBig),
        (good[..good.len() - 1].to_vec(), Refusal::Unexpected),
    ] {
        assert_eq!(s.send(&mut r, update::BEGIN, &[&head]), (refusal as u8, 0, 3, 0, 0));
    }
    assert_eq!(s.piece(&mut r, 4, 0, &image[..1024]).0, Refusal::Unexpected as u8);
    assert_eq!(s.piece(&mut r, 0, 0, &image[..1024]).0, Refusal::Unexpected as u8);
    assert_eq!(s.send(&mut r, 99, &[]).0, Refusal::Unexpected as u8);
    assert!(r.node.platform.image.is_empty());

    // Only the right piece fits, and the answer says which one that is.
    s.send(&mut r, update::BEGIN, &[&good]);
    s.rest(&mut r, 4, 0, &image[..2048]);
    let end = u32::MAX as usize;
    for (number, at, len) in
        [(4, 0, 1024), (4, 1024, 1024), (4, 3072, 1024), (4, end, 1024), (4, 2048, 1023), (4, 2048, 0), (5, 2048, 1024)]
    {
        let refused = (Refusal::Unexpected as u8, 0, 3, 4, 2048);
        assert_eq!(s.piece(&mut r, number, at, &image[..len]), refused, "{number} {at} {len}");
    }

    // One changed bit somewhere, and everything has to come again.
    let mut changed = image.clone();
    changed[5000] ^= 1;
    s.rest(&mut r, 4, 2048, &changed);
    let install = |s: &mut Sender, r: &mut Rig| s.send(r, update::INSTALL, &[&4u32.to_le_bytes()]);
    assert_eq!(install(&mut s, &mut r), (Refusal::Damaged as u8, 0, 3, 0, 0));
    assert_eq!(r.node.platform.image[..4], [0xff; 4]);
    assert!(r.node.platform.installed.is_none() && r.node.reboot_at.is_none());
    s.send(&mut r, update::BEGIN, &[&good]);
    s.rest(&mut r, 4, 0, &image);
    assert_eq!(install(&mut s, &mut r).0, NO_REFUSAL);
}

#[test]
fn verification_does_not_activate_the_image_or_authorize_a_replacement() {
    let (mut r, mut s) = Sender::new();
    let mut image = image();
    let four = 4u32.to_le_bytes();
    let header = head(4, &image, "fake");
    let hash = &header[32..64];
    s.send(&mut r, update::BEGIN, &[&header]);
    assert_eq!(s.send(&mut r, update::VERIFY, &[&four, hash]).0, Refusal::Unexpected as u8);
    image[0] ^= 1;
    s.rest(&mut r, 4, 0, &image);
    assert_eq!(s.send(&mut r, update::VERIFY, &[&four, hash]).0, Refusal::Damaged as u8);
    let next = head(4, &image, "fake");
    s.send(&mut r, update::BEGIN, &[&next]);
    s.rest(&mut r, 4, 0, &image);
    let verified = &[&four[..], &next[32..64]];
    assert_eq!(s.send(&mut r, update::VERIFY, verified).0, NO_REFUSAL);
    assert_eq!(s.send(&mut r, update::VERIFY, verified).0, NO_REFUSAL);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&four, hash]).0, Refusal::Unexpected as u8);
    assert_eq!(r.node.platform.image[..4], [0xff; 4]);
    assert!(r.node.platform.installed.is_none() && r.node.reboot_at.is_none());
    assert_eq!(s.send(&mut r, update::INSTALL, verified).0, NO_REFUSAL);
}

#[test]
fn another_release_starts_from_the_beginning() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    s.send(&mut r, update::BEGIN, &[&head(4, &image, "fake")]);
    s.rest(&mut r, 4, 0, &image[..1024]);
    assert_eq!(s.send(&mut r, update::BEGIN, &[&head(5, &image, "fake")]), (NO_REFUSAL, 0, 3, 5, 0));
    // A refused one changes nothing.
    assert_eq!(s.send(&mut r, update::BEGIN, &[&head(2, &image, "fake")]), (Refusal::Old as u8, 0, 3, 5, 0));
    s.rest(&mut r, 5, 0, &image);
}

#[test]
fn an_update_waits_for_the_relay() {
    let (mut r, mut p, mut phone, gate, _) = gate_and_lamp();
    let image = image();
    let press = press(&r, gate, msg::PRESS);
    assert_eq!(web(&mut r, &mut phone, 10, Op::Set, &press).unwrap().0, 0);
    let mut s = Sender { phone: p.connect(&mut r), id: 0 };
    let begin = head(4, &image, "fake");
    assert_eq!(s.send(&mut r, update::BEGIN, &[&begin]).0, Refusal::Busy as u8);
    assert_eq!(s.send(&mut r, update::CONFIRM, &[&3u32.to_le_bytes()]).0, Refusal::Busy as u8);
    assert_eq!(s.report(&mut r, &[]).0, NO_REFUSAL);
    let end = r.node.pulses[0].1 - r.node.platform.now_ms();
    r.tick(end);
    r.node.poll();
    let mut s = Sender { phone: p.connect(&mut r), id: 0 };
    assert_eq!(s.send(&mut r, update::BEGIN, &[&begin]).0, NO_REFUSAL);
}

#[test]
fn flash_that_does_not_work_ends_an_update() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    s.send(&mut r, update::BEGIN, &[&head(4, &image, "fake")]);
    r.node.platform.worn = true;
    assert_eq!(s.piece(&mut r, 4, 0, &image[..1024]), (Refusal::Failed as u8, 0, 3, 4, 0));
    // The same piece again, and now it works.
    r.node.platform.worn = false;
    s.rest(&mut r, 4, 0, &image);
    r.node.platform.worn = true;
    assert_eq!(s.send(&mut r, update::INSTALL, &[&4u32.to_le_bytes()]).0, Refusal::Failed as u8);
    assert!(r.node.reboot_at.is_none());
}

#[test]
fn unproven_firmware_stays_only_when_somebody_says_so() {
    let (mut r, mut s) = Sender::new();
    r.node.on_trial();
    r.tick(1500);
    let all = PROVE_MS.div_ceil(1000) as u16;
    assert_eq!(s.report(&mut r, &[]), (NO_REFUSAL, all - 1, 3, 0, 0));
    // The other place holds the way back.
    assert_eq!(s.send(&mut r, update::BEGIN, &[&head(4, &image(), "fake")]).0, Refusal::OnTrial as u8);
    // For somebody who believes that other firmware runs.
    assert_eq!(s.send(&mut r, update::CONFIRM, &[&4u32.to_le_bytes()]).0, Refusal::Unexpected as u8);
    r.node.platform.worn = true;
    let confirm = |s: &mut Sender, r: &mut Rig| s.send(r, update::CONFIRM, &[&3u32.to_le_bytes()]);
    assert_eq!(confirm(&mut s, &mut r), (Refusal::Failed as u8, all - 1, 3, 0, 0));
    r.node.platform.worn = false;

    // Whoever logged in meanwhile stays logged in.
    let mut other = Phone::new(3);
    other.login(&mut r, Place::Home, PIN).unwrap();
    r.node.platform.saved = None;
    assert_eq!(confirm(&mut s, &mut r), (NO_REFUSAL, 0, 3, 0, 0));
    assert!(r.node.platform.confirmed);
    assert!(r.node.platform.saved.as_ref().is_some_and(|(c, _)| c.phones == r.node.config.phones));
    assert_eq!(confirm(&mut s, &mut r).0, NO_REFUSAL);
    r.tick(PROVE_MS);
    r.node.poll();
    assert!(!r.node.platform.rebooted);
}

#[test]
fn nobody_confirms_what_somebody_has_just_rejected() {
    let (mut r, mut s) = Sender::new();
    r.node.on_trial();
    s.id += 1;
    web(&mut r, &mut s.phone, s.id, Op::Reboot, &[]).unwrap();
    assert_eq!(s.send(&mut r, update::CONFIRM, &[&3u32.to_le_bytes()]).0, Refusal::Busy as u8);
    r.tick(GOODBYE_MS);
    r.node.poll();
    assert!(r.node.platform.rebooted && !r.node.platform.confirmed);
}

#[test]
fn an_online_offer_is_bound_to_the_model_image_and_owner_decision() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    let number = 4u32.to_le_bytes();
    let offer = head(4, &image, "fake");
    let mut bad = offer.clone();
    bad[100] ^= 1;
    for invalid in [bad, head(4, &image, "other"), head(3, &image, "fake")] {
        r.node.platform.download.push_back(invalid);
        assert_eq!(s.send(&mut r, update::CHECK, &[]).0, 0);
        r.node.poll();
        assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&number]).0, Refusal::Unexpected as u8);
    }
    assert_eq!(s.send(&mut r, update::DAILY, &[&[2]]).0, Refusal::Unexpected as u8);
    assert!(!r.node.config.daily);
    r.node.platform.download.push_back(offer.clone());
    r.node.poll();
    assert_eq!(r.node.platform.download.len(), 1);
    assert_eq!(s.send(&mut r, update::CHECK, &[]).0, 0);
    r.node.poll();
    assert!(r.node.platform.image.is_empty());
    assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&5u32.to_le_bytes()]).0, Refusal::Unexpected as u8);
    r.node.platform.download.push_back(head(4, &[1; 16], "fake"));
    assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&number]).0, 0);
    r.node.poll();
    assert!(r.node.platform.image.is_empty());
    r.node.platform.download.push_back(offer);
    r.node.platform.download.extend(image.chunks(update::PIECE).map(<[u8]>::to_vec));
    assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&number]).0, 0);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&number]).0, Refusal::Busy as u8);
    while !r.node.platform.download.is_empty() {
        r.node.poll();
    }
    assert_eq!(r.node.platform.installed, None);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&number]).0, 0);
    assert_eq!(r.node.platform.installed, Some(4));
    assert_eq!(&r.node.platform.image[..image.len()], image);
}

#[test]
fn download_memory_error_allows_a_verified_file_in_the_same_session() {
    let (mut r, mut s) = Sender::new();
    let image = image();
    let offer = head(4, &image, "fake");
    let number = 4u32.to_le_bytes();
    r.node.platform.download.push_back(offer.clone());
    assert_eq!(s.send(&mut r, update::CHECK, &[]).0, 0);
    r.node.poll();
    assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&number]).0, 0);
    r.node.platform.download.push_back(offer.clone());
    r.node.platform.download.push_back(image[..update::PIECE].to_vec());
    r.node.poll();
    r.node.poll();
    r.node.platform.download_error = Some(NoDownload::Memory);
    r.node.poll();
    s.id += 1;
    let (_, report) = web(&mut r, &mut s.phone, s.id, Op::Update, &[]).unwrap();
    assert_eq!(report[16], 9);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&number]).0, Refusal::Unexpected as u8);
    let mut bad = offer.clone();
    bad[100] ^= 1;
    assert_eq!(s.send(&mut r, update::BEGIN, &[&bad]).0, Refusal::NotSigned as u8);
    assert_eq!(s.send(&mut r, update::BEGIN, &[&offer]).0, 0);
    s.rest(&mut r, 4, 0, &image);
    let hash = &offer[32..64];
    assert_eq!(s.send(&mut r, update::VERIFY, &[&number, hash]).0, 0);
    assert_eq!(r.node.platform.installed, None);
    assert_eq!(s.send(&mut r, update::INSTALL, &[&number, hash]).0, 0);
    assert_eq!(r.node.platform.installed, Some(4));
}

#[test]
fn interrupted_download_retries_once_and_keeps_only_the_signed_image() {
    let image = image();
    let offer = head(4, &image, "fake");
    let number = 4u32.to_le_bytes();
    for case in ["resume", "changed", "interrupted", "damaged", "offline"] {
        let (mut r, mut s) = Sender::new();
        r.node.platform.download.push_back(offer.clone());
        assert_eq!(s.send(&mut r, update::CHECK, &[]).0, 0);
        r.node.poll();
        assert_eq!(s.send(&mut r, update::DOWNLOAD, &[&number]).0, 0);
        r.node.platform.download.push_back(offer.clone());
        r.node.platform.download.push_back(image[..update::PIECE].to_vec());
        r.node.poll();
        r.node.poll();
        r.node.poll(); // Empty queue simulates a dropped connection.
        assert_eq!(s.send(&mut r, update::INSTALL, &[&number]).0, Refusal::Busy as u8);
        r.node.platform.net = Some(network(NetState::Connecting, ""));
        r.tick(5_000);
        r.node.poll();
        assert_eq!(s.report(&mut r, &[]).4, update::PIECE as u32);
        if case == "offline" {
            r.tick(25_000);
            r.node.poll();
            assert!(!r.node.online.active());
            assert!(r.node.transfer.is_none());
            continue;
        }
        r.node.platform.net = Some(network(NetState::Online, ""));
        let header = if case == "changed" { head(4, &[1; 16], "fake") } else { offer.clone() };
        r.node.platform.download.push_back(header);
        r.node.poll();
        if case == "interrupted" {
            r.node.poll();
        } else if case != "changed" {
            let mut replay = image.clone();
            // The first piece is already in flash. Rewriting or hashing it again would fail INSTALL.
            replay[0] ^= 1;
            if case == "damaged" {
                replay[update::PIECE] ^= 1;
            }
            for piece in replay.chunks(update::PIECE) {
                r.node.platform.download.push_back(piece.to_vec());
                r.node.poll();
            }
        }
        let refusal = s.send(&mut r, update::INSTALL, &[&number]).0;
        match case {
            "resume" => {
                assert_eq!(refusal, 0);
                assert_eq!(&r.node.platform.image[..image.len()], image);
            }
            "damaged" => assert_eq!(refusal, Refusal::Damaged as u8),
            _ => assert_eq!(refusal, Refusal::Unexpected as u8),
        }
        assert_eq!(r.node.platform.installed, (case == "resume").then_some(4));
    }
}

#[test]
fn no_release_yet_is_something_else_than_no_answer() {
    let (mut r, mut s) = Sender::new();
    let mut check = |answers: &[Vec<u8>], step: u8, args: &[&[u8]]| {
        r.node.platform.download.extend(answers.iter().cloned());
        assert_eq!(s.send(&mut r, step, args).0, 0);
        r.node.poll();
        s.id += 1;
        let (_, report) = web(&mut r, &mut s.phone, s.id, Op::Update, &[]).unwrap();
        // State and number, behind the report and the daily checks.
        (report[16], report[17])
    };
    assert_eq!(check(&[vec![]], update::CHECK, &[]), (8, 0));
    assert_eq!(check(&[], update::CHECK, &[]), (7, 0));
    assert_eq!(check(&[head(4, &image(), "fake")], update::CHECK, &[]), (3, 4));
    // It was offered a moment ago, so now something is wrong.
    assert_eq!(check(&[vec![]], update::DOWNLOAD, &[&4u32.to_le_bytes()]).0, 7);
    assert_eq!(check(&[vec![]], update::CHECK, &[]), (8, 0));
}

#[test]
fn daily_checks_are_opt_in_and_never_request_the_image() {
    let mut offline = Rig::new();
    let offer = head(4, &image(), "fake");
    offline.node.platform.download.push_back(offer.clone());
    offline.tick(90_000_000);
    offline.node.poll();
    assert_eq!(offline.node.platform.download.len(), 1);
    let (mut r, mut s) = Sender::new();
    r.node.platform.download.extend([offer.clone(), offer]);
    assert_eq!(s.send(&mut r, update::DAILY, &[&[1]]).0, 0);
    assert!(r.node.platform.saved.as_ref().unwrap().0.daily);
    r.node.poll();
    r.tick(320_000);
    r.node.poll();
    assert_eq!(r.node.platform.download.len(), 1);
    r.tick(86_399_999);
    r.node.poll();
    assert_eq!(r.node.platform.download.len(), 1);
    r.tick(260_000);
    r.node.poll();
    assert!(r.node.platform.download.is_empty());
    assert!(r.node.platform.image.is_empty());
    assert!(r.node.platform.installed.is_none());
}
