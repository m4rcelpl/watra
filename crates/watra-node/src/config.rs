//! Device settings and how they survive a power cut and a change of the firmware.
//!
//! After an update that fails, older firmware reads what newer firmware saved. So a new field goes to
//! the very end, and everything before it stays as it is, the header too. Old firmware ignores what
//! it does not know, new firmware takes a missing field for its default. [`VERSION`] only grows for a
//! change that older firmware must not read.

use alloc::{string::String, vec, vec::Vec};
use watra_proto::codec::{Reader, Writer};
use watra_proto::crypto::{Key, Rejected, device_id, sha256};

use crate::{
    apple::Apple,
    controls::{Control, Share},
};

const VERSION: u8 = 1;
const MAGIC: [u8; 4] = *b"WTRA";
pub const SECTOR: usize = 4096;
const HEADER: usize = 4 + 4 + 2 + 8;

#[derive(Clone, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String,
    pub password: String,
}

/// How the web panel gets out to the internet through Cloudflare.
#[derive(Clone, PartialEq, Eq)]
pub struct Tunnel {
    /// Where the panel is found. Only for people, the device does not need it.
    pub domain: String,
    pub account: String,
    pub secret: Vec<u8>,
    pub id: [u8; 16],
}

impl Tunnel {
    pub fn read(r: &mut Reader) -> Result<Self, Rejected> {
        Ok(Self { domain: r.str()?.into(), account: r.str()?.into(), secret: r.bytes()?.into(), id: r.array()? })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    pub secret: Key,
    pub hub: Option<Key>,
    pub name: String,
    pub wifi: Option<Wifi>,
    pub power_save: bool,
    pub daily: bool,
    /// Public keys of the phones that logged in with the PIN, the newest one last.
    pub phones: Vec<Key>,
    /// And of those that only know the password for Bluetooth.
    pub bluetooth_phones: Vec<Key>,
    pub tunnel: Option<Tunnel>,
    /// Opens the web panel. This and the next one are kept as `login::verifier`.
    pub pin: Option<Key>,
    /// Lets phones in over Bluetooth. Without it only the hub may use Bluetooth.
    pub bluetooth: Option<Key>,
    pub controls: Vec<Control>,
    /// Number of the control that was added last.
    pub last_control: u8,
    pub shares: Vec<Share>,
    /// The control in Apple Home, and who may use it there.
    pub apple: Option<Apple>,
    /// `device_id` of those phones and links whose key only works at home. It lies in a browser that got the page
    /// without HTTPS, so somebody in another network could pretend to be this device and read it.
    pub at_home: Vec<[u8; 4]>,
}

/// As many as fit into one field of the settings.
pub const PHONES: usize = 7;

impl Config {
    /// A factory-fresh device with a new identity.
    pub fn new(secret: Key) -> Self {
        Self {
            secret,
            hub: None,
            name: String::new(),
            wifi: None,
            power_save: false,
            daily: false,
            phones: Vec::new(),
            bluetooth_phones: Vec::new(),
            tunnel: None,
            pin: None,
            bluetooth: None,
            controls: Vec::new(),
            last_control: 0,
            shares: Vec::new(),
            apple: None,
            at_home: Vec::new(),
        }
    }

    /// Takes the marks of keys away that are not here any more.
    pub fn tidy(&mut self) {
        let Self { phones, shares, at_home, .. } = self;
        at_home.retain(|id| phones.iter().chain(shares.iter().map(|s| &s.key)).any(|k| device_id(k) == *id));
    }

    fn encode(&self) -> Result<Vec<u8>, Rejected> {
        let mut buf = vec![0; SECTOR - HEADER];
        let mut w = Writer::new(&mut buf);
        w.u8(VERSION).raw(&self.secret);
        w.bytes(self.hub.as_ref().map_or(&[], |k| &k[..])).bytes(self.name.as_bytes());
        w.u8(self.wifi.is_some() as u8);
        if let Some(n) = &self.wifi {
            w.bytes(n.ssid.as_bytes()).bytes(n.password.as_bytes());
        }
        w.u8(self.power_save as u8);
        // Here were phones, without a word on whether they knew the PIN.
        w.bytes(&[]);
        w.u8(self.tunnel.is_some() as u8);
        if let Some(t) = &self.tunnel {
            w.bytes(t.domain.as_bytes()).bytes(t.account.as_bytes()).bytes(&t.secret).raw(&t.id);
        }
        for password in [&self.pin, &self.bluetooth] {
            w.bytes(password.as_ref().map_or(&[], |k| &k[..]));
        }
        w.bytes(&self.phones.concat()).bytes(&self.bluetooth_phones.concat());
        w.u8(self.last_control).u8(self.controls.len() as u8);
        self.controls.iter().for_each(|c| c.write(&mut w));
        w.u8(self.shares.len() as u8);
        self.shares.iter().for_each(|s| s.write(&mut w));
        w.u8(self.apple.is_some() as u8);
        if let Some(a) = &self.apple {
            a.write(&mut w);
        }
        w.bytes(&self.at_home.concat());
        w.u8(self.daily as u8);
        let len = w.finish()?;
        buf.truncate(len);
        Ok(buf)
    }

