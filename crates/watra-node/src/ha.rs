//! Encrypted ESPHome Native API. No path to the general Watra request dispatcher.
use super::{Node, Platform};
use alloc::{format, vec, vec::Vec};
use watra_proto::{
    codec::Reader,
    crypto::{self, Key, Rejected},
    msg::{self, Entity, Kind, Unit},
    noise,
};

/// One record per turn even if the peer pipelined a whole window.
pub fn record(input: &[u8]) -> Result<Option<&[u8]>, Rejected> {
    let mut r = Reader(input);
    if input.len() < 3 {
        return Ok(None);
    }
    if r.u8()? != 1 {
        return Err(Rejected);
    }
    let n = usize::from(u16::from_be_bytes(r.array()?));
    if n > 1024 {
        return Err(Rejected);
    }
    Ok(r.take(n).ok())
}
fn frame(out: &mut Vec<u8>, body: &[u8]) {
    out.push(1);
    out.extend((body.len() as u16).to_be_bytes());
    out.extend(body);
}
#[derive(Default)]
struct Message(Vec<u8>);
impl Message {
    fn var(&mut self, mut v: u32) {
        while v >= 128 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn number(&mut self, f: u32, v: u32) {
        self.var(f << 3);
        self.var(v);
    }
    fn fixed(&mut self, f: u32, v: u32) {
        self.var(f << 3 | 5);
        self.0.extend(v.to_le_bytes());
    }
    fn text(&mut self, f: u32, v: &str) {
        self.var(f << 3 | 2);
        self.var(v.len() as u32);
        self.0.extend(v.as_bytes());
    }
}
/// In proto3 an omitted bool means off. Reject ambiguous duplicate fields.
fn command(id: u16, body: &[u8]) -> Result<(u8, i32), Rejected> {
    let mut r = Reader(body);
    let (mut key, mut state) = (None, None);
    while !r.0.is_empty() {
        match r.u8()? {
            13 if key.is_none() => key = Some(u8::try_from(r.u32()?).map_err(|_| Rejected)?),
            16 if id == 33 && state.is_none() => {
                state = Some(match r.u8()? {
                    0 => 0,
                    1 => 1,
                    _ => return Err(Rejected),
                })
            }
            _ => return Err(Rejected),
        }
    }
    Ok((key.ok_or(Rejected)?, if id == 62 { msg::PRESS } else { state.unwrap_or(0) }))
}
struct Transport {
    keys: noise::Keys,
    sent: u64,
    received: u64,
}
impl Transport {
    fn send(&mut self, out: &mut Vec<u8>, id: u16, msg: Message) -> Result<(), Rejected> {
        let nonce = self.sent;
        self.sent = nonce.checked_add(1).ok_or(Rejected)?;
        let mut data = Vec::with_capacity(20 + msg.0.len());
        data.extend(id.to_be_bytes());
        data.extend((msg.0.len() as u16).to_be_bytes());
        data.extend(msg.0);
        let tag = crypto::seal(&self.keys.send, nonce, &[], &mut data);
        data.extend(tag);
        frame(out, &data);
        Ok(())
    }
    fn open<'a>(&mut self, data: &'a mut [u8]) -> Result<(u16, &'a [u8]), Rejected> {
        let (body, tag) = data.split_last_chunk_mut::<16>().ok_or(Rejected)?;
        crypto::open(&self.keys.recv, self.received, &[], body, tag)?;
        self.received = self.received.checked_add(1).ok_or(Rejected)?;
        let mut r = Reader(body);
        let id = u16::from_be_bytes(r.array()?);
        let n = u16::from_be_bytes(r.array()?);
        if r.0.len() != usize::from(n) {
            return Err(Rejected);
        }
        Ok((id, r.0))
    }
}
fn sensor(e: &Entity) -> bool {
    e.kind == Kind::Sensor as u8 || e.kind == Kind::Binary as u8
}
fn describe(e: Entity) -> (u16, Message) {
    let mut m = Message::default();
    m.text(1, &format!("watra_{}", e.id));
    m.fixed(2, e.id.into());
    m.text(3, e.name);
    let id = if e.kind == Kind::Sensor as u8 {
        let (unit, class, digits) = match e.unit {
            x if x == Unit::CentiCelsius as u8 => ("°C", "temperature", 2),
            x if x == Unit::Dbm as u8 => ("dBm", "signal_strength", 0),
            x if x == Unit::Bytes as u8 => ("B", "data_size", 0),
            x if x == Unit::Seconds as u8 => ("s", "duration", 0),
            _ => ("", "", 0),
        };
        m.text(6, unit);
        m.number(7, digits);
        m.text(9, class);
        16
    } else if e.kind == Kind::Binary as u8 {
        12
    } else if e.kind == Kind::Button as u8 {
        61
    } else {
        17
    };
    (id, m)
}
fn state(e: Entity, value: i32) -> (u16, Message) {
    let mut m = Message::default();
    m.fixed(1, e.id.into());
    let id = if e.kind == Kind::Sensor as u8 {
        let scale = if e.unit == Unit::CentiCelsius as u8 { 100.0 } else { 1.0 };
        if value == msg::UNKNOWN {
            m.number(3, 1);
        } else {
            m.fixed(2, (value as f32 / scale).to_bits());
        }
        25
    } else {
        if value == msg::UNKNOWN {
            m.number(3, 1);
        } else {
            m.number(2, u32::from(value != 0));
        }
        if e.kind == Kind::Binary as u8 { 21 } else { 26 }
    };
    (id, m)
}
#[derive(Default)]
pub struct Client {
    deadline: u64,
    hello: bool,
    transport: Option<Transport>,
    ready: bool,
    subscribed: bool,
    next_sample: u64,
    last: Vec<(u8, i32)>,
    ping: Option<u64>,
    fresh: Option<u64>,
    pub closed: bool,
}

