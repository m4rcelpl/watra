//! Plaintext messages inside a sealed packet.
//!
//! A device describes itself with a list of entities, so the hub and the front end need no
//! knowledge of a particular board.

use crate::codec::{Reader, Writer};
use crate::crypto::Rejected;

/// `[REQ][id u64][op u8][arguments]`
pub const REQ: u8 = 1;
/// `[RESP][id u64][status u8][data]`
pub const RESP: u8 = 2;
/// `[PING][hub time u32]`, answered with `[PONG][same time]`.
pub const PING: u8 = 3;
pub const PONG: u8 = 4;
/// `[STATE][seq u32]` and then the same as the answer to [`Op::State`], pushed on every live link.
pub const STATE: u8 = 5;
/// `[SCAN][count u8]([rssi i8][secured u8][ssid])*`
pub const SCAN: u8 = 6;
/// `[NET][NetState u8][ip 4][ssid][detail][web panel on u8][TunnelState u8][domain][detail of the tunnel]`
/// `[Bluetooth for phones on u8][trying a network u8][network that did not work][why]`
pub const NET: u8 = 7;
/// `[SLEEP][seconds u32]`: the device turns its radios off now and is back after this time.
pub const SLEEP: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Op {
    /// Answers with [`encode_info`].
    Info = 1,
    /// Asks for a STATE and a NET push.
    Refresh = 2,
    /// `[entity u8][value i32][until u32]`. The last one is on the clock that comes with the state, at
    /// most [`PRESS_MS`] ahead: a control does nothing after that, or without it.
    Set = 3,
    Identify = 4,
    /// `[name]`
    Rename = 5,
    /// Starts a scan. The result comes later as SCAN.
    WifiScan = 6,
    /// `[ssid][password]`: tries this network. The settings change only when it works, and until
    /// then NET says that the device is trying.
    WifiSet = 7,
    WifiClear = 8,
    Reboot = 9,
    /// Forgets the hub. A device that has a PIN keeps working alone, any other one starts anew.
    Unpair = 10,
    /// Answers with `[count u8]([entity u8][value i32])*[clock u32][revision u8]`, for a phone that
    /// gets no pushes. The clock counts milliseconds. Another revision than in [`Info`] means that the
    /// device describes itself differently now.
    State = 12,
    /// `[domain][account][secret][tunnel id 16]`: also serves the web panel through Cloudflare
    /// Tunnel. Without arguments it stops and forgets the secret.
    Tunnel = 13,
    /// `[PIN]`: opens the web panel. All phones have to log in again. Empty turns the panel off.
    Pin = 14,
    /// `[password]`: phones may connect over Bluetooth. Empty turns that off.
    Bluetooth = 15,
    /// Answers with the content of NET, and then with that of SCAN if there is one.
    Net = 16,
    /// `[name][ssid][password][PIN][Bluetooth password or empty]`: everything that a new device
    /// needs. Kept only when the network works.
    Setup = 17,
    /// Erases every setting and restarts.
    Reset = 18,
    History = 19,
    /// `[entity or 0 u8][pin u8][1 if inverted u8][pulse in ms u16][name]`: gives a pin a name and
    /// a button, or changes that. Answers with the entity. `[entity]` alone removes it.
    Control = 20,
    /// `[public key 32][entity u8][name]`: lets one more person use one control and nothing else. With
    /// `[1 u8]` at the end the key works only at home, because it was made or sent without HTTPS.
    /// `[device_id of the key 4]` alone ends that.
    Share = 21,
    /// Answers with `[count u8]([entity][pin][inverted][pulse u16][name])*`, and then with
    /// `[count u8]([device_id of the key 4][entity][name])*`.
    Controls = 22,
    /// New firmware, see [`update`].
    Update = 23,
    /// `[control]`: shows this one in Apple Home, and nobody who used another one there may go on.
    /// `[0]` ends it, and nothing only asks. Answers with `[control or 0 u8][phones and home hubs u8]`
    /// and then, until the first one of them is in, `[code][text of the QR code]`, or both empty.
    Apple = 24,
}

/// The arguments of [`Op::Update`] begin with one of these, or are empty to only ask. The answer is
/// always a [`update::Report`]. Whoever lost the connection reads there how to go on.
pub mod update {
    use crate::{
        codec::{Reader, Writer},
        crypto::Rejected,
    };

