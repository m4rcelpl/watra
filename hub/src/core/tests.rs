//! The real hub against the real device logic, over fake cables.

use super::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::sync_channel,
    },
    thread,
};
use watra_node::{Node, Platform};
use watra_proto::Link;
use watra_sim::Sim;

const PEER: BleId = [9; 16];

struct Rig {
    hub: Arc<Hub>,
    node: Arc<Mutex<Node<Sim>>>,
    /// Packets vanish on the cable while this is set, but it looks connected.
    cut: Arc<AtomicBool>,
    port: Arc<AtomicU64>,
    usb: SyncSender<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("watra-core-{name}-{}", std::process::id()));
        let hub = Arc::new(Hub::new(Store::open(&dir).unwrap()).unwrap());
        let node = Arc::new(Mutex::new(Sim::node("")));
        let (cut, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (usb_tx, usb_rx) = sync_channel::<Vec<u8>>(64);
        let (ble_tx, ble_rx) = channel();
        let port = Arc::new(AtomicU64::new(hub.port_opened("test", usb_tx.clone())));
        hub.set_ble(Some(ble_tx), "on");

        let (h, n, c, s, usb) = (hub.clone(), node.clone(), cut.clone(), stop.clone(), port.clone());
        thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                let out = {
                    let mut n = n.lock().unwrap();
                    while let Ok(mut p) = usb_rx.try_recv() {
                        if !c.load(Ordering::Relaxed) {
                            n.receive(Link::Usb, &mut p);
                        }
                    }
                    while let Ok(command) = ble_rx.try_recv() {
                        match command {
                            BleCommand::Connect(_) => h.ble_ready(PEER),
                            BleCommand::Send(_, mut p) => drop(n.receive(Link::Ble, &mut p)),
                            BleCommand::Disconnect(_) => (),
                        }
                    }
                    n.poll();
                    // An image of nines crashes, and nobody hears that it was installed.
                    if n.platform.image.starts_with(&[9; 4]) {
                        c.store(true, Ordering::Relaxed);
                    }
                    std::mem::take(&mut n.platform.out)
                };
                for (link, mut p) in out {
                    match link {
                        Link::Usb if !c.load(Ordering::Relaxed) => {
                            h.receive(Path::Usb(usb.load(Ordering::Relaxed)), &mut p)
                        }
                        Link::Ble => h.receive(Path::Ble(PEER), &mut p),
                        _ => (),
                    }
                }
                h.tick();
                thread::sleep(Duration::from_millis(2));
            }
        });
        Rig { hub, node, cut, port, usb: usb_tx, stop }
    }

    fn state(&self) -> Json {
        Json::parse(&self.hub.wait(0, Duration::ZERO).unwrap().1).unwrap()
    }
    fn link(&self, n: usize, key: &str) -> bool {
        self.state()
            .get("devices")
            .list()
            .first()
            .is_some_and(|d| d.get("links").list()[n].get(key) == &Json::Bool(true))
    }
    fn until(&self, what: &str, f: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !f(self) {
            assert!(start.elapsed() < Duration::from_secs(12), "waiting for: {what}\n{}", self.state());
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn id(&self) -> String {
        hex(&self.node.lock().unwrap().id())
    }
    fn writes(&self) -> u32 {
        self.node.lock().unwrap().platform.writes
    }
    fn light(&self, value: i32) -> Result<Vec<u8>, String> {
        self.hub.request(&self.id(), Op::Set, [&[2], &value.to_le_bytes()[..]].concat())
    }
    fn port(&self) -> u64 {
        self.port.load(Ordering::Relaxed)
    }
    fn pair(&self) {
        self.until("device on the port", |r| !r.state().get("found").list().is_empty());
        self.hub.pair(self.port()).unwrap();
        self.until("usb", |r| r.link(0, "active"));
    }
}

fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |bits: u32, n: usize| DIGITS[(bits >> (18 - 6 * n) & 63) as usize] as char;
    data.chunks(3)
        .flat_map(|c| {
            let bits = c.iter().chain(&[0; 2]).take(3).fold(0, |bits, b| bits << 8 | u32::from(*b));
            (0..=c.len()).map(move |n| digit(bits, n))
        })
        .collect()
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(self.hub.lock().store.path(""));
    }
}

