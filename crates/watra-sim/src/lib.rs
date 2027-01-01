//! A device without hardware. Runs the same [`Node`] as the firmware.

use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::{collections::HashMap, fs::File, io::Read, time::Instant};
use watra_node::{
    AccessPoint, Net, Node, Platform,
    config::{Config, Tunnel, Wifi},
    history,
    release::Release,
    tries,
};
use watra_proto::{
    Link,
    crypto::Key,
    msg::{self, ANALOG, DIAGNOSTIC, Entity, Kind, NetState, Status, TunnelState, Unit, gpio},
};

const fn entity(id: u8, kind: Kind, unit: Unit, flags: u8, name: &'static str) -> Entity<'static> {
    Entity { id, kind: kind as u8, unit: unit as u8, flags, name }
}

static ENTITIES: &[Entity<'static>] = &[
    entity(1, Kind::Sensor, Unit::CentiCelsius, 0, "chip_temperature"),
    entity(2, Kind::Light, Unit::None, 0, "rgb"),
    entity(6, Kind::Sensor, Unit::Seconds, DIAGNOSTIC, "uptime"),
    entity(msg::POWER_SAVE, Kind::Switch, Unit::None, 0, "power_save"),
    entity(100, Kind::Gpio, Unit::None, ANALOG, "GPIO0"),
    entity(118, Kind::Gpio, Unit::None, 0, "GPIO18"),
    entity(115, Kind::Gpio, Unit::None, 0, msg::LED),
];

/// The only network that checks its password. All others work at once.
pub const NETWORK: &str = "Symulowana";
pub const PASSWORD: &str = "symulacja";

const MODEL: &str = "Symulator";
/// Everybody can know this key, so real devices must never take what it signed.
const SECRET: [u8; 32] = [7; 32];
const SECTOR: usize = 4096;

/// A file with new firmware for a simulated device.
pub fn release(number: u32, image: &[u8]) -> Vec<u8> {
    let key = SigningKey::from_slice(&SECRET).expect("a valid key");
    let signed = Release::new(number, image).and_then(|r| r.encode(MODEL)).expect("the name fits");
    let signature: Signature = key.sign(&signed);
    [&signed, &signature.to_bytes()[..], image].concat()
}

pub struct Sim {
    start: Instant,
    /// Packets to deliver.
    pub out: Vec<(Link, Vec<u8>)>,
    pub values: HashMap<u8, i32>,
    /// How many times something was switched.
    pub writes: u32,
    pub rebooted: bool,
    /// How long it wants to sleep.
    pub asleep: Option<u32>,
    pub net: Net,
    /// The tunnel in the settings, and whether it has just changed.
    pub tunnel: (Option<Tunnel>, bool),
    /// What a real device keeps in its flash.
    pub saved: Option<Config>,
    firmware: String,
    /// The place for new firmware, and the number of what was installed there.
    pub image: Vec<u8>,
    installed: Option<u32>,
    /// The older firmware, while this one is on trial.
    older: Option<String>,
    scan: bool,
    log: history::Memory,
    last: Option<u32>,
    tries: tries::Kept,
}

fn offline() -> Net {
    Net {
        state: NetState::Off,
        ip: [0; 4],
        ssid: String::new(),
        detail: String::new(),
        tunnel: TunnelState::Off,
        tunnel_detail: String::new(),
    }
}

pub fn random() -> Key {
    let mut key = [0; 32];
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut key)).expect("the system has a random source");
    key
}

impl Sim {
    pub fn sample(&mut self) {
        let minute = (self.start.elapsed().as_secs() / 60) as u32;
        if self.last != Some(minute) {
            let temperature = self.read(1);
            history::record(&mut self.log, 0, minute, temperature, false);
            self.last = Some(minute);
        }
    }

    pub fn node(name: &str) -> Node<Sim> {
        let mut config = Config::new(random());
        config.name = name.into();
        Self::start(config)
    }

    pub fn start(config: Config) -> Node<Sim> {
        Self::start_with(config, Default::default())
    }

    fn start_with(config: Config, tries: tries::Kept) -> Node<Sim> {
        let mut sim = Sim {
            start: Instant::now(),
            out: Vec::new(),
            values: HashMap::new(),
            writes: 0,
            rebooted: false,
            asleep: None,
            net: offline(),
            tunnel: (config.tunnel.clone(), true),
            saved: Some(config.clone()),
            firmware: env!("CARGO_PKG_VERSION").into(),
            image: vec![0; Self::IMAGE_SIZE as usize],
            installed: None,
            older: None,
            scan: false,
            log: history::Memory::default(),
            last: None,
            tries,
        };
        sim.wifi_apply(config.wifi.as_ref());
        Node::new(sim, config)
    }

