//! Files of the hub: its identity, the paired devices and the access key of the front end.
//!
//! Everything is readable by the owner only.

use crate::json::Json;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
use watra_proto::{crypto::Key, noise::Keypair};

#[cfg(unix)]
use std::{
    io::Read,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
};

#[cfg(windows)]
pub fn random() -> Key {
    let mut key = [0; 32];
    getrandom::fill(&mut key).expect("the system has a random source");
    key
}

#[cfg(unix)]
pub fn random() -> Key {
    let mut key = [0; 32];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut key)).expect("the system has a random source");
    key
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if text.len() != 2 * N || !text.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Saved {
    pub public: Key,
    pub name: String,
    /// Last address on the local network, a hint for the next start.
    pub ip: Option<[u8; 4]>,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.recursive(true).create(dir)?;
        Ok(Self { dir: dir.into() })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Reads a 32 byte secret, or makes one on the first start.
    fn secret(&self, name: &str) -> io::Result<Key> {
        match fs::read_to_string(self.path(name)) {
            // A damaged key must not be replaced silently: every device would be lost.
            Ok(text) => unhex(text.trim()).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, format!("{name} is damaged, restore it from a backup"))
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let key = random();
                self.write(name, &hex(&key))?;
                Ok(key)
            }
            Err(e) => Err(e),
        }
    }

    pub fn identity(&self) -> io::Result<Keypair> {
        self.secret("hub.key").map(Keypair::from_secret)
    }

    pub fn access_key(&self) -> io::Result<Key> {
        self.secret("access.key")
    }

    pub fn devices(&self) -> io::Result<Vec<Saved>> {
        let text = match fs::read_to_string(self.path("devices.json")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            r => r?,
        };
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "devices.json is damaged");
        Json::parse(&text)
            .ok_or_else(damaged)?
            .list()
            .iter()
            .map(|d| {
                Some(Saved {
                    public: unhex(d.get("public").str()?)?,
                    name: d.get("name").str()?.into(),
                    ip: d.get("ip").str().and_then(unhex),
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(damaged)
    }

    pub fn save_devices(&self, devices: &[Saved]) -> io::Result<()> {
        let list: Vec<Json> = devices
            .iter()
            .map(|d| crate::map! { "public": hex(&d.public), "name": d.name.as_str(), "ip": d.ip.map(|ip| hex(&ip)) })
            .collect();
        self.write("devices.json", &Json::from(list).to_string())
    }

    /// Replaces the file in one step, so a crash leaves the old or the new one.
    fn write(&self, name: &str, text: &str) -> io::Result<()> {
        let temp = self.path(&format!("{name}.new"));
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        let mut f = options.write(true).create(true).truncate(true).open(&temp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        // Windows does not rename an open file.
        drop(f);
        fs::rename(temp, self.path(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keeps_secrets_private_and_stable() {
        let dir = std::env::temp_dir().join(format!("watra-store-{}", std::process::id()));
        let s = Store::open(&dir).unwrap();
        let key = s.access_key().unwrap();
        assert_eq!(s.access_key().unwrap(), key);
        assert_eq!(fs::metadata(s.path("access.key")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let d = vec![Saved { public: [5; 32], name: "Salon \"1\"".into(), ip: Some([1, 2, 3, 4]) }];
        assert!(s.devices().unwrap().is_empty());
        s.save_devices(&d).unwrap();
        assert_eq!(s.devices().unwrap(), d);
        fs::write(s.path("hub.key"), "xx").unwrap();
        assert!(s.identity().is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
