//! Pins and sensors of the ESP32-C6, described as Watra entities.
//!
//! Every pin starts as "off" (high impedance) after a restart, so nothing connected to the
//! board switches on by itself.

use alloc::{vec, vec::Vec};
use esp_hal::{
    Blocking,
    analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation},
    gpio::{DriveMode, Flex, Input, InputConfig, Level, OutputConfig, Pull},
    peripherals::*,
    rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig},
    time::Rate,
    tsens::{self, TemperatureSensor},
};
use watra_node::Health;
use watra_proto::msg::{self, ANALOG, DIAGNOSTIC, Entity, Kind, Status, UNKNOWN, Unit, gpio};

#[cfg(not(feature = "nanoc6"))]
use watra_proto::msg::START;

/// As in boards.txt. Updates are made for a model, so a board with other pins needs another name.
pub const MODEL: &str = if cfg!(feature = "nanoc6") { "M5Stack NanoC6" } else { "ESP32-C6" };

pub const TEMPERATURE: u8 = 1;
// 2 was the LED while it was a lamp. Now it shows how the device is doing, unless a control lights it.
const BUTTON: u8 = 3;
pub const RSSI: u8 = 4;
const HEAP: u8 = 5;
const UPTIME: u8 = 6;
/// GPIO n is entity 100 + n.
const GPIO: u8 = 100;
/// Can only be on or off, like a relay, so that a control may have it.
const LED: u8 = GPIO + if cfg!(feature = "nanoc6") { 20 } else { 15 };

