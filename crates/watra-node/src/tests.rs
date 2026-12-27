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
        Net {
            state: NetState::Off,
            ip: [0; 4],
            ssid: String::new(),
            detail: String::new(),
            tunnel: TunnelState::Off,
            tunnel_detail: String::new(),
        }
    }
    fn wifi_apply(&mut self, _: Option<&Wifi>) {}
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

/// A browser with the key that the hub gave it.
struct Browser {
    keys: Keypair,
    last_id: u32,
}

impl Browser {
    fn new(r: &mut Rig, hub: &mut Session, id: u64) -> Self {
        let keys = Keypair::from_secret([id as u8 + 50; 32]);
        assert_eq!(r.request(Link::Usb, hub, id, Op::WebKey, &keys.public), Status::Ok);
        Self { keys, last_id: 0 }
    }
    fn hello(&mut self, r: &Rig, prologue: &[u8]) -> (Initiator, Vec<u8>) {
        self.last_id += 1;
        let mut out = vec![0; 5 + noise::OVERHEAD];
        out[0] = packet::HELLO;
        out[1..5].copy_from_slice(&self.last_id.to_le_bytes());
        let fresh = [self.last_id as u8 + 150; 32];
        let device = &r.node.keys.public;
        (Initiator::start(&self.keys, device, fresh, prologue, &[], &mut out[5..]).unwrap().0, out)
    }
    fn connect(&mut self, r: &mut Rig) -> Session {
        r.tick(HELLO_INTERVAL_MS);
        let (i, mut m) = self.hello(r, &watra_proto::WEB_PROLOGUE);
        let mut a = r.node.receive_web(false, &mut m).unwrap();
        Session::new(self.last_id, i.finish(&mut a[5..]).unwrap().0)
    }
}

fn web_packet(s: &mut Session, id: u64, op: Op, args: &[u8]) -> Vec<u8> {
    let mut p = vec![0; 256];
    let n = s.seal(&[&[msg::REQ], &id.to_le_bytes()[..], &[op as u8], args].concat(), &mut p).unwrap();
    p.truncate(n);
    p
}
fn web(r: &mut Rig, s: &mut Session, id: u64, op: Op, args: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut a = r.node.receive_web(false, &mut web_packet(s, id, op, args))?;
    let a = s.open(&mut a).unwrap();
    assert_eq!((a[0], &a[1..9]), (msg::RESP, &id.to_le_bytes()[..]));
    Some((a[9], a[10..].to_vec()))
}
const LIGHT: [u8; 5] = [2, 9, 0, 0, 0];

#[test]
fn a_browser_reads_and_switches_but_changes_no_settings() {
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    let mut b = Browser::new(&mut r, &mut hub, 1);
    let mut s = b.connect(&mut r);
    assert_eq!(web(&mut r, &mut s, 1, Op::Set, &LIGHT), Some((0, vec![])));
    let (_, state) = web(&mut r, &mut s, 2, Op::State, &[]).unwrap();
    assert_eq!(state, [3, 1, 20, 0, 0, 0, 2, 9, 0, 0, 0, msg::POWER_SAVE, 0, 0, 0, 0]);
    assert_eq!(web(&mut r, &mut s, 3, Op::Info, &[]).unwrap().0, 0);
    r.node.platform.saved = None;
    let forbidden = [Op::Rename, Op::WifiScan, Op::WifiSet, Op::WifiClear, Op::Reboot, Op::Unpair, Op::WebKey];
    for (i, op) in forbidden.into_iter().enumerate() {
        assert_eq!(web(&mut r, &mut s, 4 + i as u64, op, b"\x01a\x00").unwrap().0, Status::Unsupported as u8);
    }
    let saving = [msg::POWER_SAVE, 1, 0, 0, 0];
    assert_eq!(web(&mut r, &mut s, 20, Op::Set, &saving).unwrap().0, Status::Unsupported as u8);
    assert!(r.node.platform.saved.is_none() && r.node.reboot_at.is_none());
    // The hub's own numbers of requests are not touched.
    assert_eq!(r.request(Link::Usb, &mut hub, 2, Op::Identify, &[]), Status::Ok);
}