#[test]
fn numbers_grow_with_time_even_when_the_clock_is_set_back() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let mut clock = Clock { last: 0, said: (0, start) };
    // Many numbers at once are all different, and do not push the clock ahead for good.
    assert_eq!([(); 4].map(|()| clock.next(50_000, start)), [50_000, 50_001, 50_002, 50_003]);
    assert_eq!(clock.next(60_000, after(10_000)), 60_000);
    // Set back by half a minute, then forward.
    assert_eq!(clock.next(31_000, after(11_000)), 61_000);
    assert_eq!(clock.next(90_000, after(12_000)), 90_000);
}

#[test]
fn requests_survive_the_loss_of_a_link() {
    let r = Rig::new("failover");
    r.pair();
    assert!(r.state().get("found").list().is_empty());
    r.hub.ble_found(PEER, &format!("Watra-{}", r.id()));
    r.until("bluetooth in reserve", |r| r.link(2, "up") && r.link(0, "active"));
    r.light(1).unwrap();
    assert_eq!(r.writes(), 1);

    // The cable goes silent without being unplugged. The next request must still work, fast.
    r.cut.store(true, Ordering::Relaxed);
    let start = Instant::now();
    r.light(2).unwrap();
    assert!(start.elapsed() < Duration::from_millis(1200), "{:?}", start.elapsed());
    assert_eq!(r.writes(), 2);

    // The hub notices and switches. Then the cable comes back and is preferred again.
    r.until("bluetooth active", |r| r.link(2, "active"));
    r.cut.store(false, Ordering::Relaxed);
    r.until("usb active again", |r| r.link(0, "active"));
    r.light(3).unwrap();
    assert_eq!(r.writes(), 3);

    r.hub.port_closed(r.port());
    assert!(r.link(2, "active"));
    r.light(4).unwrap();
    r.hub.ble_gone(PEER);
    assert_eq!(r.light(5), Err("offline".into()));
    assert_eq!(r.writes(), 4);
}

