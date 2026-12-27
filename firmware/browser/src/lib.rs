//! The browser side of the web panel.
//!
//! A page without HTTPS gets no cryptography from the browser, and we do not write our own in
//! JavaScript. So the panel runs the same code as the hub and the firmware.
//!
//! Everything goes through one buffer. A function reads its input from the start of it and
//! leaves its output there. The result is the length of the output, and zero means refused.

use std::cell::RefCell;
use watra_proto::{
    MAX_PACKET, PHONE_PROLOGUE,
    codec::Reader,
    crypto::{Key, Rejected, device_id, public_key},
    login,
    noise::{self, Initiator, Keypair},
    packet,
    session::{HEADER, OVERHEAD, Session},
};

struct Panel {
    buf: [u8; MAX_PACKET],
    login: Option<login::Phone>,
    proven: Option<login::Waiting>,
    handshake: Option<(u32, Initiator)>,
    session: Option<Session>,
}

thread_local! {
    static PANEL: RefCell<Panel> = const { RefCell::new(Panel { buf: [0; MAX_PACKET], login: None, proven: None, handshake: None, session: None }) };
}

fn run(f: impl FnOnce(&mut Panel) -> Result<usize, Rejected>) -> usize {
    PANEL.with_borrow_mut(|p| f(p).unwrap_or(0))
}

// Safety, for every function below: the attribute only makes the name visible to the page, and
// no other code in this module has such names.

#[unsafe(no_mangle)]
pub extern "C" fn buffer() -> *mut u8 {
    PANEL.with_borrow_mut(|p| p.buf.as_mut_ptr())
}

/// `[random 32][password]` to the point for the device.
#[unsafe(no_mangle)]
pub extern "C" fn login(len: usize) -> usize {
    run(|p| {
        let mut r = Reader(p.buf.get(..len).ok_or(Rejected)?);
        let random = r.array()?;
        let phone = login::Phone::start(str::from_utf8(r.0).map_err(|_| Rejected)?, &random)?;
        p.buf[..len].fill(0);
        p.buf[..login::POINT].copy_from_slice(phone.point());
        p.login = Some(phone);
        Ok(login::POINT)
    })
}

/// `[our secret 32][point of the device]` to the proof.
#[unsafe(no_mangle)]
pub extern "C" fn prove() -> usize {
    run(|p| {
        let mut r = Reader(&p.buf);
        let (secret, theirs): (Key, _) = (r.array()?, r.array()?);
        let (proof, waiting) = p.login.take().ok_or(Rejected)?.prove(&theirs, &public_key(&secret))?;
        p.buf[..login::PROOF].copy_from_slice(&proof);
        p.proven = Some(waiting);
        Ok(login::PROOF)
    })
}

/// `[secret 32]` to the public key, for a link that the owner gives away.
#[unsafe(no_mangle)]
pub extern "C" fn public() -> usize {
    run(|p| {
        let key = public_key(&Reader(&p.buf).array()?);
        p.buf[..32].copy_from_slice(&key);
        Ok(32)
    })
}

/// The proof of the device to its key.
#[unsafe(no_mangle)]
pub extern "C" fn finish() -> usize {
    run(|p| {
        let key = p.proven.take().ok_or(Rejected)?.finish(&Reader(&p.buf).array()?)?;
        p.buf[..32].copy_from_slice(&key);
        Ok(32)
    })
}

/// `[our secret 32][device key 32][random 32][random 4]` to the first packet.
#[unsafe(no_mangle)]
pub extern "C" fn hello() -> usize {
    run(|p| {
        let mut r = Reader(&p.buf);
        let (secret, device, fresh, id): (Key, Key, Key, [u8; 4]) = (r.array()?, r.array()?, r.array()?, r.array()?);
        p.buf.fill(0);
        p.buf[0] = packet::PHONE_HELLO;
        p.buf[1..5].copy_from_slice(&id);
        let us = Keypair::from_secret(secret);
        p.buf[5..9].copy_from_slice(&device_id(&us.public));
        let (state, len) = Initiator::start(&us, &device, fresh, &PHONE_PROLOGUE, &[], &mut p.buf[9..])?;
        p.handshake = Some((u32::from_le_bytes(id), state));
        Ok(9 + len)
    })
}

/// The answer of the device, to its clock. From now on the session works.
#[unsafe(no_mangle)]
pub extern "C" fn answer(len: usize) -> usize {
    run(|p| {
        let (id, state) = p.handshake.take().ok_or(Rejected)?;
        let [packet::ANSWER, a, b, c, d, rest @ ..] = p.buf.get_mut(..len).ok_or(Rejected)? else {
            return Err(Rejected);
        };
        if u32::from_le_bytes([*a, *b, *c, *d]) != id || rest.len() != noise::OVERHEAD + 4 {
            return Err(Rejected);
        }
        let (keys, clock) = state.finish(rest)?;
        p.session = Some(Session::new(id, keys));
        let clock: [u8; 4] = clock.try_into().map_err(|_| Rejected)?;
        p.buf[..4].copy_from_slice(&clock);
        Ok(4)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn seal(len: usize) -> usize {
    run(|p| {
        let plain = p.buf.get(..len).ok_or(Rejected)?.to_vec();
        p.session.as_mut().ok_or(Rejected)?.seal(&plain, &mut p.buf)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn open(len: usize) -> usize {
    run(|p| {
        let sealed = p.buf.get_mut(..len).ok_or(Rejected)?;
        p.session.as_mut().ok_or(Rejected)?.open(sealed)?;
        p.buf.copy_within(HEADER..len, 0);
        Ok(len - OVERHEAD)
    })
}

/// `[device key 32]` to its public identifier.
#[unsafe(no_mangle)]
pub extern "C" fn identify() -> usize {
    run(|p| {
        let id = device_id(&Reader(&p.buf).array()?);
        p.buf[..4].copy_from_slice(&id);
        Ok(4)
    })
}
