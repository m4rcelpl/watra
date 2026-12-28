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
use watra_node::Node;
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
    r.hub.texts(&id, Op::Bluetooth, &["inne-haslo"]).unwrap();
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
    let known = r.hub.controls(&id).unwrap();
    let first = |key: &str| known.get(key).list()[0].clone();
    assert_eq!((first("controls").get("name").str(), first("controls").get("pulse").int()), (Some("Brama"), Some(300)));
    assert_eq!((first("links").get("name").str(), first("links").get("control").int()), (Some("Mama"), Some(gate)));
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
    hub.take_port_back("silent");
    assert!(found(&hub).is_empty());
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

#[test]
fn hands_the_key_of_home_assistant_over() {
    let r = Rig::new("ha");
    r.pair();
    let (id, key) = (r.id(), base64(&[0xfb; 32]));
    assert_eq!(r.hub.home_assistant(&id, None), Ok(false));
    for bad in ["nonsense!", "AAAA", &base64(&[1; 33])] {
        assert_eq!(r.hub.home_assistant(&id, Some(bad)), Err("bad_request".into()));
    }
    assert_eq!(r.hub.home_assistant(&id, None), Ok(false));
    assert_eq!(r.hub.home_assistant(&id, Some(&key)), Ok(true));
    assert_eq!(r.hub.home_assistant(&id, None), Ok(true));
    assert!(!r.state().to_string().contains(key.trim_end_matches('=')), "the hub shows no secrets");
    assert_eq!(r.hub.home_assistant(&id, Some("")), Ok(false));
    assert_eq!(r.hub.home_assistant(&id, None), Ok(false));
}
