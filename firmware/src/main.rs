//! Watra firmware for the ESP32-C6.
//!
//! One loop polls everything: USB, Wi-Fi, Bluetooth, sensors and the protocol. The only other
//! threads belong to the radio driver.
#![no_std]
#![no_main]

extern crate alloc;

mod board;
mod flash;
mod log;
mod platform;
mod radio;
mod slots;
mod starts;
mod tries;
mod usb;

use alloc::{format, vec::Vec};
use esp_hal::{
    clock::CpuClock,
    peripherals::{ADC1, RNG},
    ram,
    rng::{Trng, TrngSource},
    rtc_cntl::{Rtc, RwdtStage, sleep::LowPower},
    time::Duration,
    timer::timg::TimerGroup,
};
use platform::Esp;
use watra_net::Endpoint;
use watra_node::{
    Health, Node, Place,
    config::{Config, Store, Unreadable},
    starts::Radio,
};
use watra_proto::{Link, crypto::Random};

// tools/release.sh reads the version and the model from the image, so that it cannot sign the wrong one.
esp_bootloader_esp_idf::esp_app_desc!(
    platform::FIRMWARE,
    board::MODEL,
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // Safety: nothing else runs any more, the chip restarts right after this.
    unsafe { usb::panic_message(format_args!("{info}")) };
    esp_hal::system::software_reset()
}

/// Where a packet came from, and where its answer goes.
enum From {
    Usb,
    Wifi(Endpoint),
    Ble(u16),
}

/// Firmware that cannot read the settings leaves them alone, because other firmware can. Only a person
/// with a hand on the board decides that they are worth nothing.
fn wait_for_reset(mut usb: usb::Usb, mut board: board::Board, mut store: Store<flash::Sectors>, mut rtc: Rtc) -> ! {
    usb.log("settings of other firmware: install that one again, or hold BOOT for 10 s to erase them");
    board.health = Some(Health::Failed);
    loop {
        rtc.rwdt.feed();
        usb.poll(&mut |_| ());
        board.poll(platform::now_ms());
        if board.wants_reset() {
            store.clear();
            esp_hal::system::software_reset();
        }
    }
}

/// Needs no radio, so keys are safe even when none starts. Call before anything uses the ADC or a radio:
/// the source is the noise of the ADC, and nobody else may use that meanwhile.
fn seed(rng: RNG, adc: ADC1) -> Random {
    let _source = TrngSource::new(rng, adc);
    // Four times as much as needed, in case the noise is weak at first.
    let mut seed = [0; 128];
    Trng::try_new().expect("the source is on").read(&mut seed);
    Random::new(&seed)
}

