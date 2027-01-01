//! Registration of a connection: one call of Cap'n Proto RPC, written and read by hand.
//!
//! The numbers of fields come from `rpc.capnp` of Cap'n Proto and `tunnelrpc.capnp` of
//! cloudflared. A word has 8 bytes. A structure has words with data, then words with pointers.

use alloc::{string::String, vec, vec::Vec};
use watra_proto::crypto::{Rejected, sha256};

use crate::{Credentials, Failure};

const REGISTRATION_SERVER: u64 = 0xf716_95ec_7fe8_5497;
const REGISTER_CONNECTION: u16 = 0;

/// Kinds of messages.
const ABORT: u16 = 1;
const CALL: u16 = 2;
const RETURN: u16 = 3;
const FINISH: u16 = 4;
const BOOTSTRAP: u16 = 8;

/// Our two questions: who are you, and the registration.
const WHO: u32 = 0;
const REGISTER: u32 = 1;

/// In one message, in all segments together.
const MAX_WORDS: u64 = 2048;
/// The reason of a refusal. It is stored and shown, and the device has little memory.
const MAX_REASON: usize = 200;

/// Writes a message with one segment. Every pointer is known by the number of its word.
struct Builder(Vec<[u8; 8]>);

impl Builder {
    /// A message of this kind. Returns the pointer to its content.
    fn message(kind: u16) -> (Self, usize) {
        let mut b = Self(vec![[0; 8]]);
        let root = b.structure(0, 1, 1);
        b.put(root, 0, &kind.to_le_bytes());
        (b, root + 1)
    }

    fn point(&mut self, pointer: usize, kind: u32, size: u32) {
        let away = (self.0.len() - pointer - 1) as u32;
        self.0[pointer][..4].copy_from_slice(&(away << 2 | kind).to_le_bytes());
        self.0[pointer][4..].copy_from_slice(&size.to_le_bytes());
    }

    /// Returns its first word.
    fn structure(&mut self, pointer: usize, data: u32, pointers: u32) -> usize {
        self.point(pointer, 0, data | pointers << 16);
        let start = self.0.len();
        self.0.resize(start + (data + pointers) as usize, [0; 8]);
        start
    }

    fn put(&mut self, start: usize, byte: usize, value: &[u8]) {
        self.0[start + byte / 8][byte % 8..][..value.len()].copy_from_slice(value);
    }

    fn bytes(&mut self, pointer: usize, data: &[u8]) {
        self.point(pointer, 1, 2 | (data.len() as u32) << 3);
        for part in data.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.0.push(word);
        }
    }

    /// Text ends with a zero.
    fn text(&mut self, pointer: usize, text: &str) {
        self.bytes(pointer, &[text.as_bytes(), &[0]].concat());
    }

    fn finish(self) -> Vec<u8> {
        [&[0; 4], &(self.0.len() as u32).to_le_bytes()[..], self.0.as_flattened()].concat()
    }
}

/// Asks for the server and registers with it at once, without waiting for the first answer.
pub fn register(credentials: Credentials) -> Vec<u8> {
    let (mut b, content) = Builder::message(BOOTSTRAP);
    let bootstrap = b.structure(content, 1, 1);
    b.put(bootstrap, 0, &WHO.to_le_bytes());
    let mut out = b.finish();

    let (mut b, content) = Builder::message(CALL);
    let call = b.structure(content, 3, 3);
    b.put(call, 0, &REGISTER.to_le_bytes());
    b.put(call, 4, &REGISTER_CONNECTION.to_le_bytes());
    b.put(call, 8, &REGISTRATION_SERVER.to_le_bytes());
    let target = b.structure(call + 3, 1, 1);
    // Whatever comes as the answer to the first question.
    b.put(target, 4, &1u16.to_le_bytes());
    let answer = b.structure(target + 1, 1, 1);
    b.put(answer, 0, &WHO.to_le_bytes());

    let payload = b.structure(call + 4, 0, 2);
    // This is always connection number 0, the only one that we make.
    let arguments = b.structure(payload, 1, 3);
    let auth = b.structure(arguments + 1, 0, 2);
    b.text(auth, credentials.account);
    b.bytes(auth + 1, credentials.secret);
    b.bytes(arguments + 2, credentials.id);
    let options = b.structure(arguments + 3, 1, 2);
    // After a restart of the device Cloudflare would send requests to the old connection for a
    // while. So the device always has the same number, and its new connection replaces the old.
    b.put(options, 0, &[1]);
    let info = b.structure(options + 1, 0, 4);
    b.bytes(info, &sha256(&[b"watra-tunnel-client", credentials.secret])[..16]);
    b.text(info + 2, concat!("watra-", env!("CARGO_PKG_VERSION")));
    b.text(info + 3, "watra");
    out.extend(b.finish());
    out
}

struct Message<'a>(Vec<&'a [u8]>);

/// Where a word is: segment and number.
type Place = (usize, usize);

struct Structure {
    at: Place,
    data: usize,
    pointers: usize,
}

