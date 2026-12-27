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