    /// What a real device does after [`Platform::reboot`] or a power cut, with the same rules for new
    /// firmware.
    pub fn restart(self) -> Node<Sim> {
        let mut node = Self::start_with(self.saved.expect("a device always has settings"), self.tries);
        (node.platform.firmware, node.platform.older) = match (self.installed, self.older) {
            (Some(new), _) => (new.to_string(), Some(self.firmware)),
            (None, Some(older)) => (older, None),
            (None, None) => (self.firmware, None),
        };
        if node.platform.older.is_some() {
            node.on_trial();
        }
        node
    }
}

impl Platform for Sim {
    const MODEL: &'static str = MODEL;
    const KEY: &'static [u8] = include_bytes!("../../watra-node/src/test.pub");
    const IMAGE_SIZE: u32 = 0x1f_0000;

    fn firmware(&self) -> &str {
        &self.firmware
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64 + 1000
    }
    fn random(&mut self) -> Key {
        random()
    }
    fn mac(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, 1]
    }
    fn send(&mut self, link: Link, packet: &[u8]) {
        self.out.push((link, packet.to_vec()));
    }
    fn save(&mut self, config: &Config, _: bool) -> bool {
        self.saved = Some(config.clone());
        true
    }
    fn history(&mut self, cursor: u32, out: &mut watra_proto::codec::Writer) -> Status {
        self.sample();
        if history::page(&mut self.log, 0, self.last.unwrap_or(0), cursor, out) { Status::Ok } else { Status::Failed }
    }
    fn image_erase(&mut self, offset: u32) -> bool {
        self.image[offset as usize..][..SECTOR].fill(0xff);
        true
    }
    fn image_write(&mut self, offset: u32, data: &[u8]) -> bool {
        let place = &mut self.image[offset as usize..][..data.len()];
        // As in real flash, a write only clears bits.
        place.iter_mut().zip(data).for_each(|(old, new)| *old &= new);
        place == data
    }
    fn image_select(&mut self, number: u32) -> bool {
        self.installed = Some(number);
        true
    }
    fn image_confirm(&mut self) -> bool {
        self.older = None;
        true
    }
    fn reboot(&mut self) {
        self.rebooted = true;
    }
    fn sleep(&mut self, seconds: u32) {
        self.asleep = Some(seconds);
    }
    fn tries(&mut self) -> tries::Kept {
        self.tries
    }
    fn keep_tries(&mut self, tries: tries::Kept) {
        self.tries = tries;
    }
    fn entities(&self) -> &'static [Entity<'static>] {
        ENTITIES
    }
    fn read(&mut self, id: u8) -> i32 {
        let t = self.start.elapsed().as_secs_f64();
        let value = self.values.get(&id).copied().unwrap_or(0);
        match id {
            1 => (2150.0 + 180.0 * (t / 60.0).sin() + 15.0 * (t / 3.0).sin()) as i32,
            6 => t as i32,
            100 if value as u8 == gpio::ANALOG => gpio::pack(gpio::ANALOG, (1650.0 + 900.0 * (t / 10.0).sin()) as u16),
            _ => value,
        }
    }
    fn write(&mut self, id: u8, value: i32) -> Status {
        if !ENTITIES.iter().any(|e| e.id == id && e.kind >= Kind::Light as u8) {
            return Status::Unsupported;
        }
        self.values.insert(id, value);
        self.writes += 1;
        Status::Ok
    }
    fn identify(&mut self) {
        println!("* blink *");
    }
    fn net(&self) -> Net {
        self.net.clone()
    }
    fn wifi_apply(&mut self, wifi: Option<&Wifi>) {
        self.net = match wifi {
            None => offline(),
            Some(w) if w.ssid == NETWORK && w.password != PASSWORD => Net {
                state: NetState::Failed,
                ssid: w.ssid.clone(),
                detail: "AuthenticationExpired".into(),
                ..offline()
            },
            Some(w) => Net { state: NetState::Online, ip: [127, 0, 0, 1], ssid: w.ssid.clone(), ..offline() },
        };
    }
    fn tunnel_apply(&mut self, tunnel: Option<&Tunnel>) {
        self.tunnel = (tunnel.cloned(), true);
    }
    fn wifi_scan(&mut self) {
        self.scan = true;
    }
    fn wifi_scan_result(&mut self) -> Option<Vec<AccessPoint>> {
        let network = |ssid: &str, rssi, secured| AccessPoint { ssid: ssid.into(), rssi, secured };
        std::mem::take(&mut self.scan).then(|| vec![network(NETWORK, -48, true), network("Otwarta", -71, false)])
    }
}