impl<'a> Message<'a> {
    /// Splits the first message off, once it is complete.
    fn take(input: &mut &'a [u8]) -> Result<Option<Self>, Rejected> {
        let size =
            |at: usize| input.get(4 * at..4 * at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let Some(count) = size(0) else { return Ok(None) };
        if count >= 16 {
            return Err(Rejected);
        }
        // All sizes before any content, or sixteen segments could make us wait for a lot of it.
        let Some(sizes) = (1..=count + 1).map(size).collect::<Option<Vec<_>>>() else { return Ok(None) };
        if sizes.iter().map(|words| *words as u64).sum::<u64>() > MAX_WORDS {
            return Err(Rejected);
        }
        let mut at = (4 * (count + 2)).next_multiple_of(8);
        let mut segments = Vec::new();
        for words in sizes {
            let Some(segment) = input.get(at..at + 8 * words) else { return Ok(None) };
            segments.push(segment);
            at += 8 * words;
        }
        *input = &input[at..];
        Ok(Some(Self(segments)))
    }

    fn word(&self, (segment, at): Place) -> Result<u64, Rejected> {
        let words = self.0.get(segment).ok_or(Rejected)?;
        let start = at.checked_mul(8).ok_or(Rejected)?;
        let word = words.get(start..).and_then(|w| w.first_chunk()).ok_or(Rejected)?;
        Ok(u64::from_le_bytes(*word))
    }

    /// The pointer without jumps, and the place where its content starts.
    fn follow(&self, at: Place) -> Result<(u64, Place), Rejected> {
        let far = |p: u64| (p & 3 == 2).then_some(((p >> 32) as usize, (p >> 3) as usize & 0x1fff_ffff));
        let near = |p: u64, at: Place| {
            let away = i64::from(p as i32 >> 2) + at.1 as i64 + 1;
            Ok((p, (at.0, usize::try_from(away).map_err(|_| Rejected)?)))
        };
        let pointer = self.word(at)?;
        let Some(landing) = far(pointer) else { return near(pointer, at) };
        let there = self.word(landing)?;
        if pointer & 4 == 0 {
            return if far(there).is_none() { near(there, landing) } else { Err(Rejected) };
        }
        // The landing has two words: where the content is, and what it is.
        Ok((self.word((landing.0, landing.1 + 1))?, far(there).ok_or(Rejected)?))
    }

    fn structure(&self, at: Place) -> Result<Structure, Rejected> {
        let (pointer, at) = self.follow(at)?;
        if pointer == 0 || pointer & 3 != 0 {
            return Err(Rejected);
        }
        Ok(Structure { at, data: (pointer >> 32) as usize & 0xffff, pointers: (pointer >> 48) as usize })
    }

    /// Fields that the sender does not know are not there, and count as zero.
    fn data(&self, s: &Structure, word: usize) -> Result<u64, Rejected> {
        if word < s.data { self.word((s.at.0, s.at.1 + word)) } else { Ok(0) }
    }

    fn pointer(&self, s: &Structure, number: usize) -> Result<Place, Rejected> {
        if number < s.pointers { Ok((s.at.0, s.at.1 + s.data + number)) } else { Err(Rejected) }
    }

    fn text(&self, at: Place) -> Result<String, Rejected> {
        let (pointer, (segment, at)) = self.follow(at)?;
        let len = (pointer >> 35) as usize;
        if pointer == 0 || pointer & 3 != 1 || pointer >> 32 & 7 != 2 || len == 0 {
            return Ok(String::new());
        }
        let start = at.checked_mul(8).ok_or(Rejected)?;
        let end = start.checked_add(len - 1).ok_or(Rejected)?;
        let raw = self.0.get(segment).and_then(|s| s.get(start..end)).ok_or(Rejected)?;
        let mut text = String::from_utf8_lossy(&raw[..raw.len().min(MAX_REASON)]).into_owned();
        text.truncate(text.floor_char_boundary(MAX_REASON));
        Ok(text)
    }

    /// Returns whether this message is the answer that ends the registration.
    fn is_registered(&self) -> Result<Result<bool, Failure>, Rejected> {
        let message = self.structure((0, 0))?;
        let kind = self.data(&message, 0)? as u16;
        if kind != RETURN && kind != ABORT {
            return Ok(Ok(false));
        }
        let content = self.structure(self.pointer(&message, 0)?)?;
        let reason = |s: &Structure| Ok(Ok(Err(self.text(self.pointer(s, 0)?)?.into())));
        if kind == ABORT {
            return reason(&content)?;
        }
        let head = self.data(&content, 0)?;
        match ((head >> 48) as u16, head as u32) {
            (0, REGISTER) => {
                let payload = self.structure(self.pointer(&content, 0)?)?;
                let results = self.structure(self.pointer(&payload, 0)?)?;
                let response = self.structure(self.pointer(&results, 0)?)?;
                if self.data(&response, 0)? as u16 == 1 {
                    return Ok(Ok(true));
                }
                reason(&self.structure(self.pointer(&response, 0)?)?)?
            }
            (0, _) => Ok(Ok(false)),
            (1, _) => reason(&self.structure(self.pointer(&content, 0)?)?)?,
            _ => Err(Rejected),
        }
    }
}

/// Reads what the server says on the control stream. Returns true when the tunnel works.
pub fn receive(input: &mut Vec<u8>) -> Result<bool, Failure> {
    let mut rest = &input[..];
    let mut registered = false;
    while let Some(message) = Message::take(&mut rest).map_err(|_| "Rpc")? {
        registered |= message.is_registered().map_err(|_| "Rpc")??;
    }
    *input = rest.to_vec();
    Ok(registered)
}

/// Tells the server that the answer arrived.
pub fn finish() -> Vec<u8> {
    let (mut b, content) = Builder::message(FINISH);
    let finish = b.structure(content, 1, 0);
    b.put(finish, 0, &REGISTER.to_le_bytes());
    b.finish()
}
