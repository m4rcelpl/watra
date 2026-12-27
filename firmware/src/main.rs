//! Watra firmware for the ESP32-C6.
//!
//! One loop polls everything: USB, Wi-Fi, Bluetooth, sensors and the protocol. The only other
//! threads belong to the radio driver.
#![no_std]
#![no_main]

extern crate alloc;

mod board;
mod flash;
mod platform;
mod radio;
mod usb;

use alloc::{format, vec::Vec};
use esp_hal::{
    clock::CpuClock,
    ram,
    rng::Trng,
    rtc_cntl::{Rtc, RwdtStage, sleep::LowPower},
    time::Duration,
    timer::timg::TimerGroup,
};
use platform::Esp;
use watra_node::{
    Node,
    config::{Config, Store},
};
use watra_proto::Link;

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // Safety: nothing else runs any more, the chip restarts right after this.
    unsafe { usb::panic_message(format_args!("{info}")) };
    esp_hal::system::software_reset()
}

#[esp_hal::main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 160 * 1024);

    // Restarts the chip if the loop below ever stops.
    let mut watchdog = Rtc::new(p.RTC_TIMER).rwdt;
    watchdog.set_timeout(RwdtStage::Stage0, Duration::from_secs(8));
    watchdog.enable();

    let mut usb = usb::Usb::new(p.USB_DEVICE, p.GPIO12, p.GPIO13);
    usb.log(&format!("watra {} start, reset: {:?}", env!("CARGO_PKG_VERSION"), esp_hal::system::reset_reason()));

    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);

    let board = board::Board::new(board::Pins {
        rgb: p.GPIO8,
        rmt: p.RMT,
        rmt_channel: p.RMT_CH0,
        adc: p.ADC1,
        tsens: p.TSENS,
        button: p.GPIO9,
        gpio0: p.GPIO0,
        gpio1: p.GPIO1,
        gpio2: p.GPIO2,
        gpio3: p.GPIO3,
        gpio4: p.GPIO4,
        gpio5: p.GPIO5,
        gpio6: p.GPIO6,
        gpio7: p.GPIO7,
        gpio10: p.GPIO10,
        gpio11: p.GPIO11,
        gpio15: p.GPIO15,
        gpio18: p.GPIO18,
        gpio19: p.GPIO19,
        gpio20: p.GPIO20,
        gpio21: p.GPIO21,
        gpio22: p.GPIO22,
        gpio23: p.GPIO23,
    });

    // The radio is also the entropy source of the random number generator, so it starts
    // before the first key is made.
    let mut wifi = radio::Wifi::new(p.WIFI);
    let trng = Trng::try_new().expect("the radio is on");
    let mut key = [0; 32];
    trng.read(&mut key);

    let (mut store, saved) = Store::open(flash::Sectors::new(p.FLASH));
    let config = saved.unwrap_or_else(|| {
        let config = Config::new(key);
        store.save(&config, true);
        config
    });
    wifi.apply(config.wifi.as_ref());
    wifi.apply_tunnel(config.tunnel.as_ref());

    let ble = radio::Ble::new(p.BT);
    let mut node =
        Node::new(Esp { usb, wifi, ble, board, store, trng, watchdog, power: LowPower::new(p.LPWR) }, config);
    let id = u32::from_be_bytes(node.id());
    node.platform.ble.set_name(&format!("Watra-{id:08x}"));
    node.platform.wifi.set_name(format!("watra-{id:08x}"));
    node.platform.usb.log(&format!("id {id:08x}, paired: {}, heap free: {}", node.is_paired(), esp_alloc::HEAP.free()));

    let thread = esp_rtos::CurrentThreadHandle::get();
    let mut packets: Vec<(Link, Option<watra_net::Endpoint>, Vec<u8>)> = Vec::new();
    loop {
        node.platform.watchdog.feed();
        let now = platform::now_ms();

        let esp = &mut node.platform;
        esp.usb.poll(&mut |p| packets.push((Link::Usb, None, p.to_vec())));
        esp.wifi.poll(now, &mut |from, p| packets.push((Link::Wifi, Some(from), p.to_vec())));
        esp.board.poll(now);

        // A device that belongs to nobody stays silent on the air.
        let (paired, live) = (node.is_paired(), node.is_live(Link::Ble));
        if paired {
            node.platform.ble.poll(now, live, &mut |p| packets.push((Link::Ble, None, p.to_vec())));
        }

        for (link, from, mut packet) in packets.drain(..) {
            node.platform.wifi.answer_to = from;
            if node.receive(link, &mut packet) && from.is_some() {
                node.platform.wifi.hub = from;
            }
        }
        node.platform.wifi.answer_to = None;
        let web = node.has_web();
        for mut packet in node.platform.wifi.poll_web(web) {
            let answer = node.receive_web(false, &mut packet.data);
            node.platform.wifi.answer_web(&packet, answer);
        }
        let Esp { wifi, trng, .. } = &mut node.platform;
        let mut random = || {
            let mut key = [0; 32];
            trng.read(&mut key);
            key
        };
        for (stream, mut packet) in wifi.poll_tunnel(now, web, &mut random) {
            let answer = node.receive_web(true, &mut packet);
            node.platform.wifi.answer_tunnel(stream, answer);
        }
        node.poll();

        thread.delay(Duration::from_millis(1));
    }
}