impl Client {
    /// A replay of the first Noise flight does not prove that the peer knows the key.
    /// Only authenticated transport records can extend this deadline.
    pub fn new(now: u64) -> Self {
        Self { deadline: now + 5_000, ..Self::default() }
    }

    pub fn expired(&self, now: u64) -> bool {
        now >= self.deadline
    }

    pub fn probing(&self) -> bool {
        !self.hello
    }
}

impl<P: Platform> Node<P> {
    fn ha_name(&self) -> alloc::string::String {
        format!("watra-{:08x}", u32::from_be_bytes(self.id()))
    }
    fn exposed(&self) -> impl Iterator<Item = Entity<'_>> {
        self.platform
            .entities()
            .iter()
            .filter(|e| sensor(e))
            .copied()
            .chain(self.config.controls.iter().map(|c| c.entity()))
    }
}

/// The TCP owner drops all clients on a settings change, including key rotation.
#[derive(Default)]
pub struct Server {
    current: Option<(Key, u8)>,
    next_attempt: u64,
}
impl Server {
    pub fn enabled(&self) -> bool {
        self.current.is_some()
    }
    pub fn changed<P: Platform>(&mut self, node: &Node<P>) -> bool {
        let next = node
            .config
            .ha
            .filter(|_| {
                !node.erased
                    && node.sleep_at.is_none()
                    && node.trial.is_none()
                    && node.reboot_at.is_none()
                    && !node.is_new()
            })
            .map(|key| (key, node.revision));
        let changed = self.current != next;
        self.current = next;
        changed
    }
    pub fn poll<P: Platform>(
        &mut self,
        node: &mut Node<P>,
        client: &mut Client,
        mut input: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, Rejected> {
        let (psk, _) = self.current.ok_or(Rejected)?;
        let now = node.platform.now_ms();
        let mut out = Vec::new();
        if client.closed || client.expired(now) {
            return Err(Rejected);
        }
        if client.transport.is_none() {
            let Some(data) = input.as_deref_mut() else { return Ok(out) };
            if !client.hello {
                if !data.is_empty() {
                    return Err(Rejected);
                }
                let [a, b, c, d, e, f] = node.platform.mac();
                frame(
                    &mut out,
                    format!("\x01{}\0{a:02x}{b:02x}{c:02x}{d:02x}{e:02x}{f:02x}\0", node.ha_name()).as_bytes(),
                );
                client.hello = true;
            } else {
                let [0, first @ ..] = data else { return Err(Rejected) };
                let first = first.try_into().map_err(|_| Rejected)?;
                if now < self.next_attempt {
                    return Err(Rejected);
                }
                match noise::esphome_answer(&psk, node.platform.random(), first) {
                    Ok((keys, answer)) => {
                        // Invalid tags are cheap and must not lock out another connection.
                        self.next_attempt = now + super::HELLO_INTERVAL_MS;
                        let mut body = vec![0];
                        body.extend(answer);
                        frame(&mut out, &body);
                        client.transport = Some(Transport { keys, sent: 0, received: 0 });
                        client.fresh = Some(now);
                    }
                    Err(_) => {
                        frame(&mut out, b"\x01Handshake MAC failure");
                        client.closed = true;
                    }
                }
            }
            return Ok(out);
        }
        let t = client.transport.as_mut().ok_or(Rejected)?;
        if let Some(data) = input.as_deref_mut() {
            let (id, body) = t.open(data)?;
            client.deadline = now + 30_000;
            let mut m = Message::default();
            match id {
                1 if !client.ready => {
                    m.number(1, 1);
                    m.number(2, 10);
                    m.text(3, "Watra");
                    m.text(4, &node.ha_name());
                    t.send(&mut out, 2, m)?;
                    client.ready = true;
                }
                _ if !client.ready => return Err(Rejected),
                3 => t.send(&mut out, 4, m)?,
                5 => {
                    t.send(&mut out, 6, m)?;
                    client.closed = true;
                    return Ok(out);
                }
                7 => t.send(&mut out, 8, m)?,
                8 => {
                    if let Some(sent) = client.ping.take() {
                        client.fresh = Some(sent);
                    }
                }
                9 => {
                    let [a, b, c, d, e, f] = node.platform.mac();
                    m.text(2, &node.ha_name());
                    m.text(3, &format!("{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{f:02X}"));
                    m.text(4, P::FIRMWARE);
                    m.text(6, P::MODEL);
                    m.number(7, node.config.power_save.into());
                    m.text(12, "Watra");
                    m.text(13, &node.config.name);
                    t.send(&mut out, 10, m)?;
                }
                11 => {
                    for e in node.exposed() {
                        let (id, m) = describe(e);
                        t.send(&mut out, id, m)?;
                    }
                    t.send(&mut out, 19, m)?;
                }
                20 => {
                    client.subscribed = true;
                    client.last.clear();
                    client.next_sample = 0;
                }
                33 | 62 => {
                    // A delayed command cannot overtake the pong in an ordered Noise stream.
                    if !client.fresh.is_some_and(|sent| now.saturating_sub(sent) <= u64::from(msg::PRESS_MS)) {
                        return Err(Rejected);
                    }
                    let (key, value) = command(id, body)?;
                    if node.write_control(key, value) != Some(msg::Status::Ok) {
                        return Err(Rejected);
                    }
                    node.next_state_at = 0;
                    client.next_sample = 0;
                }
                _ => (),
            }
        }
        if client.ping.is_some_and(|at| now >= at + 15000) {
            return Err(Rejected);
        }
        if client.ready && client.ping.is_none() && client.fresh.is_some_and(|at| now >= at + 2500) {
            t.send(&mut out, 7, Message::default())?;
            client.ping = Some(now);
        }
        if client.subscribed && now >= client.next_sample {
            client.next_sample = now + 500;
            let mut values = Vec::new();
            for e in node.platform.entities().iter().filter(|e| sensor(e)) {
                values.push((*e, node.platform.read(e.id)));
            }
            for c in &node.config.controls {
                if c.pulse_ms == 0 {
                    let on = (node.platform.read(c.pin) == c.level(true)) as i32;
                    values.push((c.entity(), on));
                }
            }
            for (e, v) in values {
                if !client.last.contains(&(e.id, v)) {
                    let (id, m) = state(e, v);
                    t.send(&mut out, id, m)?;
                    client.last.retain(|p| p.0 != e.id);
                    client.last.push((e.id, v));
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        assert_eq!(record(&[1, 0, 2, 3]), Ok(None));
        assert_eq!(record(&[1, 0, 1, 3, 4]), Ok(Some(&[3][..])));
        assert!(record(&[0, 0, 0]).is_err());
        assert!(record(&[1, 5, 0]).is_err());
        assert_eq!(command(33, &[13, 200, 0, 0, 0]), Ok((200, 0)));
        assert_eq!(command(62, &[13, 200, 0, 0, 0]), Ok((200, msg::PRESS)));
        for bad in [&[13, 200, 1, 0, 0][..], &[13, 200, 0], &[13, 200, 0, 0, 0, 16, 2], &[16, 1]] {
            assert!(command(33, bad).is_err());
        }
    }
    #[test]
    fn rejects_tampering_and_replay() {
        let mut t =
            Transport { keys: noise::Keys { send: [3; 32], recv: [3; 32], hash: [0; 32] }, sent: 0, received: 0 };
        let mut out = vec![];
        t.send(&mut out, 7, Message::default()).unwrap();
        let mut data = record(&out).unwrap().unwrap().to_vec();
        let mut forged = data.clone();
        forged[0] ^= 1;
        assert!(t.open(&mut forged).is_err());
        assert_eq!(t.open(&mut data.clone()), Ok((7, &[][..])));
        assert!(t.open(&mut data).is_err());
    }
}