#[esp_hal::main]
fn main() -> ! {
    // Safety: nothing else runs yet. It comes first, because new firmware may crash in any line below.
    let on_trial = unsafe { slots::start() };
    let mut p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // Restarts the chip if the loop below ever stops, or never begins.
    let mut rtc = Rtc::new(p.RTC_TIMER);
    let watchdog = &mut rtc.rwdt;
    watchdog.set_timeout(RwdtStage::Stage0, Duration::from_secs(8));
    watchdog.enable();

    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 160 * 1024);

    let mut usb = usb::Usb::new(p.USB_DEVICE, p.GPIO12, p.GPIO13);
    usb.log(&format!("watra {} start, reset: {:?}", platform::FIRMWARE, esp_hal::system::reset_reason()));

    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);

    let mut random = seed(p.RNG, p.ADC1.reborrow());
    macro_rules! board {
        ($($name:ident: $pin:ident),* $(,)?) => {
            board::Board::new(board::Pins {
                rmt: p.RMT,
                rmt_channel: p.RMT_CH0,
                adc: p.ADC1,
                tsens: p.TSENS,
                button: p.GPIO9,
                $($name: p.$pin,)*
            })
        };
    }
    #[cfg(feature = "nanoc6")]
    let mut board = board!(rgb: GPIO20, power: GPIO19, gpio1: GPIO1, gpio2: GPIO2, gpio7: GPIO7);
    #[cfg(not(feature = "nanoc6"))]
    let mut board = board!(
        rgb: GPIO15,
        gpio0: GPIO0,
        gpio1: GPIO1,
        gpio2: GPIO2,
        gpio3: GPIO3,
        gpio4: GPIO4,
        gpio5: GPIO5,
        gpio6: GPIO6,
        gpio7: GPIO7,
        gpio8: GPIO8,
        gpio10: GPIO10,
        gpio11: GPIO11,
        gpio18: GPIO18,
        gpio19: GPIO19,
        gpio20: GPIO20,
        gpio21: GPIO21,
        gpio22: GPIO22,
        gpio23: GPIO23,
    );

    let (mut store, saved) = Store::open(flash::Sectors::new(p.FLASH));
    // Only tools/test-rollback.sh builds firmware that breaks on purpose.
    let saved = if option_env!("WATRA_BROKEN") == Some("settings") { Err(Unreadable) } else { saved };
    let mut power = LowPower::new(p.LPWR);
    let config = match saved {
        Ok(Some(config)) => config,
        // An update only comes to a device that has settings. The restart brings the older one back.
        _ if on_trial => panic!("no settings that this new firmware can read"),
        Err(Unreadable) => wait_for_reset(usb, board, store, rtc),
        Ok(None) => {
            let config = Config::new(platform::random_key(&mut random));
            store.save(&config, true);
            config
        }
    };
    watra_node::controls::at_rest(&config, |pin, value| board.write(pin, value));
    let public = watra_proto::noise::Keypair::from_secret(config.secret).public;
    let mut log = log::Log::open(rtc, &mut store.flash, u32::from_be_bytes(watra_proto::crypto::device_id(&public)));
    board.poll(platform::now_ms());
    log.sample(&mut board, &mut store.flash);
    if config.power_save {
        board.dark();
        log.continue_sleep(&mut power);
    }
    // Not earlier, so that the short wakes stay dark.
    board.health = Some(Health::Busy);
    board.poll(platform::now_ms());
    let mut wifi = radio::Wifi::new(Random::new(&platform::random_key(&mut random)));
    wifi.apply(config.wifi.as_ref());
    wifi.apply_tunnel(config.tunnel.as_ref());

    let id = u32::from_be_bytes(watra_proto::crypto::device_id(&public));
    let name = format!("Watra-{id:08x}");
    wifi.set_name(format!("watra-{id:08x}"));
    let ble = radio::Ble::new(&name);
    let mut node = Node::new(Esp { usb, wifi, ble, board, store, random, log, power }, config);
    node.platform.usb.log(&format!("id {id:08x}, new: {}, paired: {}", node.is_new(), node.is_paired()));
    if on_trial {
        node.on_trial();
        node.platform.usb.log("new firmware on trial");
    }

    let thread = esp_rtos::CurrentThreadHandle::get();
    let mut starts = starts::Starts::open();
    let (mut wifi_off, mut bluetooth_off) = (Some(p.WIFI), Some(p.BT));
    let mut packets: Vec<(From, Vec<u8>)> = Vec::new();
    let mut next_health = 0;
    loop {
        node.platform.log.rtc.rwdt.feed();
        let now = platform::now_ms();

        let hosting = node.wants_setup_network();
        // A device that nobody uses over Bluetooth stays silent there.
        let bluetooth = node.uses_bluetooth();
        // A radio that does not start may hang until the watchdog comes, and a relay cannot wait for that.
        let (quiet, proven) = (!node.is_pulsing(), node.is_proven());
        let Esp { wifi, ble, usb, .. } = &mut node.platform;
        wifi.host(hosting, &name);
        if quiet && starts.run(Radio::Wifi, &mut wifi_off, now, proven, |device| wifi.start(device)) {
            usb.log(&format!("Wi-Fi runs, heap free: {}", esp_alloc::HEAP.free()));
        }
        if quiet
            && bluetooth
            && starts.run(Radio::Bluetooth, &mut bluetooth_off, now, proven, |device| ble.start(device))
        {
            usb.log(&format!("Bluetooth runs, heap free: {}", esp_alloc::HEAP.free()));
        }
        if now >= next_health {
            next_health = now + 100;
            node.platform.board.health = Some(node.health());
            let service = node.apple_service().map(watra_panel::apple::service);
            // After the last owner has left, the answer to them is still on its way.
            if service.is_some() || node.apple.is_none() {
                node.platform.wifi.offer(service);
            }
        }
        let esp = &mut node.platform;
        esp.usb.poll(&mut |p| packets.push((From::Usb, p.to_vec())));
        esp.wifi.poll(now, &mut |from, p| packets.push((From::Wifi(from), p.to_vec())));
        esp.ble.poll(now, bluetooth, &mut |conn, p| packets.push((From::Ble(conn), p.to_vec())));
        esp.board.poll(now);
        esp.log.sample(&mut esp.board, &mut esp.store.flash);
        if esp.board.wants_reset() {
            node.reset();
        }

        for (from, mut packet) in packets.drain(..) {
            match from {
                From::Usb => {
                    node.receive(Link::Usb, &mut packet);
                }
                From::Wifi(address) => {
                    node.platform.wifi.answer_to = Some(address);
                    if node.receive(Link::Wifi, &mut packet) {
                        node.platform.wifi.hub = Some(address);
                    }
                    node.platform.wifi.answer_to = None;
                }
                From::Ble(conn) => {
                    node.platform.ble.answer_to = Some(conn);
                    let hub = node.receive(Link::Ble, &mut packet);
                    let answer = if hub { None } else { node.receive_web(Place::Bluetooth, &mut packet) };
                    let ble = &mut node.platform.ble;
                    ble.answer_to = None;
                    if hub {
                        ble.hub = Some(conn);
                    }
                    // No phone has the number of the device itself, so that one stands for the hub.
                    let who = if hub { Some(node.id()) } else { answer.as_ref().and_then(|a| node.proven_by(a)) };
                    // Before the answer, which may be longer than what a stranger gets.
                    if let Some(who) = who {
                        node.platform.ble.trust(conn, who);
                    }
                    if let Some(a) = &answer {
                        node.platform.ble.send_to(conn, a);
                    }
                }
            }
        }
        let (home, setup) = (node.serves(Place::Home), node.serves(Place::Setup));
        for mut from in node.platform.wifi.poll_web(home, setup) {
            let place = if from.portal { Place::Setup } else { Place::Home };
            let answer = node.receive_web(place, &mut from.packet.data);
            node.platform.wifi.answer_web(&from, answer);
        }
        let internet = node.serves(Place::Internet);
        let Esp { wifi, random, .. } = &mut node.platform;
        let mut random = || platform::random_key(random);
        for (stream, mut packet) in wifi.poll_tunnel(now, internet, &mut random) {
            let answer = node.receive_web(Place::Internet, &mut packet);
            node.platform.wifi.answer_tunnel(stream, answer);
        }
        let Node { platform, apple, .. } = &mut node;
        if let Some(server) = apple {
            platform.wifi.poll_apple(now, server);
        }
        node.poll();

        // As above, only for the test.
        match option_env!("WATRA_BROKEN") {
            Some("panic") if now > 5_000 => panic!("broken on purpose"),
            Some("hang") if now > 5_000 => loop {
                core::hint::spin_loop();
            },
            _ => (),
        }

        thread.delay(Duration::from_millis(1));
    }
}