    fn decode(data: &[u8]) -> Result<Self, Rejected> {
        let mut r = Reader(data);
        if r.u8()? != VERSION {
            return Err(Rejected);
        }
        let secret = r.array()?;
        let hub = match r.bytes()? {
            [] => None,
            k => Some(k.try_into().map_err(|_| Rejected)?),
        };
        let name = r.str()?.into();
        let wifi = match r.u8()? {
            0 => None,
            _ => Some(Wifi { ssid: r.str()?.into(), password: r.str()?.into() }),
        };
        // Settings saved before 0.2 end here.
        let power_save = r.u8().is_ok_and(|v| v != 0);
        // And here those from before the web panel. The phones in this place have to log in again.
        let _ = r.bytes();
        let tunnel = r.u8().is_ok_and(|v| v != 0).then(|| Tunnel::read(&mut r)).transpose()?;
        let mut password = || r.bytes().ok().and_then(|k| k.try_into().ok());
        let (pin, bluetooth) = (password(), password());
        let mut keys = || r.bytes().map(|k| k.as_chunks().0.to_vec()).unwrap_or_default();
        let (phones, bluetooth_phones) = (keys(), keys());
        // Those from before the controls end here.
        let last_control = r.u8().unwrap_or(0);
        let controls = (0..r.u8().unwrap_or(0)).map(|_| Control::read(&mut r)).collect::<Result<_, _>>()?;
        let shares = (0..r.u8().unwrap_or(0)).map(|_| Share::read(&mut r)).collect::<Result<_, _>>()?;
        // And those from before Apple Home here.
        let apple = r.u8().is_ok_and(|v| v != 0).then(|| Apple::read(&mut r)).transpose()?;
        // And those from before keys that only work at home here.
        let at_home = r.bytes().map(|ids| ids.as_chunks().0.to_vec()).unwrap_or_default();
        Ok(Self {
            secret,
            hub,
            name,
            wifi,
            power_save,
            daily: matches!(r.u8(), Ok(1)),
            phones,
            bluetooth_phones,
            tunnel,
            pin,
            bluetooth,
            controls,
            last_control,
            shares,
            apple,
            at_home,
        })
    }
}

/// There are settings, but this firmware cannot read them. Other firmware may, so they have to stay.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

/// Two flash sectors, 0 and 1.
pub trait Flash {
    /// Returns false when it did not work.
    fn read(&mut self, sector: usize, buf: &mut [u8]) -> bool;
    fn erase(&mut self, sector: usize);
    /// `data` starts at the beginning of the sector and its length is a multiple of 4.
    fn write(&mut self, sector: usize, data: &[u8]);
}

/// Keeps the newest settings in one sector and writes to the other one, so there is always
/// a complete copy.
pub struct Store<F> {
    pub flash: F,
    seq: u32,
    current: usize,
}

impl<F: Flash> Store<F> {
    /// None means that nothing was ever saved here. The newest copy counts even if it is unreadable:
    /// in an older one, somebody may still have rights that were taken away since.
    pub fn open(flash: F) -> (Self, Result<Option<Config>, Unreadable>) {
        let mut s = Self { flash, seq: 0, current: 1 };
        let mut newest = Ok(None);
        for sector in 0..2 {
            match s.load(sector) {
                Ok(Some((seq, config))) if newest == Ok(None) || seq > s.seq => {
                    (s.seq, s.current) = (seq, sector);
                    newest = config.map(Some).ok_or(Unreadable);
                }
                Ok(_) => (),
                Err(Unreadable) => return (s, Err(Unreadable)),
            }
        }
        (s, newest)
    }

    /// The number of the copy in this sector and what it says, if this firmware understands it. None if
    /// there is no complete one, as after a power cut. No firmware could read that.
    fn load(&mut self, sector: usize) -> Result<Option<(u32, Option<Config>)>, Unreadable> {
        let mut buf = vec![0; SECTOR];
        if !self.flash.read(sector, &mut buf) {
            return Err(Unreadable);
        }
        Ok(complete(&buf).ok().map(|(seq, body)| (seq, Config::decode(body).ok())))
    }

