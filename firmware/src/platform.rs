//! Connects the device logic to the hardware.

use crate::{board::Board, flash::Sectors, radio::Ble, radio::Wifi as WifiLink, slots, usb::Usb};
use alloc::{format, vec::Vec};
use esp_hal::{rng::Rng, rtc_cntl::sleep::LowPower, time::Instant};
use watra_node::{
    AccessPoint, Net, Platform,
    config::{Config, Store, Tunnel, Wifi},
};
use watra_proto::{
    Link,
    crypto::{Key, Random},
    msg::{Entity, Status},
};

pub fn now_ms() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

/// The next key. What the hardware adds is random only while a radio runs, so the seed has to be enough.
pub fn random_key(random: &mut Random) -> Key {
    let mut more = [0; 32];
    Rng::new().read(&mut more);
    random.key(&more)
}

pub struct Esp {
    pub usb: Usb,
    pub wifi: WifiLink,
    pub ble: Ble,
    pub board: Board,
    pub store: Store<Sectors>,
    pub random: Random,
    pub log: crate::log::Log,
    pub power: LowPower<'static>,
}

/// The number of the release, if tools/release.sh built this.
pub const FIRMWARE: &str = match option_env!("WATRA_RELEASE") {
    Some(number) => number,
    None => env!("CARGO_PKG_VERSION"),
};

impl Platform for Esp {
    const ONLINE_UPDATES: bool = true;
    fn download(&mut self, target: Option<(u32, u32)>) -> Result<Option<Vec<u8>>, watra_proto::crypto::Rejected> {
        self.wifi.download(target, &mut || random_key(&mut self.random))
    }
    const MODEL: &'static str = crate::board::MODEL;
    const KEY: &'static [u8] = watra_node::release::KEY;
    const IMAGE_SIZE: u32 = slots::SIZE;

    fn firmware(&self) -> &str {
        FIRMWARE
    }

    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn random(&mut self) -> Key {
        random_key(&mut self.random)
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

    fn save(&mut self, config: &Config, wipe: bool) -> bool {
        self.store.save(config, wipe)
    }

    fn image_erase(&mut self, offset: u32) -> bool {
        slots::erase(&mut self.store.flash.0, offset)
    }

    fn image_write(&mut self, offset: u32, data: &[u8]) -> bool {
        slots::write(&mut self.store.flash.0, offset, data)
    }

    fn image_select(&mut self, number: u32) -> bool {
        let done = slots::select(&mut self.store.flash.0);
        self.usb.log(&format!("release {number} installed: {done}"));
        done
    }

    fn image_confirm(&mut self) -> bool {
        slots::confirm(&mut self.store.flash.0)
    }

    fn reboot(&mut self) {
        esp_hal::system::software_reset()
    }

    fn sleep(&mut self, seconds: u32) {
        self.board.dark();
        self.log.sleep(&mut self.power, seconds);
    }

    fn tries(&mut self) -> watra_node::tries::Kept {
        crate::tries::load()
    }

    fn keep_tries(&mut self, tries: watra_node::tries::Kept) {
        crate::tries::keep(tries);
    }

    fn history(&mut self, cursor: u32, out: &mut watra_proto::codec::Writer) -> Status {
        if self.log.page(&mut self.store.flash, cursor, out) { Status::Ok } else { Status::Failed }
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
