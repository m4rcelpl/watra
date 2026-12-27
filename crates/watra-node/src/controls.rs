//! Buttons for what is wired to the pins: a relay of a gate, a lamp.
//!
//! The owner gives a pin a name, and from then on it is an entity like any other. A link lets
//! one more person use one button, and nothing else. Everything here runs on the device, so a
//! lost connection cannot leave a gate motor switched on.

use alloc::{string::String, vec::Vec};
use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Key, Rejected, device_id},
    msg::{self, Entity, Kind, Status, Unit, gpio},
};

use crate::{NAME, Node, Platform, config::Config};

/// As many as fit into one packet, and into the settings.
pub const CONTROLS: usize = 6;
pub const SHARES: usize = 12;
/// Numbers of the entities. A new control never gets the number of one that was just removed, so
/// a page that does not know about the change cannot press the wrong one.
const FIRST: u8 = 200;
const LAST: u8 = 249;
/// Shorter ones a relay may miss, longer ones are no pulse any more.
const PULSE_MS: core::ops::RangeInclusive<u16> = 100..=10_000;
const INVERTED: u8 = 1;

#[derive(Clone, PartialEq, Eq)]
pub struct Control {
    pub id: u8,
    /// Entity of the pin.
    pub pin: u8,
    /// The relay switches on with a low level, as most ready-made modules do.
    pub inverted: bool,
    /// 0 for a switch that stays as it is.
    pub pulse_ms: u16,
    pub name: String,
}

/// A link for one person to one control.
#[derive(Clone, PartialEq, Eq)]
pub struct Share {
    pub key: Key,
    pub control: u8,
    pub name: String,
}

impl Control {
    pub fn write(&self, w: &mut Writer) {
        w.u8(self.id).u8(self.pin).u8(if self.inverted { INVERTED } else { 0 }).raw(&self.pulse_ms.to_le_bytes());
        w.bytes(self.name.as_bytes());
    }

    pub fn read(r: &mut Reader) -> Result<Self, Rejected> {
        let (id, pin, flags) = (r.u8()?, r.u8()?, r.u8()?);
        Ok(Self {
            id,
            pin,
            inverted: flags & INVERTED != 0,
            pulse_ms: u16::from_le_bytes(r.array()?),
            name: r.str()?.into(),
        })
    }

    pub fn entity(&self) -> Entity<'_> {
        let kind = if self.pulse_ms == 0 { Kind::Switch } else { Kind::Button };
        Entity { id: self.id, kind: kind as u8, unit: Unit::None as u8, flags: 0, name: &self.name }
    }

    /// The value for the pin that switches the relay on or off.
    fn level(&self, on: bool) -> i32 {
        gpio::pack(gpio::OUTPUT, (on != self.inverted) as u16)
    }
}

impl Share {
    pub fn write(&self, w: &mut Writer) {
        w.raw(&self.key).u8(self.control).bytes(self.name.as_bytes());
    }

    pub fn read(r: &mut Reader) -> Result<Self, Rejected> {
        Ok(Self { key: r.array()?, control: r.u8()?, name: r.str()?.into() })
    }
}

/// A name that a person gave and has to recognize again.
fn is_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= NAME
}

fn next_control(config: &mut Config) -> u8 {
    // There are far more numbers than controls, so this ends.
    loop {
        let id = config.last_control.clamp(FIRST - 1, LAST);
        let id = if id == LAST { FIRST } else { id + 1 };
        config.last_control = id;
        if !config.controls.iter().any(|c| c.id == id) {
            return id;
        }
    }
}

/// Gives every pin of a control the level at which its relay is off. The firmware does this before
/// it starts the radio, so that the pins do not float for long.
pub fn at_rest(config: &Config, mut write: impl FnMut(u8, i32) -> Status) {
    for c in &config.controls {
        write(c.pin, c.level(false));
    }
}

impl<P: Platform> Node<P> {
    /// Switches everything off that a control drives: at the start, and before a restart or sleep.
    pub(crate) fn rest(&mut self) {
        self.pulses.clear();
        at_rest(&self.config, |pin, value| self.platform.write(pin, value));
    }

    /// Whether the relay of a control is on. None if this is no control.
    pub(crate) fn read_control(&mut self, id: u8) -> Option<i32> {
        let c = self.config.controls.iter().find(|c| c.id == id)?;
        Some((self.platform.read(c.pin) == c.level(true)) as i32)
    }

    pub(crate) fn drives(&self, pin: u8) -> bool {
        self.config.controls.iter().any(|c| c.pin == pin)
    }

    /// What somebody asked for. None if this is no control.
    pub(crate) fn write_control(&mut self, id: u8, value: i32) -> Option<Status> {
        let c = self.config.controls.iter().find(|c| c.id == id)?;
        // A page that still takes this for a button must not leave a switch on, and one that takes it
        // for a switch must not cut a pulse short.
        let on = match (value, c.pulse_ms) {
            (0 | 1, 0) => value == 1,
            (msg::PRESS, 1..) => true,
            _ => return Some(Status::BadRequest),
        };
        if c.pulse_ms != 0 {
            // A second press does not make a pulse longer, or many of them would keep the relay on.
            if self.pulses.iter().any(|p| p.0 == id) {
                return Some(Status::Ok);
            }
            self.pulses.push((id, self.platform.now_ms() + u64::from(c.pulse_ms)));
        }
        Some(self.platform.write(c.pin, c.level(on)))
    }