    /// Erases everything. The older copy goes first, so that a power cut does not bring it back.
    pub fn clear(&mut self) {
        self.flash.erase(self.current ^ 1);
        self.flash.erase(self.current);
    }

    /// `wipe` also erases the old copy, so that secrets do not stay in flash. Returns false when the
    /// new one cannot be read back, and then the old one stays.
    pub fn save(&mut self, config: &Config, wipe: bool) -> bool {
        let Ok(body) = config.encode() else { return false };
        let old = self.current;
        self.current ^= 1;
        self.seq += 1;
        let mut buf = vec![0xff; (HEADER + body.len()).next_multiple_of(4)];
        buf[..4].copy_from_slice(&MAGIC);
        buf[4..8].copy_from_slice(&self.seq.to_le_bytes());
        buf[8..10].copy_from_slice(&(body.len() as u16).to_le_bytes());
        buf[10..18].copy_from_slice(&checksum(self.seq, &body));
        buf[18..18 + body.len()].copy_from_slice(&body);
        self.flash.erase(self.current);
        self.flash.write(self.current, &buf);
        let saved = matches!(self.load(self.current), Ok(Some((seq, Some(c)))) if seq == self.seq && c == *config);
        if !saved {
            // Perhaps only the reading went wrong. Then the next start would take what we say failed.
            self.flash.erase(self.current);
            self.current = old;
        } else if wipe {
            self.flash.erase(old);
        }
        saved
    }
}

/// The number and the settings in a sector, if they were written to the end.
fn complete(sector: &[u8]) -> Result<(u32, &[u8]), Rejected> {
    let mut r = Reader(sector);
    let (magic, seq) = (r.array()?, r.u32()?);
    let len = u16::from_le_bytes(r.array()?);
    let sum: [u8; 8] = r.array()?;
    let body = r.take(len.into())?;
    if magic == MAGIC && sum == checksum(seq, body) { Ok((seq, body)) } else { Err(Rejected) }
}

fn checksum(seq: u32, body: &[u8]) -> [u8; 8] {
    let h = sha256(&[&seq.to_le_bytes(), body]);
    [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{CONTROLS, SHARES};
    use watra_hap::{PAIRINGS, Pairing};

    #[derive(Clone)]
    pub struct Ram(pub Vec<Vec<u8>>);
    impl Flash for Ram {
        fn read(&mut self, s: usize, buf: &mut [u8]) -> bool {
            buf.copy_from_slice(&self.0[s][..buf.len()]);
            true
        }
        fn erase(&mut self, s: usize) {
            self.0[s].fill(0xff);
        }
        fn write(&mut self, s: usize, data: &[u8]) {
            assert!(data.len().is_multiple_of(4) && self.0[s][..data.len()].iter().all(|b| *b == 0xff));
            self.0[s][..data.len()].copy_from_slice(data);
        }
    }

    /// Writes nothing any more when the second part is true, and reads nothing with the third.
    struct Worn(Ram, bool, bool);
    impl Flash for Worn {
        fn read(&mut self, s: usize, buf: &mut [u8]) -> bool {
            self.0.read(s, buf) && !self.2
        }
        fn erase(&mut self, s: usize) {
            self.0.erase(s);
        }
        fn write(&mut self, s: usize, data: &[u8]) {
            if !self.1 {
                self.0.write(s, data);
            }
        }
    }

    #[test]
    fn reads_settings_of_older_firmware() {
        let old = Config::new([7; 32]);
        let mut body = old.encode().unwrap();
        for _ in [
            "daily",
            "at_home",
            "apple",
            "shares",
            "controls",
            "last_control",
            "bluetooth_phones",
            "phones",
            "bluetooth",
            "pin",
            "tunnel",
            "old phones",
            "power_save",
        ] {
            body.pop();
            assert!(Config::decode(&body).unwrap() == old);
        }
        // Phones from before the two kinds were told apart: nobody knows what they may do.
        body.extend([0, 32]);
        body.extend([5; 32]);
        body.extend([0, 32]);
        body.extend([3; 32]);
        body.push(0);
        let c = Config::decode(&body).unwrap();
        assert!(c.pin == Some([3; 32]) && c.phones.is_empty() && c.bluetooth_phones.is_empty());
    }

    /// If this fails, firmware that is out there cannot read the settings any more. See the top.
    #[test]
    fn the_format_only_grows_at_the_end() {
        let parts: [&[u8]; 23] = [
            &[1],
            &[7; 32],
            &[&[32], &[8; 32][..]].concat(),
            b"\x05Salon",
            b"\x01\x04home\x08password",
            &[1],
            &[0],
            b"\x01\x03a.b\x01c\x02\x09\x09",
            &[2; 16],
            &[&[32], &[3; 32][..]].concat(),
            &[&[32], &[4; 32][..]].concat(),
            &[&[64], &[5; 64][..]].concat(),
            &[&[32], &[6; 32][..]].concat(),
            &[201],
            &[1, 201, 104, 1, 0xf4, 1],
            b"\x04Gate",
            &[1],
            &[10; 32],
            b"\xc9\x03Ala",
            b"\x01\xc9\x0a482-19-375\x01\x02ab",
            &[11; 32],
            &[1],
            &[8, 1, 2, 3, 4, 5, 6, 7, 8],
        ];
        let c = Config {
            hub: Some([8; 32]),
            name: "Salon".into(),
            wifi: Some(Wifi { ssid: "home".into(), password: "password".into() }),
            power_save: true,
            tunnel: Some(Tunnel { domain: "a.b".into(), account: "c".into(), secret: vec![9; 2], id: [2; 16] }),
            pin: Some([3; 32]),
            bluetooth: Some([4; 32]),
            phones: vec![[5; 32]; 2],
            bluetooth_phones: vec![[6; 32]],
            last_control: 201,
            controls: vec![Control { id: 201, pin: 104, inverted: true, pulse_ms: 500, name: "Gate".into() }],
            shares: vec![Share { key: [10; 32], control: 201, name: "Ala".into() }],
            apple: Some(Apple {
                control: 201,
                code: "482-19-375".into(),
                pairings: vec![Pairing { id: "ab".into(), key: [11; 32], admin: true }],
            }),
            at_home: vec![[1, 2, 3, 4], [5, 6, 7, 8]],
            ..Config::new([7; 32])
        };
        let mut body = parts.concat();
        assert!(c.encode().unwrap().starts_with(&body));
        assert!(Config::decode(&body).unwrap() == c);
        body.push(1);
        let c = Config { daily: true, ..c };
        assert_eq!(c.encode().unwrap(), body);
        // What newer firmware adds.
        body.extend([1, 2, 3]);
        assert!(Config::decode(&body).unwrap() == c);
    }

    /// A complete copy that only other firmware understands.
    fn foreign(seq: u32) -> Vec<u8> {
        let body = [VERSION + 1; 40];
        let mut sector = [&MAGIC[..], &seq.to_le_bytes(), &[40, 0], &checksum(seq, &body), &body].concat();
        sector.resize(SECTOR, 0xff);
        sector
    }

    #[test]
    fn tells_unreadable_settings_from_none() {
        let blank = vec![0xff; SECTOR];
        let open = |a: &[u8], b: &[u8]| Store::open(Ram(vec![a.to_vec(), b.to_vec()])).1;
        // A new board, one with the leftovers of another system, and one unplugged during the first save.
        assert!(open(&blank, &blank) == Ok(None));
        assert!(open(&[0x5a; SECTOR], &[0; SECTOR]) == Ok(None));
        let mut torn = foreign(1);
        torn[30..].fill(0xff);
        assert!(open(&torn, &blank) == Ok(None));

        assert!(open(&foreign(1), &blank) == Err(Unreadable));
        assert!(open(&torn, &foreign(1)) == Err(Unreadable));
        let c = Config::new([7; 32]);
        let (mut store, _) = Store::open(Ram(vec![blank.clone(); 2]));
        assert!(store.save(&c, false) && store.save(&c, false));
        let [_, ours] = &store.flash.0[..] else { panic!() };
        // Only the newest copy counts, in both sectors.
        for (seq, expected) in [(1, Ok(Some(c))), (3, Err(Unreadable))] {
            assert!(open(&foreign(seq), ours) == expected && open(ours, &foreign(seq)) == expected);
        }

        // Flash that does not answer says nothing about what is in it.
        assert!(Store::open(Worn(Ram(vec![blank.clone(); 2]), false, true)).1 == Err(Unreadable));
    }

    #[test]
    fn clearing_never_brings_the_older_copy_back() {
        /// Loses power after the first erase.
        struct Cut(Ram, bool);
        impl Flash for Cut {
            fn read(&mut self, s: usize, buf: &mut [u8]) -> bool {
                self.0.read(s, buf)
            }
            fn erase(&mut self, s: usize) {
                if !core::mem::replace(&mut self.1, true) {
                    self.0.erase(s);
                }
            }
            fn write(&mut self, _: usize, _: &[u8]) {}
        }
        let (mut store, _) = Store::open(Ram(vec![vec![0xff; SECTOR]; 2]));
        assert!(store.save(&Config::new([7; 32]), false));
        for newest in 0..2 {
            let mut sectors = vec![store.flash.0[0].clone(); 2];
            sectors[newest] = foreign(9);
            let (mut cut, _) = Store::open(Cut(Ram(sectors.clone()), false));
            cut.clear();
            assert!(Store::open(cut.flash.0).1 == Err(Unreadable));
            let (mut whole, _) = Store::open(Ram(sectors));
            whole.clear();
            assert!(Store::open(whole.flash).1 == Ok(None));
        }
    }

    #[test]
    fn the_longest_settings_fit() {
        let text = |n| "x".repeat(n);
        let c = Config {
            hub: Some([8; 32]),
            name: text(crate::NAME),
            wifi: Some(Wifi { ssid: text(32), password: text(63) }),
            phones: vec![[5; 32]; PHONES],
            bluetooth_phones: vec![[6; 32]; PHONES],
            pin: Some([3; 32]),
            bluetooth: Some([4; 32]),
            tunnel: Some(Tunnel { domain: text(100), account: text(64), secret: vec![1; 64], id: [2; 16] }),
            controls: (0..CONTROLS as u8)
                .map(|id| Control { id, pin: id, inverted: true, pulse_ms: 500, name: text(crate::NAME) })
                .collect(),
            shares: (0..SHARES as u8).map(|n| Share { key: [n; 32], control: 0, name: text(crate::NAME) }).collect(),
            apple: Some(Apple {
                control: 0,
                code: text(10),
                pairings: (0..PAIRINGS as u8).map(|n| Pairing { id: text(36), key: [n; 32], admin: true }).collect(),
            }),
            at_home: vec![[1; 4]; PHONES + SHARES],
            ..Config::new([7; 32])
        };
        let (mut store, _) = Store::open(Ram(vec![vec![0xff; SECTOR]; 2]));
        assert!(store.save(&c, false));
        assert!(Store::open(store.flash).1 == Ok(Some(c.clone())));
    }

    #[test]
    fn a_failed_write_keeps_the_old_settings() {
        let (mut store, _) = Store::open(Worn(Ram(vec![vec![0xff; SECTOR]; 2]), false, false));
        let mut c = Config::new([7; 32]);
        assert!(store.save(&c, true));
        store.flash.1 = true;
        c.name = "new".into();
        assert!(!store.save(&c, true) && !store.save(&c, true));
        // Written, but not to be read for a moment: a restart must not bring it to life.
        (store.flash.1, store.flash.2) = (false, true);
        assert!(!store.save(&c, false));
        store.flash.2 = false;
        assert!(Store::open(store.flash).1 == Ok(Some(Config::new([7; 32]))));
    }

    #[test]
    fn survives_power_loss_and_wipes() {
        let (mut store, none) = Store::open(Ram(vec![vec![0xff; SECTOR]; 2]));
        assert!(none == Ok(None));
        let mut c = Config::new([7; 32]);
        store.save(&c, false);
        c.hub = Some([8; 32]);
        c.name = "Salon".into();
        c.wifi = Some(Wifi { ssid: "a".into(), password: "b".into() });
        c.power_save = true;
        c.phones = vec![[5; 32]; PHONES];
        c.pin = Some([3; 32]);
        c.bluetooth = Some([4; 32]);
        c.tunnel = Some(Tunnel { domain: "a.b".into(), account: "c".into(), secret: vec![1; 32], id: [2; 16] });
        store.save(&c, false);
        assert!(Store::open(store.flash.clone()).1 == Ok(Some(c.clone())));

        // Power lost in the middle of the next write: the previous copy is used.
        let mut cut = store.flash.clone();
        cut.erase(store.current ^ 1);
        cut.0[store.current ^ 1][..8].copy_from_slice(b"WTRA\x09\0\0\0");
        assert!(Store::open(cut).1 == Ok(Some(c.clone())));

        store.save(&Config::new([9; 32]), true);
        assert!(store.flash.0.iter().all(|s| !s.windows(32).any(|w| w == [7; 32])));
        assert!(Store::open(store.flash).1 == Ok(Some(Config::new([9; 32]))));
    }
}
