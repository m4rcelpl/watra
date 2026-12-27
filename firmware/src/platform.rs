//! Connects the device logic to the hardware.

use crate::{board::Board, flash::Sectors, radio::Ble, radio::Wifi as WifiLink, usb::Usb};
use alloc::vec::Vec;
use esp_hal::{
    rng::Trng,
    rtc_cntl::{
        Rwdt, RwdtStage,
        sleep::{LowPower, RtcSleepConfig},
    },
    time::{Duration, Instant},
};
use watra_node::{
    AccessPoint, Net, Platform,
    config::{Config, Store, Tunnel, Wifi},
};
use watra_proto::{
    Link,
    crypto::Key,
    msg::{Entity, Status},
};

pub fn now_ms() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

pub struct Esp {
    pub usb: Usb,
    pub wifi: WifiLink,
    pub ble: Ble,
    pub board: Board,
    pub store: Store<Sectors>,
    pub trng: Trng,
    pub watchdog: Rwdt,
    pub power: LowPower<'static>,
}

impl Platform for Esp {
    const MODEL: &'static str = "ESP32-C6";
    const FIRMWARE: &'static str = env!("CARGO_PKG_VERSION");

    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn random(&mut self) -> Key {
        let mut key = [0; 32];
        self.trng.read(&mut key);
        key
    }

    fn mac(&self) -> [u8; 6] {
        self.wifi.mac()
    }

    fn send(&mut self, link: Link, packet: &[u8]) {
        match link {
            Link::Usb => self.usb.send(packet),
            Link::Wifi => self.wifi.send(packet),
            Link::Ble => self.ble.send(packet),
        }
    }

    fn save(&mut self, config: &Config, wipe: bool) {
        self.store.save(config, wipe);
    }

    fn reboot(&mut self) {
        esp_hal::system::software_reset()
    }

    fn sleep(&mut self, seconds: u32) {
        self.board.dark();
        // Not off: if the chip does not wake up by itself, the watchdog restarts it.
        self.watchdog.set_timeout(RwdtStage::Stage0, Duration::from_secs(seconds as u64 + 60));
        self.watchdog.feed();
        self.power.set_wakeup_deadline(Instant::now() + Duration::from_secs(seconds as u64));
        self.power.sleep_deep(RtcSleepConfig::deep())
    }

    fn entities(&self) -> &'static [Entity<'static>] {
        crate::board::ENTITIES
    }

    fn read(&mut self, entity: u8) -> i32 {
        match entity {
            crate::board::RSSI => self.wifi.rssi(),
            _ => self.board.read(entity),
        }
    }

    fn write(&mut self, entity: u8, value: i32) -> Status {
        self.board.write(entity, value)
    }

    fn identify(&mut self) {
        self.board.identify(now_ms());
    }

    fn net(&self) -> Net {
        self.wifi.net()
    }

    fn wifi_apply(&mut self, wifi: Option<&Wifi>) {
        self.wifi.apply(wifi);
    }

    fn tunnel_apply(&mut self, tunnel: Option<&Tunnel>) {
        self.wifi.apply_tunnel(tunnel);
    }

    fn wifi_scan(&mut self) {
        self.wifi.scan();
    }

    fn wifi_scan_result(&mut self) -> Option<Vec<AccessPoint>> {
        self.wifi.scan_result()
    }
}