    /// Ends the pulses that are over. Must run before anything else that a round does.
    pub(crate) fn end_pulses(&mut self, now: u64) {
        while let Some(at) = self.pulses.iter().position(|p| now >= p.1) {
            let id = self.pulses.remove(at).0;
            if let Some(c) = self.config.controls.iter().find(|c| c.id == id) {
                self.platform.write(c.pin, c.level(false));
            }
            self.next_state_at = 0;
        }
    }

    /// See [`msg::Op::Control`]. The pin of a control never changes, or the links to it would lead
    /// to something else.
    pub(crate) fn edit_control(&mut self, args: &mut Reader, out: &mut Writer) -> Result<Status, Rejected> {
        let mut config = self.config.clone();
        if let [id] = *args.0 {
            let at = config.controls.iter().position(|c| c.id == id).ok_or(Rejected)?;
            let old = config.controls.remove(at);
            config.shares.retain(|s| s.control != id);
            return Ok(self.change(config, true, |node| node.release(&old)));
        }
        let mut new = Control::read(args)?;
        let is_pin = self
            .platform
            .entities()
            .iter()
            .any(|e| e.id == new.pin && e.kind == Kind::Gpio as u8 && e.flags & msg::START == 0);
        let is_free = self.config.controls.iter().all(|c| (c.pin == new.pin) == (c.id == new.id));
        let pulse = new.pulse_ms == 0 || PULSE_MS.contains(&new.pulse_ms);
        if !args.0.is_empty() || !is_pin || !is_free || !pulse || !is_name(&new.name) {
            return Err(Rejected);
        }
        match new.id {
            0 if config.controls.len() == CONTROLS => return Ok(Status::Failed),
            0 => {
                new.id = next_control(&mut config);
                config.controls.push(new.clone());
            }
            id => {
                *config.controls.iter_mut().find(|c| c.id == id).ok_or(Rejected)? = new.clone();
            }
        }
        let status = self.change(config, false, |node| {
            // The pin stays the same, so it goes to its new rest at once, without floating in between.
            node.pulses.retain(|p| p.0 != new.id);
            node.platform.write(new.pin, new.level(false));
        });
        if status == Status::Ok {
            out.u8(new.id);
        }
        Ok(status)
    }

    /// Lets go of the pin of a control.
    fn release(&mut self, c: &Control) {
        self.pulses.retain(|p| p.0 != c.id);
        self.platform.write(c.pin, gpio::pack(gpio::OFF, 0));
    }

    /// Takes over new settings, but only when they will survive a restart. Otherwise a link that looks
    /// revoked would come back, or a relay would start the wrong way round. With `wipe` the old keys
    /// are gone from the flash too.
    fn change(&mut self, config: Config, wipe: bool, apply: impl FnOnce(&mut Self)) -> Status {
        if !self.platform.save(&config, wipe) {
            return Status::Failed;
        }
        if config.controls != self.config.controls {
            self.revision = self.revision.wrapping_add(1);
        }
        self.config = config;
        apply(self);
        Status::Ok
    }

    /// See [`msg::Op::Share`].
    pub(crate) fn edit_share(&mut self, args: &mut Reader) -> Result<Status, Rejected> {
        if let Ok(id) = <[u8; 4]>::try_from(args.0) {
            let mut config = self.config.clone();
            config.shares.retain(|s| device_id(&s.key) != id);
            if config.shares.len() == self.config.shares.len() {
                return Err(Rejected);
            }
            return Ok(self.change(config, true, |_| ()));
        }
        let new = Share::read(args)?;
        let known = self.config.controls.iter().any(|c| c.id == new.control);
        // A key that is here already may have other rights.
        let all = self.config.phones.iter().chain(&self.config.bluetooth_phones);
        let used = all.chain(self.config.shares.iter().map(|s| &s.key)).any(|k| device_id(k) == device_id(&new.key));
        if !args.0.is_empty() || !known || used || !is_name(&new.name) {
            return Err(Rejected);
        }
        if self.config.shares.len() == SHARES {
            return Ok(Status::Failed);
        }
        let mut config = self.config.clone();
        config.shares.push(new);
        Ok(self.change(config, false, |_| ()))
    }

    pub(crate) fn encode_controls(&self, w: &mut Writer) {
        let Self { config, .. } = self;
        w.u8(config.controls.len() as u8);
        config.controls.iter().for_each(|c| c.write(w));
        w.u8(config.shares.len() as u8);
        for s in &config.shares {
            w.raw(&device_id(&s.key)).u8(s.control).bytes(s.name.as_bytes());
        }
    }

    /// Everything that this device has, or only the one control.
    pub(crate) fn entities(&self, only: Option<u8>) -> Vec<Entity<'_>> {
        let own = self.config.controls.iter().map(Control::entity);
        let used = |e: &Entity<'static>| if self.drives(e.id) { e.flags | msg::USED } else { e.flags };
        let all = self.platform.entities().iter().map(|e| Entity { flags: used(e), ..*e }).chain(own);
        all.filter(|e| only.is_none_or(|id| id == e.id)).collect()
    }
}