#[test]
fn the_panel_needs_the_current_key() {
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    let mut stranger = Browser { keys: Keypair::from_secret([1; 32]), last_id: 0 };
    let refused = |r: &mut Rig, b: &mut Browser, prologue: &[u8]| {
        r.tick(HELLO_INTERVAL_MS);
        let (_, mut m) = b.hello(r, prologue);
        r.node.receive_web(false, &mut m).is_none()
    };
    let web_only = watra_proto::WEB_PROLOGUE;
    assert!(!r.node.has_web() && refused(&mut r, &mut stranger, &web_only));
    let mut old = Browser::new(&mut r, &mut hub, 1);
    assert!(r.node.has_web() && refused(&mut r, &mut stranger, &web_only));
    // The key of a browser opens no other link, and the one of the hub not the panel.
    assert!(refused(&mut r, &mut old, &Link::Wifi.prologue()));
    let mut hub_key = Browser { keys: r.hub.clone(), last_id: 0 };
    assert!(refused(&mut r, &mut hub_key, &web_only));
    let (_, mut m) = old.hello(&r, &Link::Wifi.prologue());
    assert!(!r.node.receive(Link::Wifi, &mut m));

    // A new link takes the access away from the old one, in the middle of a session.
    let mut s = old.connect(&mut r);
    assert!(web(&mut r, &mut s, 1, Op::Set, &LIGHT).is_some());
    let mut new = Browser::new(&mut r, &mut hub, 2);
    assert!(web(&mut r, &mut s, 2, Op::Set, &LIGHT).is_none());
    assert!(refused(&mut r, &mut old, &web_only));
    let mut s = new.connect(&mut r);
    assert!(web(&mut r, &mut s, 1, Op::Set, &LIGHT).is_some());
    assert_eq!(r.request(Link::Usb, &mut hub, 3, Op::WebKey, &[1, 2]), Status::BadRequest);
    assert_eq!(r.request(Link::Usb, &mut hub, 4, Op::WebKey, &[]), Status::Ok);
    assert!(!r.node.has_web() && web(&mut r, &mut s, 2, Op::Set, &LIGHT).is_none());
}

#[test]
fn web_commands_cannot_be_repeated_or_held_back() {
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    let mut b = Browser::new(&mut r, &mut hub, 1);
    let mut s = b.connect(&mut r);
    let once = web_packet(&mut s, 1, Op::Set, &LIGHT);
    assert!(r.node.receive_web(false, &mut once.clone()).is_some());
    assert!(r.node.receive_web(false, &mut once.clone()).is_none());
    // Overtaken by a later request: too old.
    let late = web_packet(&mut s, 2, Op::Set, &LIGHT);
    assert!(web(&mut r, &mut s, 3, Op::State, &[]).is_some());
    r.node.receive_web(false, &mut late.clone());
    assert_eq!(r.node.platform.writes, 1);
    // The browser gave up and left, somebody delivers its command later.
    let held = web_packet(&mut s, 4, Op::Set, &LIGHT);
    r.tick(web::QUIET_MS);
    assert!(r.node.receive_web(false, &mut held.clone()).is_none());
    assert_eq!(r.node.platform.writes, 1);

    // A recorded hello gets an answer that nobody can use, and disturbs no session.
    let mut s = b.connect(&mut r);
    assert!(web(&mut r, &mut s, 1, Op::State, &[]).is_some());
    let (_, m) = b.hello(&r, &watra_proto::WEB_PROLOGUE);
    for _ in 0..10 {
        r.tick(HELLO_INTERVAL_MS);
        assert!(r.node.receive_web(false, &mut m.clone()).is_some());
        assert!(r.node.receive_web(false, &mut m.clone()).is_none(), "not faster than that");
    }
    assert!(web(&mut r, &mut s, 2, Op::State, &[]).is_some());
}

#[test]
fn several_browsers_share_the_key() {
    let mut r = Rig::paired();
    let mut hub = r.connect(Link::Usb, 1);
    let mut b = Browser::new(&mut r, &mut hub, 1);
    let mut all: Vec<Session> = (0..5).map(|_| b.connect(&mut r)).collect();
    assert!(web(&mut r, &mut all[4], 1, Op::State, &[]).is_some());
    let mut four: Vec<Session> = (0..4)
        .map(|_| {
            let mut s = b.connect(&mut r);
            assert!(web(&mut r, &mut s, 1, Op::State, &[]).is_some());
            s
        })
        .collect();
    // The one that was quiet for the longest time had to go. It can come back.
    assert!(web(&mut r, &mut all[4], 2, Op::State, &[]).is_none());
    for s in &mut four {
        assert!(web(&mut r, s, 2, Op::State, &[]).is_some());
    }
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
    r.node.config.web = Some([3; 32]);
    for kind in 0..=255u8 {
        for len in [0, 1, 4, 5, 12, 30, 61, 100] {
            assert!(r.node.receive_web(false, &mut vec![kind; len]).is_none());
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
        r.node.execute(Op::Tunnel as u8, &mut Reader(args), &mut Writer::new(&mut out))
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
    assert_eq!(r.node.execute(Op::Tunnel as u8, &mut Reader(&[]), &mut Writer::new(&mut out)), Ok(Status::Ok));
    assert!(r.node.config.tunnel.is_none());
}
