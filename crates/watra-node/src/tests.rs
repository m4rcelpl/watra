use super::*;
use core::cell::Cell;
use watra_proto::noise::Initiator;

const ENTITIES: [Entity; 3] = [
    Entity { id: 1, kind: Kind::Sensor as u8, unit: 0, flags: 0, name: "t" },
    Entity { id: 2, kind: Kind::Light as u8, unit: 0, flags: 0, name: "l" },
    Entity { id: msg::POWER_SAVE, kind: Kind::Switch as u8, unit: 0, flags: 0, name: "p" },
];

#[derive(Default)]
struct Fake {
    now: Cell<u64>,
    rng: u8,
    sent: Vec<(Link, Vec<u8>)>,
    saved: Option<(Config, bool)>,
    light: i32,
    writes: u32,
    rebooted: bool,
    slept: u32,
}

impl Platform for Fake {
    const MODEL: &'static str = "fake";
    const FIRMWARE: &'static str = "0";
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
    fn save(&mut self, config: &Config, wipe: bool) {
        self.saved = Some((config.clone(), wipe));
    }
    fn reboot(&mut self) {
        self.rebooted = true;
    }
    fn sleep(&mut self, seconds: u32) {
        self.slept = seconds;
    }
    fn entities(&self) -> &'static [Entity<'static>] {
        &ENTITIES
    }
    fn read(&mut self, entity: u8) -> i32 {
        if entity == 2 { self.light } else { 20 }
    }
    fn write(&mut self, _: u8, value: i32) -> Status {
        self.light = value;
        self.writes += 1;
        Status::Ok
    }
    fn identify(&mut self) {}
    fn net(&self) -> Net {
        Net { state: NetState::Off, ip: [0; 4], ssid: String::new(), detail: String::new() }
    }
    fn wifi_apply(&mut self, _: Option<&Wifi>) {}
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
            [stamp as u8 + 100; 32],
            &link.prologue(),
            &stamp.to_le_bytes(),
            &mut out[5..],
        )
        .unwrap();
        (i, out)
    }
    fn connect(&mut self, link: Link, stamp: u64) -> Session {
        let (i, mut m) = self.hello(link, stamp, stamp as u32);
        assert!(self.node.receive(link, &mut m));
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
        let mut p = vec![0; 256];
        let n = s.seal(&plain, &mut p).unwrap();
        assert!(self.node.receive(link, &mut p[..n]));
        let (_, mut a) = self.node.platform.sent.pop().unwrap();
        let a = s.open(&mut a).unwrap();
        assert_eq!((a[0], &a[1..9]), (msg::RESP, &id.to_le_bytes()[..]));
        [Status::Ok, Status::BadRequest, Status::Unsupported, Status::Stale][a[9] as usize]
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
    assert!(r.node.receive(Link::Wifi, &mut m.clone()));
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

    assert_eq!(r.request(Link::Ble, &mut s, 2, Op::Set, &switch(1)), Status::Ok);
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
    r.tick(REPORT_MS - 1);
    assert!(!says_goodbye(&mut r, Link::Wifi, &mut s));
    assert_eq!(r.request(Link::Wifi, &mut s, 4, Op::Set, &switch(0)), Status::Ok);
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
}
