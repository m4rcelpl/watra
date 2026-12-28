//! One control as a switch in Apple Home.
//!
//! This is not the session of Watra, because Apple decides how its phones talk, see `watra_hap`. So it
//! opens as little as a link does: whoever is let in there may use this one control, and see its state.

use alloc::{string::String, vec::Vec};
use watra_hap::{Device, PAIRINGS, Pairing, Server, new_code};
use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Key, Rejected},
    msg::{self, Status},
};

use crate::{Node, Platform, config::Config};

#[derive(Clone, PartialEq, Eq)]
pub struct Apple {
    pub control: u8,
    /// Lets the first phone in. Empty after that.
    pub code: String,
    pub pairings: Vec<Pairing>,
}

impl Apple {
    pub fn write(&self, w: &mut Writer) {
        w.u8(self.control).bytes(self.code.as_bytes()).u8(self.pairings.len() as u8);
        for p in &self.pairings {
            w.bytes(p.id.as_bytes()).raw(&p.key).u8(p.admin as u8);
        }
    }

    pub fn read(r: &mut Reader) -> Result<Self, Rejected> {
        let (control, code) = (r.u8()?, r.str()?.into());
        let pairing = |r: &mut Reader| Ok(Pairing { id: r.str()?.into(), key: r.array()?, admin: r.u8()? != 0 });
        let pairings = (0..r.u8()?).map(|_| pairing(r)).collect::<Result<_, _>>()?;
        Ok(Self { control, code, pairings })
    }
}

pub(crate) fn server(config: &Config) -> Option<Server> {
    config.apple.as_ref().map(|a| Server::new(&a.code, &config.secret))
}

impl<P: Platform> Node<P> {
    /// See [`msg::Op::Apple`].
    pub(crate) fn edit_apple(&mut self, args: &mut Reader, out: &mut Writer) -> Result<Status, Rejected> {
        let apple = match *args.0 {
            [] => return Ok(self.encode_apple(out)),
            [0] => None,
            [control] if self.config.controls.iter().any(|c| c.id == control) => {
                let code = new_code(|| self.platform.random());
                Some(Apple { control, code, pairings: Vec::new() })
            }
            _ => return Err(Rejected),
        };
        let status = self.adopt(Config { apple, ..self.config.clone() }, true);
        if status == Status::Ok {
            // Whoever is connected is out at once.
            self.apple = server(&self.config);
            self.encode_apple(out);
        }
        Ok(status)
    }

    fn encode_apple(&self, w: &mut Writer) -> Status {
        match (&self.config.apple, &self.apple) {
            (Some(a), Some(server)) => {
                let link = if a.code.is_empty() { String::new() } else { server.link() };
                w.u8(a.control).u8(a.pairings.len() as u8).bytes(a.code.as_bytes()).bytes(link.as_bytes());
            }
            _ => _ = w.u8(0).u8(0).bytes(&[]).bytes(&[]),
        }
        Status::Ok
    }

    /// The name and the text for the announcement in the network, while there is something to announce.
    pub fn apple_service(&self) -> Option<(String, Vec<String>)> {
        let server = self.apple.as_ref().filter(|_| self.config.apple.is_some())?;
        Some((self.name(), server.text(self)))
    }

    pub(crate) fn poll_apple(&mut self, now: u64) {
        let Some(mut server) = self.apple.take_if(|_| !self.erased) else {
            self.apple = None;
            return;
        };
        server.poll(now, self);
        // The last owner may have left. That turns it off, but only once the answer has arrived.
        if self.config.apple.is_some() || !server.is_idle() {
            self.apple = Some(server);
        }
    }

    fn apple_control(&self) -> Option<&crate::controls::Control> {
        let id = self.config.apple.as_ref()?.control;
        self.config.controls.iter().find(|c| c.id == id)
    }
}

impl<P: Platform> Device for Node<P> {
    fn random(&mut self) -> Key {
        self.platform.random()
    }

    fn name(&self) -> String {
        self.apple_control().map(|c| c.name.clone()).unwrap_or_default()
    }

    fn model(&self) -> &str {
        P::MODEL
    }

    fn firmware(&self) -> &str {
        self.platform.firmware()
    }

    fn is_on(&mut self) -> bool {
        let id = self.apple_control().map(|c| c.id);
        id.and_then(|id| self.read_control(id)) == Some(1)
    }

    fn switch(&mut self, on: bool) -> bool {
        let Some((id, pulse)) = self.apple_control().map(|c| (c.id, c.pulse_ms != 0)) else { return false };
        let value = match (pulse, on) {
            // A pulse ends by itself, and nothing makes it shorter.
            (true, false) => return true,
            (true, true) => msg::PRESS,
            (false, on) => on as i32,
        };
        self.write_control(id, value) == Some(Status::Ok)
    }

    fn identify(&mut self) {
        self.platform.identify();
    }

    fn pairings(&self) -> &[Pairing] {
        self.config.apple.as_ref().map_or(&[], |a| &a.pairings)
    }

    fn save(&mut self, pairings: Vec<Pairing>) -> bool {
        let Some(old) = self.config.apple.as_ref().filter(|_| pairings.len() <= PAIRINGS) else { return false };
        // With the last owner it ends, because the code for a new one is gone.
        let apple = (!pairings.is_empty()).then(|| Apple { control: old.control, code: String::new(), pairings });
        self.adopt(Config { apple, ..self.config.clone() }, true) == Status::Ok
    }
}