const fn entity(id: u8, kind: Kind, unit: Unit, flags: u8, name: &'static str) -> Entity<'static> {
    Entity { id, kind: kind as u8, unit: unit as u8, flags, name }
}
const fn pin(n: u8, flags: u8, name: &'static str) -> Entity<'static> {
    entity(GPIO + n, Kind::Gpio, Unit::None, flags, name)
}

macro_rules! entities {
    ($($pin:expr),* $(,)?) => {
        pub static ENTITIES: &[Entity<'static>] = &[
            entity(TEMPERATURE, Kind::Sensor, Unit::CentiCelsius, 0, "chip_temperature"),
            entity(BUTTON, Kind::Binary, Unit::None, 0, "boot_button"),
            entity(RSSI, Kind::Sensor, Unit::Dbm, DIAGNOSTIC, "wifi_rssi"),
            entity(HEAP, Kind::Sensor, Unit::Bytes, DIAGNOSTIC, "heap_free"),
            entity(UPTIME, Kind::Sensor, Unit::Seconds, DIAGNOSTIC, "uptime"),
            entity(msg::POWER_SAVE, Kind::Switch, Unit::None, 0, "power_save"),
            $($pin,)*
            entity(LED, Kind::Gpio, Unit::None, 0, msg::LED),
        ];
    };
}

// GPIO19 powers the pixel. Keep it and the IR emitter off the list of general purpose outputs.
// The names say what is on them, because the board itself has no numbers printed on it.
#[cfg(feature = "nanoc6")]
entities!(pin(1, ANALOG, "GPIO1 (Grove)"), pin(2, ANALOG, "GPIO2 (Grove)"), pin(7, 0, "GPIO7 (LED)"),);

#[cfg(not(feature = "nanoc6"))]
entities!(
    pin(0, ANALOG, "GPIO0"),
    pin(1, ANALOG, "GPIO1"),
    pin(2, ANALOG, "GPIO2"),
    pin(3, ANALOG, "GPIO3"),
    pin(4, ANALOG | START, "GPIO4"),
    pin(5, ANALOG | START, "GPIO5"),
    pin(6, ANALOG, "GPIO6"),
    pin(7, 0, "GPIO7"),
    pin(8, START, "GPIO8"),
    pin(10, 0, "GPIO10"),
    pin(11, 0, "GPIO11"),
    pin(18, 0, "GPIO18"),
    pin(19, 0, "GPIO19"),
    pin(20, 0, "GPIO20"),
    pin(21, 0, "GPIO21"),
    pin(22, 0, "GPIO22"),
    pin(23, 0, "GPIO23"),
);

macro_rules! pins {
    ($($name:ident: $ty:ident),* $(,)?) => {
        pub struct Pins {
            #[cfg(not(feature = "nanoc6"))]
            pub rgb: GPIO15<'static>,
            #[cfg(feature = "nanoc6")]
            pub rgb: GPIO20<'static>,
            #[cfg(feature = "nanoc6")]
            pub power: GPIO19<'static>,
            pub rmt: RMT<'static>,
            pub rmt_channel: RMT_CH0<'static>,
            pub adc: ADC1<'static>,
            pub tsens: TSENS<'static>,
            pub button: GPIO9<'static>,
            $(pub $name: $ty<'static>,)*
        }
        #[allow(clippy::too_many_arguments)] // one per pin, made by this macro
        fn slots($($name: $ty<'static>),*) -> Vec<Slot> {
            vec![$(Slot { number: $name.number(), pin: Flex::new($name), mode: gpio::OFF, level: 0 }),*]
        }
    };
}
use esp_hal::gpio::Pin;
#[cfg(feature = "nanoc6")]
pins! { gpio1: GPIO1, gpio2: GPIO2, gpio7: GPIO7 }

#[cfg(not(feature = "nanoc6"))]
pins! {
    gpio0: GPIO0, gpio1: GPIO1, gpio2: GPIO2, gpio3: GPIO3, gpio4: GPIO4, gpio5: GPIO5,
    gpio6: GPIO6, gpio7: GPIO7, gpio8: GPIO8, gpio10: GPIO10, gpio11: GPIO11, gpio18: GPIO18,
    gpio19: GPIO19, gpio20: GPIO20, gpio21: GPIO21, gpio22: GPIO22, gpio23: GPIO23,
}

struct Slot {
    number: u8,
    pin: Flex<'static>,
    mode: u8,
    /// Output level, or millivolts.
    level: u16,
}

impl Slot {
    fn set(&mut self, mode: u8, level: u16) {
        let pull = match mode {
            gpio::PULL_UP => Pull::Up,
            gpio::PULL_DOWN => Pull::Down,
            _ => Pull::None,
        };
        let output = mode == gpio::OUTPUT;
        if !output {
            self.pin.set_output_enable(false);
        }
        self.pin.apply_input_config(&InputConfig::default().with_pull(pull));
        self.pin.set_input_enable(!matches!(mode, gpio::OFF | gpio::ANALOG));
        if output {
            // Level first, so that the pin does not glitch.
            self.pin.set_level(if level != 0 { Level::High } else { Level::Low });
            self.pin.apply_output_config(&OutputConfig::default().with_drive_mode(DriveMode::PushPull));
            self.pin.set_output_enable(true);
        }
        self.mode = mode;
        self.level = if output { (level != 0) as u16 } else { 0 };
    }

    fn value(&self) -> i32 {
        let level = match self.mode {
            gpio::INPUT | gpio::PULL_UP | gpio::PULL_DOWN => self.pin.is_high() as u16,
            _ => self.level,
        };
        gpio::pack(self.mode, level)
    }
}

type Channel<P> = AdcPin<P, ADC1<'static>, AdcCalCurve<ADC1<'static>>>;

#[allow(clippy::type_complexity)] // every pin is a type of its own in the driver
struct Voltmeter {
    adc: Adc<'static, ADC1<'static>, Blocking>,
    pins: (
        Channel<GPIO0<'static>>,
        Channel<GPIO1<'static>>,
        Channel<GPIO2<'static>>,
        Channel<GPIO3<'static>>,
        Channel<GPIO4<'static>>,
        Channel<GPIO5<'static>>,
        Channel<GPIO6<'static>>,
    ),
}

impl Voltmeter {
    /// Must run before the pins are set up as digital ones.
    fn new(adc: ADC1<'static>) -> Option<Self> {
        let mut c = AdcConfig::new();
        macro_rules! channel {
            ($($ty:ident),*) => {
                // Safety: the ADC only listens. `Slot` alone decides what drives the pin.
                ($(c.enable_pin_with_cal(unsafe { $ty::steal() }, Attenuation::_11dB).ok()?,)*)
            };
        }
        let pins = channel!(GPIO0, GPIO1, GPIO2, GPIO3, GPIO4, GPIO5, GPIO6);
        Some(Self { adc: Adc::new(adc, c).ok()?, pins })
    }

    fn millivolts(&mut self, n: u8) -> Option<u16> {
        macro_rules! read {
            ($($n:literal => $i:tt),*) => {
                match n {
                    $($n => (0..10_000).find_map(|_| self.adc.read_oneshot(&mut self.pins.$i).ok()),)*
                    _ => None,
                }
            };
        }
        read!(0 => 0, 1 => 1, 2 => 2, 3 => 3, 4 => 4, 5 => 5, 6 => 6)
    }
}

/// Holding BOOT restores the factory settings, when nobody knows the PIN any more.
#[derive(Clone, Copy)]
enum Press {
    /// Since before the start, or already used.
    Ignored,
    None,
    Since(u64),
}
const HOLD_MS: u64 = 10_000;
/// From here on the light warns.
const WARN_MS: u64 = 3_000;

/// How bright the LED shows how the device is doing. One step of 255 is the least that it can do, and
/// is still easy to see at night. In the case of the NanoC6 that much cannot be seen at all.
const DIM: u32 = if cfg!(feature = "nanoc6") { 16 } else { 1 } << 24;
/// Brightness and color, `0xLLRRGGBB`.
const GREEN: u32 = DIM | 0xff00;
const YELLOW: u32 = DIM | 0xff_ff00;
const RED: u32 = DIM | 0xff_0000;
const BLUE: u32 = DIM | 0xff;
const WARNING: u32 = 0x60ff_0000;
/// Easy to see in daylight, without blinding anybody.
const LAMP: u32 = 0x40ff_ffff;
/// Everything that it has, to find the right device in a box or in the sun.
const IDENTIFY: u32 = 0xffff_ffff;
const IDENTIFY_MS: u64 = 5_000;
/// Half of a blink.
const BLINK_MS: u64 = 500;

pub struct Board {
    led: TxChannel<'static, Blocking>,
    #[cfg(feature = "nanoc6")]
    _power: Flex<'static>,
    /// None keeps the LED dark.
    pub health: Option<Health>,
    shown: Option<u32>,
    identify_until: u64,
    /// As a control has set it, see [`LED`].
    lamp: i32,
    button: Input<'static>,
    pressed: Press,
    sensor: Option<TemperatureSensor<'static>>,
    temperature: i32,
    slots: Vec<Slot>,
    voltmeter: Option<Voltmeter>,
    next_sample: u64,
    now: u64,
}

impl Board {
    pub fn new(p: Pins) -> Self {
        let rmt = Rmt::new(p.rmt, RmtConfig::default()).expect("the default clock is valid");
        // The channel keeps running without the driver object.
        let rmt: &'static Rmt<'static, Blocking> = alloc::boxed::Box::leak(alloc::boxed::Box::new(rmt));
        let led = rmt
            .tx_channel(p.rmt_channel, TxConfig::default().with_tick_rate(Rate::from_mhz(20)))
            .expect("20 MHz divides the clock")
            .with_pin(p.rgb);
        let voltmeter = Voltmeter::new(p.adc);
        #[cfg(feature = "nanoc6")]
        let mut slots = slots(p.gpio1, p.gpio2, p.gpio7);
        #[cfg(not(feature = "nanoc6"))]
        let mut slots = slots(
            p.gpio0, p.gpio1, p.gpio2, p.gpio3, p.gpio4, p.gpio5, p.gpio6, p.gpio7, p.gpio8, p.gpio10, p.gpio11,
            p.gpio18, p.gpio19, p.gpio20, p.gpio21, p.gpio22, p.gpio23,
        );
        slots.iter_mut().for_each(|s| s.set(gpio::OFF, 0));
        Self {
            led,
            #[cfg(feature = "nanoc6")]
            _power: {
                let mut power = Flex::new(p.power);
                power.set_level(Level::High);
                power.set_output_enable(true);
                power
            },
            health: None,
            shown: None,
            identify_until: 0,
            lamp: gpio::pack(gpio::OFF, 0),
            button: Input::new(p.button, InputConfig::default().with_pull(Pull::Up)),
            pressed: Press::Ignored,
            sensor: TemperatureSensor::new(p.tsens, tsens::Config::default()).ok(),
            temperature: UNKNOWN,
            slots,
            voltmeter,
            next_sample: 0,
            now: 0,
        }
    }

    pub fn poll(&mut self, now: u64) {
        self.now = now;
        if now >= self.next_sample {
            self.next_sample = now + 500;
            if let Some(s) = &mut self.sensor {
                let t = s.get_temperature();
                let c = (t.to_celsius().unwrap_or_else(|| t.to_uncalibrated_celsius()) * 100.0) as i32;
                // Smooth the noise of the sensor.
                self.temperature = if self.temperature == UNKNOWN { c } else { (self.temperature * 3 + c) / 4 };
            }
            if let Some(v) = &mut self.voltmeter {
                for s in self.slots.iter_mut().filter(|s| s.mode == gpio::ANALOG) {
                    s.level = v.millivolts(s.number).unwrap_or(0);
                }
            }
        }
        self.pressed = match self.pressed {
            _ if self.button.is_high() => Press::None,
            Press::None => Press::Since(now),
            same => same,
        };
        let warning = matches!(self.pressed, Press::Since(t) if now - t >= WARN_MS);
        let blink = |color, half: u64| if (now / half).is_multiple_of(2) { color } else { 0 };
        let color = match self.health {
            _ if warning => blink(WARNING, 125),
            _ if now < self.identify_until => IDENTIFY,
            None => 0,
            _ if self.lamp == gpio::pack(gpio::OUTPUT, 1) => LAMP,
            Some(Health::Setup) => blink(BLUE, BLINK_MS),
            Some(Health::Busy) => blink(GREEN, BLINK_MS),
            Some(Health::Ok) => GREEN,
            Some(Health::Partial) => YELLOW,
            Some(Health::Failed) => RED,
        };
        if self.shown != Some(color) {
            self.shown = Some(color);
            self.show(color);
        }
    }

    /// Whether the button was held long enough to erase everything. Says so once.
    pub fn wants_reset(&mut self) -> bool {
        let held = matches!(self.pressed, Press::Since(t) if self.now - t >= HOLD_MS);
        if held {
            self.pressed = Press::Ignored;
        }
        held
    }

    pub fn identify(&mut self, now: u64) {
        self.identify_until = now + IDENTIFY_MS;
    }

    pub fn read(&mut self, id: u8) -> i32 {
        match id {
            TEMPERATURE => self.temperature,
            BUTTON => self.button.is_low() as i32,
            HEAP => esp_alloc::HEAP.free() as i32,
            UPTIME => (self.now / 1000) as i32,
            LED => self.lamp,
            _ => self.slot(id).map_or(UNKNOWN, |s| s.value()),
        }
    }

    pub fn write(&mut self, id: u8, value: i32) -> Status {
        let (mode, level) = msg::gpio::unpack(value);
        if id == LED {
            if !matches!(mode, gpio::OFF | gpio::OUTPUT) {
                return Status::BadRequest;
            }
            self.lamp = gpio::pack(mode, (mode == gpio::OUTPUT && level != 0) as u16);
            return Status::Ok;
        }
        let analog = ENTITIES.iter().any(|e| e.id == id && e.flags & ANALOG != 0);
        let allowed = mode < gpio::ANALOG || (mode == gpio::ANALOG && analog && self.voltmeter.is_some());
        match self.slot(id) {
            Some(s) if allowed => {
                s.set(mode, level);
                self.next_sample = 0;
                Status::Ok
            }
            Some(_) => Status::BadRequest,
            None => Status::Unsupported,
        }
    }

    /// The LED keeps its last color as long as it has power, so it needs an explicit end.
    pub fn dark(&mut self) {
        self.show(0);
    }

    fn slot(&mut self, id: u8) -> Option<&mut Slot> {
        let n = id.checked_sub(GPIO)?;
        self.slots.iter_mut().find(|s| s.number == n)
    }

    /// Drives one WS2812 LED: 24 bits, green first, 1.25 us each. One tick is 50 ns.
    fn show(&mut self, color: u32) {
        const ZERO: PulseCode = PulseCode::new(Level::High, 7, Level::Low, 18);
        const ONE: PulseCode = PulseCode::new(Level::High, 16, Level::Low, 9);
        let [brightness, r, g, b] = color.to_be_bytes().map(u32::from);
        let scale = |c: u32| c * brightness / 255;
        let bits = scale(g) << 16 | scale(r) << 8 | scale(b);
        let codes: [PulseCode; 24] = core::array::from_fn(|i| if bits >> (23 - i) & 1 != 0 { ONE } else { ZERO });
        let _ = self.led.transmit(&codes);
    }
}