/// A hub with one device and nobody on the other end.
fn alone(name: &str) -> (Hub, Keypair) {
    let dir = std::env::temp_dir().join(format!("watra-core-{name}-{}", std::process::id()));
    let hub = Hub::new(Store::open(&dir).unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let device = Keypair::from_secret([5; 32]);
    hub.lock().devices.push(Device::new(Saved { public: device.public, name: String::new(), ip: None }));
    (hub, device)
}

fn session() -> Session {
    Session::new(1, noise::Keys { send: [1; 32], recv: [2; 32], hash: [3; 32] })
}

#[test]
fn another_peer_does_not_replace_the_real_device() {
    let (hub, device) = alone("peers");
    let (tx, rx) = channel();
    hub.set_ble(Some(tx), "on");
    let name = format!("Watra-{}", hex(&device_id(&device.public)));
    let path = |hub: &Hub| hub.lock().devices[0].links[Link::Ble as usize].path.clone();
    let (real, fake) = ([1; 16], [2; 16]);
    hub.ble_found(real, &name);
    hub.ble_found(fake, &name);
    hub.ble_ready(real);
    hub.lock().devices[0].links[Link::Ble as usize].session = Some(session());
    let _ = rx.try_iter().count();
    hub.ble_ready(fake);
    assert!(path(&hub) == Some(Path::Ble(real)));
    assert!(matches!(rx.try_recv(), Ok(BleCommand::Disconnect(p)) if p == fake));
    hub.ble_found(fake, &name);
    assert!(rx.try_recv().is_err(), "not even asked");
    // Names of devices that went away are not kept.
    hub.ble_gone(fake);
    hub.ble_gone(real);
    assert!(hub.lock().ble_names.is_empty() && path(&hub).is_none());
}

#[test]
fn a_forged_answer_does_not_end_the_handshake() {
    let (hub, device) = alone("forged");
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ours = udp.local_addr().unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    {
        let mut i = hub.lock();
        i.udp = Some(UdpSocket::bind("127.0.0.1:0").unwrap());
        i.devices[0].links[Link::Wifi as usize].path = Some(Path::Udp(ours));
    }
    hub.tick();
    let mut hello = [0; MAX_PACKET];
    let (n, _) = udp.recv_from(&mut hello).unwrap();
    assert_eq!(hello[0], packet::HELLO);
    let up = || hub.lock().devices[0].links[Link::Wifi as usize].session.is_some();
    let mut forged = [&[packet::ANSWER], &hello[1..5], &[7; noise::OVERHEAD][..]].concat();
    hub.receive(Path::Udp(ours), &mut forged);
    assert!(!up());
    let public = hub.lock().keys.public;
    let (r, _) = noise::Responder::read(&device, &public, &Link::Wifi.prologue(), &mut hello[5..n].to_vec()).unwrap();
    let mut answer = vec![0; 5 + noise::OVERHEAD];
    answer[0] = packet::ANSWER;
    answer[1..5].copy_from_slice(&hello[1..5]);
    r.answer([9; 32], &[], &mut answer[5..]).unwrap();
    hub.receive(Path::Udp(ours), &mut answer);
    assert!(up());
    // When the device is silent for too long, it may have another address.
    hub.lock().devices[0].links[Link::Wifi as usize].last_rx = Some(Instant::now() - LINK_TIMEOUT);
    hub.tick();
    let i = hub.lock();
    assert!(i.devices[0].links[Link::Wifi as usize].path.is_none());
}

#[test]
fn a_request_that_waited_too_long_is_not_sent() {
    let (hub, _) = alone("late");
    let mut i = hub.lock();
    let Inner { devices, clock, .. } = &mut *i;
    let d = &mut devices[0];
    d.links[Link::Wifi as usize].session = Some(session());
    let (tx, rx) = channel();
    let mut ask = |age: Duration, reply: Option<Sender<Result<Vec<u8>, String>>>| {
        d.queue.push_back(Request { op: Op::Set, args: vec![1], reply, since: Instant::now() - age });
    };
    ask(PATIENCE + Duration::from_millis(1), Some(tx.clone()));
    // What the hub wants by itself can wait.
    ask(PATIENCE * 2, None);
    ask(Duration::ZERO, Some(tx));
    let none = Outputs { ports: &[], udp: &None, ble: &None };
    d.requests(clock, &none);
    assert_eq!(rx.try_recv(), Ok(Err("timeout".into())));
    assert!(rx.try_recv().is_err() && d.in_flight.as_ref().unwrap().request.reply.is_none());
    d.in_flight = None;
    d.requests(clock, &none);
    assert!(d.in_flight.as_ref().unwrap().request.reply.is_some() && d.queue.is_empty());
}

#[test]
fn a_quick_restart_does_not_freeze_the_values() {
    let r = Rig::new("restart");
    r.pair();
    r.hub.ble_found(PEER, &format!("Watra-{}", r.id()));
    r.until("bluetooth in reserve", |r| r.link(2, "up"));
    // Every change is one more numbered report, so the device is far ahead of a fresh one.
    for value in 1..=30 {
        r.light(value).unwrap();
    }
    let light = |r: &Rig| r.hub.lock().devices[0].values.get(&2).copied();
    r.until("light on", |r| light(r) == Some(30));

    // Back before the hub notices that Bluetooth is gone: only the cable starts again.
    {
        let mut node = r.node.lock().unwrap();
        *node = Sim::start(node.platform.saved.clone().unwrap());
        r.hub.port_closed(r.port());
        r.port.store(r.hub.port_opened("test", r.usb.clone()), Ordering::Relaxed);
    }
    r.until("light off after the restart", |r| light(r) == Some(0));
}

#[test]
fn a_sleeping_device_is_not_lost_and_can_be_kept_awake() {
    let r = Rig::new("sleep");
    r.pair();
    let id = r.id();
    let set = |on: i32| r.hub.request(&id, Op::Set, [&[msg::POWER_SAVE][..], &on.to_le_bytes()].concat());
    let wakes = |r: &Rig| r.hub.lock().devices[0].wakes;
    let value = |r: &Rig, id| r.hub.lock().devices[0].values.get(&id).copied();
    r.until("description", |r| !r.hub.lock().devices[0].entities.is_empty());
    r.light(5).unwrap();
    set(1).unwrap();
    r.until("light on", |r| value(r, 2) == Some(5) && value(r, msg::POWER_SAVE) == Some(1));
    // Not 15 seconds of waiting: the device starts again and only reports.
    let restart = |r: &Rig| {
        let mut node = r.node.lock().unwrap();
        *node = Sim::start(node.platform.saved.clone().unwrap());
        r.hub.port_closed(r.port());
        r.port.store(r.hub.port_opened("test", r.usb.clone()), Ordering::Relaxed);
    };
    restart(&r);
    r.until("asleep", |r| wakes(r).is_some());
    let left = wakes(&r).unwrap() - unix_ms();
    assert!((290_000..=300_000).contains(&left), "{left}");
    assert_eq!(value(&r, 2), Some(0));
    r.until("really asleep", |r| r.node.lock().unwrap().platform.asleep.is_some());
    assert!(r.hub.lock().devices[0].active().is_none());

    // Commands are refused, except the one that ends the sleeping.
    assert_eq!(r.light(1), Err("asleep".into()));
    assert_eq!(set(0), Ok(Vec::new()));
    assert_eq!(r.hub.lock().devices[0].power_save, Some(0));
    restart(&r);
    r.until("told", |r| r.hub.lock().devices[0].power_save.is_none());
    r.until("awake for good", |r| value(r, msg::POWER_SAVE) == Some(0) && wakes(r).is_none());
    assert_eq!(r.light(1), Ok(Vec::new()));
}

#[test]
fn pairs_names_and_forgets() {
    let r = Rig::new("pairing");
    // A stranger in the air is not contacted.
    r.hub.ble_found(PEER, "Watra-00000000");
    r.pair();
    assert_eq!(r.hub.pair(r.port()), Err("already_paired".into()));
    r.hub.rename(&r.id(), "Kuchnia").unwrap();
    let saved = r.hub.lock().store.devices().unwrap();
    assert_eq!((saved.len(), saved[0].name.as_str()), (1, "Kuchnia"));
    assert_eq!(r.hub.forget(&r.id()), Ok(true));
    assert!(r.hub.lock().store.devices().unwrap().is_empty());
    r.until("device erased itself", |r| r.node.lock().unwrap().platform.rebooted);
}

#[test]
fn sets_the_pin_and_the_network_and_resets() {
    let r = Rig::new("settings");
    r.pair();
    let id = r.id();
    let net = |r: &Rig, key: &str| r.state().get("devices").list()[0].get("net").get(key) == &Json::Bool(true);
    assert_eq!(r.hub.texts(&id, Op::Pin, &["123456"]), Err("bad_request".into()));
    r.hub.texts(&id, Op::Pin, &["garaz7"]).unwrap();
    r.hub.texts(&id, Op::Bluetooth, &["stara-brama"]).unwrap();
    r.until("panel and bluetooth on", |r| net(r, "web") && net(r, "bluetooth"));
    r.hub.texts(&id, Op::Pin, &[""]).unwrap();
    r.until("panel off", |r| !net(r, "web"));

    let saved = |r: &Rig| r.node.lock().unwrap().platform.saved.clone().unwrap().wifi.map(|w| w.ssid);
    assert_eq!(r.hub.try_wifi(&id, "Dom", "dobre-haslo"), Ok(None));
    assert_eq!(saved(&r).as_deref(), Some("Dom"));
    assert_eq!(r.hub.try_wifi(&id, watra_sim::NETWORK, "zle-haslo"), Ok(Some("AuthenticationExpired".into())));
    assert_eq!(saved(&r).as_deref(), Some("Dom"), "a network that does not work changes nothing");

    r.hub.reset(&id).unwrap();
    assert!(r.hub.lock().store.devices().unwrap().is_empty());
    let fresh = r.node.lock().unwrap().platform.saved.clone().unwrap();
    assert!(fresh.hub.is_none() && fresh.wifi.is_none());
}

#[test]
fn makes_a_button_and_shares_it() {
    let r = Rig::new("controls");
    r.pair();
    let id = r.id();
    let value = |r: &Rig, entity: u8| {
        let state = r.state();
        let all = state.get("devices").list()[0].get("entities").list();
        all.iter().find(|e| e.get("id").int() == Some(entity)).map(|e| e.get("value").int::<i32>())
    };
    // Pin 18 of the simulator, a pulse of 300 ms, and a relay that a low level switches on.
    let gate = [&[0, 118, 1, 44, 1, 5][..], b"Brama"].concat();
    let gate = r.hub.request(&id, Op::Control, gate).unwrap()[0];
    r.until("the hub knows the new entity", |r| value(r, gate) == Some(Some(0)));
    let press = |value: i32| r.hub.request(&id, Op::Set, [&[gate][..], &value.to_le_bytes()].concat());
    // The hub adds the time by itself. This number belongs to a switch.
    assert_eq!(press(1), Err("bad_request".into()));
    assert_eq!(press(msg::PRESS), Ok(Vec::new()));
    r.until("on", |r| value(r, gate) == Some(Some(1)));
    r.until("off by itself", |r| value(r, gate) == Some(Some(0)));

    let link = r.hub.share(&id, gate, "Mama").unwrap();
    assert_eq!(hex(&watra_proto::crypto::device_id(link[32..].try_into().unwrap())), id);
    // It leads to the address at home, so the key works only there.
    assert_eq!(r.node.lock().unwrap().platform.saved.as_ref().unwrap().at_home.len(), 1);
    let known = r.hub.controls(&id).unwrap();
    let first = |key: &str| known.get(key).list()[0].clone();
    assert_eq!((first("controls").get("name").str(), first("controls").get("pulse").int()), (Some("Brama"), Some(300)));
    assert_eq!((first("links").get("name").str(), first("links").get("control").int()), (Some("Mama"), Some(gate)));
    let shown = r.hub.apple(&id, Some(gate)).unwrap();
    assert!(shown.get("link").str().unwrap().starts_with("X-HM://") && shown == r.hub.apple(&id, None).unwrap());
    assert_eq!((shown.get("control").int(), shown.get("code").str().unwrap().len()), (Some(gate), 10));
    r.hub.request(&id, Op::Control, vec![gate]).unwrap();
    r.until("gone", |r| value(r, gate).is_none());
    assert!(r.hub.controls(&id).unwrap().get("links").list().is_empty());
}

#[test]
fn sees_a_board_without_our_firmware_and_lends_its_port() {
    let dir = std::env::temp_dir().join(format!("watra-core-silent-{}", std::process::id()));
    let hub = Arc::new(Hub::new(Store::open(&dir).unwrap()).unwrap());
    let (tx, _rx) = sync_channel(64);
    let port = hub.port_opened("silent", tx);
    let found = |hub: &Hub| Json::parse(&hub.wait(0, Duration::ZERO).unwrap().1).unwrap().get("found").list().to_vec();
    hub.tick();
    assert!(found(&hub).is_empty(), "it may still be starting");
    hub.lock().ports[0].heard -= SILENT;
    hub.tick();
    assert_eq!(found(&hub)[0].get("firmware"), &Json::Bool(false));
    assert_eq!(hub.needs_probe("silent"), Some(port));

    let h = hub.clone();
    let other = thread::spawn(move || {
        while !h.is_flashing("silent") {
            thread::sleep(Duration::from_millis(5));
        }
        // Somebody clicks in another window. That must not end the first one either.
        assert_eq!(h.lend_port(port), Err("busy".into()));
        assert!(h.is_flashing("silent"));
        h.port_closed(port);
    });
    assert_eq!(hub.lend_port(port), Ok("silent".into()));
    other.join().unwrap();
    assert_eq!(found(&hub)[0].get("flashing"), &Json::Bool(true));
    hub.detected("silent".into(), map! { "chip": "esp32c6", "mb": 4 });
    assert!(found(&hub).is_empty());
    let (tx, rx) = sync_channel(64);
    let reopened = hub.port_opened("silent", tx);
    for _ in 0..100 {
        hub.lock().ports[0].asked = None;
        hub.tick();
    }
    assert!(rx.try_recv().is_err(), "never fill a silent board's USB buffer while waiting for the user");
    assert_eq!(hub.needs_probe("silent"), None);
    assert_eq!(found(&hub)[0].get("hardware").get("mb").int::<u32>(), Some(4));
    hub.port_closed(reopened);
    let (tx, _rx) = sync_channel(64);
    let replacement = hub.port_opened("silent", tx);
    hub.lock().ports[0].heard -= SILENT;
    hub.tick();
    assert_eq!(hub.needs_probe("silent"), Some(replacement));
    assert_eq!(hub.lend_port(port), Err("unknown_port".into()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hands_the_token_of_a_tunnel_over() {
    let r = Rig::new("tunnel");
    r.pair();
    let secret = "+/v7".repeat(10) + "+/s";
    let id = "0a0b0c0d-0102-0304-0506-0708090a0b0c";
    let token = base64(format!(r#"{{"a":"00ff","t":"{id}","s":"{secret}="}}"#).as_bytes());
    let command = format!("sudo cloudflared service install {token}==");
    assert_eq!(r.hub.tunnel(&r.id(), "gate.example.com", "nonsense"), Err("wrong_token".into()));
    r.hub.tunnel(&r.id(), " https://Gate.example.com/ ", &command).unwrap();
    let saved = r.node.lock().unwrap().platform.tunnel.0.clone().unwrap();
    assert_eq!(
        (saved.domain.as_str(), saved.account.as_str(), &saved.secret[..]),
        ("gate.example.com", "00ff", &[0xfb; 32][..])
    );
    assert_eq!((saved.id[0], saved.id[15]), (10, 12));
    let domain =
        |r: &Rig| r.state().get("devices").list()[0].get("net").get("tunnel").get("domain").str().map(String::from);
    r.until("domain known", |r| domain(r).as_deref() == Some("gate.example.com"));
    let state = r.state().to_string();
    assert!(!state.contains(&secret) && !state.contains("00ff"), "the hub shows no secrets");
    r.hub.tunnel(&r.id(), "", "").unwrap();
    assert!(r.node.lock().unwrap().platform.tunnel.0.is_none());
}

/// Starts the simulated device again whenever it restarts. Its links go away meanwhile, as with a real
/// one. With `no_wifi` new firmware does not find its network.
fn restarts(r: &Rig, no_wifi: bool) {
    let (hub, node, usb, port, stop) = (r.hub.clone(), r.node.clone(), r.usb.clone(), r.port.clone(), r.stop.clone());
    thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
            let mut n = node.lock().unwrap();
            if !n.platform.rebooted {
                continue;
            }
            let old = std::mem::replace(&mut *n, Sim::node(""));
            *n = old.platform.restart();
            if no_wifi && n.platform.firmware() != "0.1.0" {
                n.platform.net.state = NetState::Failed;
            }
            drop(n);
            hub.port_closed(port.load(Ordering::Relaxed));
            hub.ble_gone(PEER);
            port.store(hub.port_opened("test", usb.clone()), Ordering::Relaxed);
        }
    });
}

/// A directory with releases for the simulated device.
fn releases(name: &str, image: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("watra-releases-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for number in [1, 2] {
        std::fs::write(dir.join(format!("Symulator-{number}.watra")), watra_sim::release(number, image)).unwrap();
    }
    // Not for this device, or not a release.
    for other in ["ESP32-C6-9.watra", "Symulator-x.watra", "Symulator-7.bin", "key.pem"] {
        std::fs::write(dir.join(other), "").unwrap();
    }
    dir
}

impl Rig {
    /// Paired, in a network, and told about the releases.
    fn updatable(name: &str, dir: &std::path::Path) -> (Self, String) {
        let r = Rig::new(name);
        r.pair();
        let id = r.id();
        assert_eq!(r.hub.try_wifi(&id, "Otwarta", ""), Ok(None));
        let (hub, dir) = (Arc::downgrade(&r.hub), dir.to_path_buf());
        thread::spawn(move || hub.upgrade().map(|h| crate::update::watch(&h, &dir)));
        r.until("an offer", |r| r.update().get("offer").int() == Some(2));
        (r, id)
    }
    fn update(&self) -> Json {
        self.state().get("devices").list()[0].get("update").clone()
    }
    fn step(&self) -> String {
        self.update().get("job").get("step").str().unwrap_or_default().into()
    }
}

#[test]
fn updates_the_firmware_even_when_a_link_breaks() {
    // Every piece waits for its second try while the cable is cut, so it is a short one.
    let image: Vec<u8> = (0..16_400u32).map(|i| ((i * i) >> 7) as u8).collect();
    let dir = releases("good", &image);
    let (r, id) = Rig::updatable("update", &dir);
    r.hub.ble_found(PEER, &format!("Watra-{id}"));
    r.until("bluetooth", |r| r.link(2, "up"));
    restarts(&r, false);
    crate::update::start(&r.hub, &dir, &id, 2).unwrap();
    assert_eq!(crate::update::start(&r.hub, &dir, &id, 2), Err("updating".into()));
    let part = |r: &Rig| r.hub.lock().devices[0].job.as_ref().unwrap().received;
    r.until("some of it", |r| part(r) > 4000);
    assert!(part(&r) < image.len() as u32);
    r.cut.store(true, Ordering::Relaxed);
    r.until("the restart", |r| r.step() == "check");
    r.cut.store(false, Ordering::Relaxed);
    r.until("the end", |r| r.step() == "done");
    let update = r.update();
    assert_eq!((update.get("running").int(), update.get("left").int()), (Some(2), Some(0)));
    assert_eq!(update.get("offer"), &Json::Null);
    let node = r.node.lock().unwrap();
    assert_eq!((node.platform.firmware(), &node.platform.saved.as_ref().unwrap().hub.is_some()), ("2", &true));
    drop(node);
    assert_eq!(crate::update::start(&r.hub, &dir, &id, 2), Err("no_release".into()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn firmware_without_its_network_is_not_confirmed() {
    let dir = releases("bad", &[7; 4096]);
    let (r, id) = Rig::updatable("no-network", &dir);
    restarts(&r, true);
    crate::update::start(&r.hub, &dir, &id, 2).unwrap();
    r.until("the new firmware", |r| r.update().get("running").int() == Some(2));
    thread::sleep(Duration::from_secs(3));
    assert_eq!(r.hub.forget(&id), Err("on_trial".into()));
    // It is on the cable and answers, but that is not enough.
    assert!(r.step() == "check" && r.update().get("left").int::<u32>() > Some(500));
    // The end of its 10 minutes.
    r.node.lock().unwrap().platform.rebooted = true;
    r.until("the end", |r| r.step() == "failed");
    assert_eq!(r.update().get("job").get("error").str(), Some("went_back"));
    assert_eq!(r.node.lock().unwrap().platform.firmware(), "0.1.0");
    r.until("the old firmware", |r| r.update().get("offer").int() == Some(2));

    // A person may decide otherwise.
    crate::update::start(&r.hub, &dir, &id, 2).unwrap();
    r.until("the new firmware", |r| r.update().get("running").int() == Some(2));
    crate::update::keep(&r.hub, &id).unwrap();
    r.until("the end", |r| r.step() == "done");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn firmware_that_crashed_does_not_come_a_second_time() {
    let dir = releases("crash", &[9; 4096]);
    let (r, id) = Rig::updatable("crash", &dir);
    crate::update::start(&r.hub, &dir, &id, 2).unwrap();
    r.until("the restart", |r| r.node.lock().unwrap().platform.rebooted);
    let mut n = r.node.lock().unwrap();
    let new = std::mem::replace(&mut *n, Sim::node("")).platform.restart();
    assert_eq!(new.platform.firmware(), "2");
    *n = new.platform.restart();
    drop(n);
    r.hub.port_closed(r.port());
    r.cut.store(false, Ordering::Relaxed);
    r.port.store(r.hub.port_opened("test", r.usb.clone()), Ordering::Relaxed);
    r.until("the end", |r| r.step() == "failed");
    assert_eq!(r.update().get("job").get("error").str(), Some("went_back"));
    let n = r.node.lock().unwrap();
    assert!(n.platform.firmware() == "0.1.0" && n.platform.image.iter().all(|b| *b == 0));
    drop(n);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_the_device_refuses_ends_the_update() {
    let dir = releases("forged", &[7; 4096]);
    let (r, id) = Rig::updatable("refused", &dir);
    let file = dir.join("Symulator-2.watra");
    let mut forged = std::fs::read(&file).unwrap();
    forged[100] ^= 1;
    std::fs::write(&file, &forged).unwrap();
    crate::update::start(&r.hub, &dir, &id, 2).unwrap();
    r.until("the end", |r| r.step() == "failed");
    assert_eq!(r.update().get("job").get("error").str(), Some("not_signed"));
    // Half a file does not even start.
    for len in [50, forged.len() - 4] {
        std::fs::write(&file, &forged[..len]).unwrap();
        assert_eq!(crate::update::start(&r.hub, &dir, &id, 2), Err("not_signed".into()));
    }
    assert_eq!(crate::update::start(&r.hub, &dir, &id, 3), Err("no_release".into()));
    assert_eq!(crate::update::start(&r.hub, &dir, "00000000", 2), Err("unknown_device".into()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// For tools/test-update.sh, which says what has to be there. Takes the place of the hub of this computer.
#[test]
#[ignore = "needs a board"]
fn updates_a_real_board() {
    let var = |name| std::env::var(name).unwrap_or_default();
    let home = std::path::PathBuf::from(var("HOME"));
    let hub = Arc::new(Hub::new(Store::open(&home.join(".watra")).unwrap()).unwrap());
    let h = hub.clone();
    match var("WATRA_LINK").as_str() {
        "usb" => drop(thread::spawn(move || crate::usb::run(h))),
        "wifi" => drop(thread::spawn(move || crate::udp::keep_running(&h))),
        "ble" => {
            let socket = hub.lock().store.path("bluetooth.sock");
            thread::spawn(move || crate::ble::keep_running(h, socket, var("WATRA_BRIDGE").into()));
        }
        other => panic!("no such link: {other}"),
    }
    let h = hub.clone();
    thread::spawn(move || {
        loop {
            h.tick();
            thread::sleep(Duration::from_millis(50));
        }
    });
    let ids: Vec<_> = hub.lock().devices.iter().map(|d| hex(&d.id)).collect();
    // The hub asks by itself after it connects.
    let runs = |id: &str| hub.lock().device(id).filter(|d| d.active().is_some())?.update.as_ref().map(|u| u.0);
    let start = Instant::now();
    let id = loop {
        if let Some(id) = ids.iter().find(|id| runs(id).is_some()) {
            break id;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no device that takes updates");
        thread::sleep(Duration::from_millis(500));
    };
    let old = runs(id).unwrap().running;
    let file = std::fs::read(var("WATRA_FILE")).unwrap();
    let number = u32::from_le_bytes(file[24..28].try_into().unwrap());
    println!("{id} runs {old} and gets {number}");
    let start = Instant::now();
    let restart = |expected: u32| {
        hub.request(id, Op::Reboot, vec![]).unwrap();
        thread::sleep(Duration::from_secs(2));
        let start = Instant::now();
        while hub.request(id, Op::Identify, vec![]).is_err() || runs(id).is_none_or(|r| r.running != expected) {
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", runs(id));
            thread::sleep(Duration::from_millis(500));
        }
        println!("after a restart: {expected}");
    };
    if var("WATRA_THEN") == "confirm" {
        assert_eq!(crate::update::bring(&hub, id, number, &file), Ok(()));
        println!("confirmed after {} s", start.elapsed().as_secs());
        return restart(number);
    }
    crate::update::send(&hub, id, number, &file).unwrap();
    println!("sent after {} s", start.elapsed().as_secs());
    thread::sleep(Duration::from_secs(4));
    while runs(id).is_none_or(|r| r.running != number) {
        assert!(start.elapsed() < Duration::from_secs(600), "{:?}", runs(id));
        thread::sleep(Duration::from_millis(500));
    }
    restart(old);
}
