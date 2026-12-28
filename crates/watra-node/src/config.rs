//! Device settings and how they survive a power cut.

use alloc::{string::String, vec, vec::Vec};
use watra_proto::codec::{Reader, Writer};
use watra_proto::crypto::{Key, Rejected, sha256};

use crate::controls::{Control, Share};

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
    /// Shared with Home Assistant, which speaks to us like to an ESPHome device. Without it that is off.
    pub ha: Option<Key>,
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
            phones: Vec::new(),
            bluetooth_phones: Vec::new(),
            tunnel: None,
            pin: None,
            bluetooth: None,
            controls: Vec::new(),
            last_control: 0,
            shares: Vec::new(),
            ha: None,
        }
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
        w.bytes(self.ha.as_ref().map_or(&[], |k| &k[..]));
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
        // And those from before Home Assistant here.
        let ha = match r.bytes() {
            Err(_) | Ok([]) => None,
            Ok(k) => Some(k.try_into().map_err(|_| Rejected)?),
        };
        Ok(Self {
            secret,
            hub,
            name,
            wifi,
            power_save,
            phones,
            bluetooth_phones,
            tunnel,
            pin,
            bluetooth,
            controls,
            last_control,
            shares,
            ha,
        })
    }
}

/// Two flash sectors, 0 and 1.
pub trait Flash {
    fn read(&mut self, sector: usize, buf: &mut [u8]);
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
    pub fn open(flash: F) -> (Self, Option<Config>) {
        let mut s = Self { flash, seq: 0, current: 1 };
        let mut best = None;
        for sector in 0..2 {
            if let Some((seq, config)) = s.load(sector)
                && (best.is_none() || seq > s.seq)
            {
                (s.seq, s.current) = (seq, sector);
                best = Some(config);
            }
        }
        (s, best)
    }

    fn load(&mut self, sector: usize) -> Option<(u32, Config)> {
        let mut buf = vec![0; SECTOR];
        self.flash.read(sector, &mut buf);
        let mut r = Reader(&buf);
        if r.array().ok()? != MAGIC {
            return None;
        }
        let seq = r.u32().ok()?;
        let len = u16::from_le_bytes(r.array().ok()?) as usize;
        let sum: [u8; 8] = r.array().ok()?;
        let body = r.take(len).ok()?;
        (sum == checksum(seq, body)).then(|| Config::decode(body).ok().map(|c| (seq, c)))?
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
        let saved = self.load(self.current).is_some_and(|(seq, c)| seq == self.seq && c == *config);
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

fn checksum(seq: u32, body: &[u8]) -> [u8; 8] {
    let h = sha256(&[&seq.to_le_bytes(), body]);
    [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{CONTROLS, SHARES};

    #[derive(Clone)]
    pub struct Ram(pub Vec<Vec<u8>>);
    impl Flash for Ram {
        fn read(&mut self, s: usize, buf: &mut [u8]) {
            buf.copy_from_slice(&self.0[s][..buf.len()]);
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
        fn read(&mut self, s: usize, buf: &mut [u8]) {
            self.0.read(s, buf);
            if self.2 {
                buf.fill(0);
            }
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
            "ha",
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

    #[test]
    fn a_damaged_key_of_home_assistant_is_refused() {
        let good = Config { ha: Some([9; 32]), ..Config::new([7; 32]) }.encode().unwrap();
        assert!(Config::decode(&good).unwrap().ha == Some([9; 32]));
        // Of a wrong length: not the same as a device without one.
        for len in [31, 33] {
            let mut body = good.clone();
            let at = body.len() - 33;
            body[at] = len;
            body.resize(at + 1 + len as usize, 9);
            assert!(Config::decode(&body).is_err());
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
            ha: Some([9; 32]),
            ..Config::new([7; 32])
        };
        let (mut store, _) = Store::open(Ram(vec![vec![0xff; SECTOR]; 2]));
        assert!(store.save(&c, false));
        assert!(Store::open(store.flash).1.unwrap() == c);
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
        assert!(Store::open(store.flash).1.unwrap() == Config::new([7; 32]));
    }

    #[test]
    fn survives_power_loss_and_wipes() {
        let (mut store, none) = Store::open(Ram(vec![vec![0xff; SECTOR]; 2]));
        assert!(none.is_none());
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
        assert!(Store::open(store.flash.clone()).1.unwrap() == c);

        // Power lost in the middle of the next write: the previous copy is used.
        let mut cut = store.flash.clone();
        cut.erase(store.current ^ 1);
        cut.0[store.current ^ 1][..8].copy_from_slice(b"WTRA\x09\0\0\0");
        assert!(Store::open(cut).1.unwrap() == c);

        store.save(&Config::new([9; 32]), true);
        assert!(store.flash.0.iter().all(|s| !s.windows(32).any(|w| w == [7; 32])));
        assert!(Store::open(store.flash).1.unwrap().hub.is_none());
    }
}