    /// Bytes of the signed beginning of a file, before the image.
    pub const HEAD: usize = 128;
    /// `[beginning of the file]`, see `watra_node::release`. The same one again changes nothing.
    pub const BEGIN: u8 = 1;
    /// `[number u32][offset u32][piece]`, in order, each as long as [`PIECE`] except the last.
    pub const WRITE: u8 = 2;
    /// `[number u32][optional expected SHA-256]`: checks the whole, and restarts into it.
    pub const INSTALL: u8 = 3;
    /// `[number u32]`: the firmware that runs is good. Without this the older one comes back.
    pub const CONFIRM: u8 = 4;
    pub const CHECK: u8 = 5;
    pub const DAILY: u8 = 6;
    pub const DOWNLOAD: u8 = 7;
    /// `[number u32][expected SHA-256]`. Checks the complete transfer without making it bootable.
    pub const VERIFY: u8 = 8;
    pub const PIECE: usize = 1024;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    #[repr(u8)]
    pub enum Refusal {
        /// Damaged, or not from the owner of the key.
        NotSigned = 1,
        OtherModel = 2,
        /// Not newer than what runs. Old firmware may have holes that are known by now.
        Old = 3,
        TooBig = 4,
        /// A relay is on for a moment, or the device restarts. Ask again soon.
        Busy = 5,
        /// What runs is not confirmed yet, and the only other place holds the way back.
        OnTrial = 6,
        /// No such step, or not the turn of this one.
        Unexpected = 7,
        /// What came is not what was signed. It has to come again from the beginning.
        Damaged = 8,
        /// The flash does not work.
        Failed = 9,
    }
    /// The same for people who read JSON, from the first one on.
    pub const NAMES: [&str; 9] =
        ["not_signed", "other_model", "old_release", "too_big", "busy", "on_trial", "out_of_turn", "damaged", "failed"];

    /// `[refusal u8][left u16][running u32][coming u32][received u32]`
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct Report {
        /// 0, or a [`Refusal`] of what was just asked for.
        pub refusal: u8,
        /// Seconds until the older firmware comes back. 0 when what runs is confirmed.
        pub left: u16,
        /// Number of the release that runs, 0 for firmware without one.
        pub running: u32,
        /// Number of the release that is coming, or 0, and how many bytes of its image are here.
        pub coming: u32,
        pub received: u32,
    }

    impl Report {
        pub fn write(&self, w: &mut Writer) {
            w.u8(self.refusal).raw(&self.left.to_le_bytes()).u32(self.running).u32(self.coming).u32(self.received);
        }
        pub fn read(data: &[u8]) -> Result<Self, Rejected> {
            let mut r = Reader(data);
            Ok(Self {
                refusal: r.u8()?,
                left: u16::from_le_bytes(r.array()?),
                running: r.u32()?,
                coming: r.u32()?,
                received: r.u32()?,
            })
        }
    }
}

/// What people take when they want a password that they cannot forget.
const COMMON: [&str; 12] = [
    "qwerty",
    "asdfgh",
    "zxcvbn",
    "password",
    "haslo",
    "has\u{142}o",
    "102030",
    "123654",
    "147258",
    "147852",
    "159357",
    "159753",
];

/// Whether this may protect a device: not short, and not the first thing that everybody tries. The pages
/// have the same rule, see `checkPassword` in `web/app.js`.
pub fn is_good_password(p: &str) -> bool {
    // 890123 is a row as well.
    let next = |a: char, b: char| b as u32 == a as u32 + 1 || (a, b) == ('9', '0');
    let pairs = || p.chars().zip(p.chars().skip(1));
    let row = pairs().all(|(a, b)| next(a, b)) || pairs().all(|(a, b)| next(b, a));
    // Without this, 112233 and 121212 would pass.
    let different = p.chars().enumerate().filter(|(i, c)| !p.chars().take(*i).any(|o| o == *c)).count();
    let part = |at: usize, len: usize| p.get(at..at + len);
    let common = COMMON
        .iter()
        .any(|c| (0..p.len()).any(|at| part(at, c.len()).is_some_and(|part| part.eq_ignore_ascii_case(c))));
    p.chars().count() >= 6 && p.len() <= 64 && different >= 4 && !row && !common
}

impl Op {
    pub fn from_u8(v: u8) -> Option<Self> {
        use Op::*;
        [
            Info, Refresh, Set, Identify, Rename, WifiScan, WifiSet, WifiClear, Reboot, Unpair, State, Tunnel, Pin,
            Bluetooth, Net, Setup, Reset, History, Control, Share, Controls, Update, Apple,
        ]
        .into_iter()
        .find(|op| *op as u8 == v)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Status {
    Ok = 0,
    BadRequest = 1,
    Unsupported = 2,
    /// The request is older than one already executed, so it was held back or replayed.
    Stale = 3,
    Failed = 4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    Sensor = 0,
    Binary = 1,
    /// `0xLLRRGGBB`, where LL is the brightness and 0 means off.
    Light = 2,
    /// See [`gpio`].
    Gpio = 3,
    /// 0 or 1.
    Switch = 4,
    /// [`PRESS`] starts it, and it ends by itself. The value is 1 meanwhile.
    Button = 5,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Unit {
    None = 0,
    CentiCelsius = 1,
    Dbm = 2,
    Bytes = 3,
    Seconds = 4,
}

/// Shown under diagnostics.
pub const DIAGNOSTIC: u8 = 1;
/// The pin can measure voltage.
pub const ANALOG: u8 = 2;
/// The chip reads this pin when it starts, so a relay must not hold it.
pub const START: u8 = 4;
/// The pin belongs to a control, so nobody can set it directly.
pub const USED: u8 = 8;

/// The value that presses a button. Not 1, which switches a switch on: a page may not know yet that
/// the owner has made one out of the other.
pub const PRESS: i32 = 2;

/// A command for a control is worthless after this long. Longer than a slow phone network needs, and
/// short enough that nobody has left the gate yet.
pub const PRESS_MS: u32 = 6_000;

/// Entity of the power saving switch, the same on every board: the hub may keep a change of it
/// for a sleeping device.
pub const POWER_SAVE: u8 = 7;

/// Name of the pin that is the light on the board. A control for it never works the other way round.
pub const LED: &str = "led";

/// Value of a sensor that has nothing to report yet.
pub const UNKNOWN: i32 = i32::MIN;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entity<'a> {
    pub id: u8,
    pub kind: u8,
    pub unit: u8,
    pub flags: u8,
    pub name: &'a str,
}

/// Value of a GPIO entity: mode in the low byte, level or millivolts above it.
pub mod gpio {
    pub const OFF: u8 = 0;
    pub const INPUT: u8 = 1;
    pub const PULL_UP: u8 = 2;
    pub const PULL_DOWN: u8 = 3;
    pub const OUTPUT: u8 = 4;
    pub const ANALOG: u8 = 5;

    pub fn pack(mode: u8, level: u16) -> i32 {
        mode as i32 | (level as i32) << 8
    }
    pub fn unpack(v: i32) -> (u8, u16) {
        (v as u8, (v >> 8) as u16)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum NetState {
    /// No network is configured.
    Off = 0,
    Connecting = 1,
    /// Connected and has an address.
    Online = 2,
    /// The last attempt failed. Retries go on.
    Failed = 3,
}

/// Of the way from the internet to the web panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum TunnelState {
    Off = 0,
    Connecting = 1,
    Online = 2,
}

pub struct Info<'a> {
    pub name: &'a str,
    pub model: &'a str,
    pub firmware: &'a str,
    pub mac: [u8; 6],
    /// Changes with everything above and with the entities.
    pub revision: u8,
}

pub fn encode_info(w: &mut Writer, info: &Info, entities: &[Entity]) {
    w.bytes(info.name.as_bytes()).bytes(info.model.as_bytes()).bytes(info.firmware.as_bytes());
    w.raw(&info.mac).u8(entities.len() as u8);
    for e in entities {
        w.u8(e.id).u8(e.kind).u8(e.unit).u8(e.flags).bytes(e.name.as_bytes());
    }
    w.u8(info.revision);
}

pub fn decode_info<'a>(data: &'a [u8], mut entity: impl FnMut(Entity<'a>)) -> Result<Info<'a>, Rejected> {
    let mut r = Reader(data);
    let mut info = Info { name: r.str()?, model: r.str()?, firmware: r.str()?, mac: r.array()?, revision: 0 };
    for _ in 0..r.u8()? {
        entity(Entity { id: r.u8()?, kind: r.u8()?, unit: r.u8()?, flags: r.u8()?, name: r.str()? });
    }
    // Older firmware ends here.
    info.revision = r.u8().unwrap_or(0);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn info_roundtrip_and_truncation() {
        let e = [Entity { id: 1, kind: 2, unit: 3, flags: 4, name: "GPIO4" }];
        let mut buf = [0; 128];
        let mut w = Writer::new(&mut buf);
        encode_info(&mut w, &Info { name: "n", model: "m", firmware: "f", mac: [1; 6], revision: 9 }, &e);
        let n = w.finish().unwrap();
        let mut got = Vec::new();
        let info = decode_info(&buf[..n], |x| got.push(x)).unwrap();
        assert_eq!((info.name, info.revision), ("n", 9));
        assert_eq!(got, e);
        assert_eq!(decode_info(&buf[..n - 1], |_| ()).unwrap().revision, 0);
        for i in 0..n - 1 {
            assert!(decode_info(&buf[..i], |_| ()).is_err());
        }
    }

    #[test]
    fn obvious_passwords_are_refused() {
        for bad in [
            "",
            "12345",
            "123456",
            "654321",
            "000000",
            "aaaaaaaa",
            "abcdef",
            "890123",
            "210987",
            "121212",
            "123123",
            "112233",
            "111112",
            "qwerty12",
            "Password1",
            "haslo123",
            "Has\u{142}o123",
            "147258",
        ] {
            assert!(!is_good_password(bad), "{bad}");
        }
        for good in ["123457", "284617", "brama7", "zażółć", "123321x", "garaz-77", "774615"] {
            assert!(is_good_password(good), "{good}");
        }
    }

    #[test]
    fn gpio_values() {
        assert_eq!(gpio::unpack(gpio::pack(gpio::ANALOG, 3300)), (gpio::ANALOG, 3300));
    }
}
