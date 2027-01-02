//! Client of TLS 1.3, RFC 8446, with one cipher suite and one curve for the keys.
//!
//! No resumption, no early data, no client certificate. What does not fit ends the connection.

use alloc::{vec, vec::Vec};
use p256::SecretKey;
use watra_proto::crypto::{Key, Rejected, ct_eq, hmac, sha256};

use crate::{
    Failure,
    cert::{self, Trust},
    crypto::{self, Cipher, expand},
};

const CHANGE_CIPHER: u8 = 20;
const ALERT: u8 = 21;
const HANDSHAKE: u8 = 22;
const DATA: u8 = 23;

const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
const TICKET: u8 = 4;
const EXTENSIONS: u8 = 8;
const CERTIFICATE: u8 = 11;
const VERIFY: u8 = 15;
const FINISHED: u8 = 20;
const KEY_UPDATE: u8 = 24;

const P256: [u8; 2] = [0, 23];
/// Signatures on P-256 with SHA-256, and on P-384 with SHA-384.
const SIGNATURES: [[u8; 2]; 2] = [[4, 3], [5, 3]];
const AES_128_GCM_SHA256: [u8; 2] = [0x13, 1];
const TLS_1_3: [u8; 2] = [3, 4];

/// The caller can suggest a local file instead of opening a second TLS connection.
pub const NO_MEMORY: &str = "Memory";

/// Longest content of a record.
const MAX_RECORD: usize = 1 << 14;
/// What the server says before the connection is open.
const MAX_HANDSHAKE: usize = 16 * 1024;

/// What the server has to say next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Hello,
    Extensions,
    Certificate,
    Verify,
    Finished,
    Open,
}

pub struct Tls {
    trust: &'static Trust,
    step: Step,
    secret: SecretKey,
    /// Bytes from the server that are no whole record yet.
    input: Vec<u8>,
    /// Handshake bytes that are no whole message yet.
    messages: Vec<u8>,
    /// All messages of the handshake so far, which its keys and signatures cover.
    transcript: Vec<u8>,
    server_key: Vec<u8>,
    /// Signatures under the certificates, not checked yet. Until then nothing else happens.
    unchecked: Vec<cert::Signature>,
    handshake_secret: Key,
    server_secret: Key,
    client_secret: Key,
    reading: Option<Cipher>,
    writing: Option<Cipher>,
    /// Bytes for the server.
    out: Vec<u8>,
}

/// Appends a list whose length comes first, in `N` bytes.
fn list<const N: usize>(out: &mut Vec<u8>, write: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.resize(start + N, 0);
    write(out);
    let len = (out.len() - start - N).to_be_bytes();
    out[start..start + N].copy_from_slice(&len[len.len() - N..]);
}

/// Reads such a list.
fn take<'a, const N: usize>(input: &mut &'a [u8]) -> Result<&'a [u8], Rejected> {
    let (len, rest) = input.split_first_chunk::<N>().ok_or(Rejected)?;
    let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
    let (body, rest) = rest.split_at_checked(len).ok_or(Rejected)?;
    *input = rest;
    Ok(body)
}

fn array<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], Rejected> {
    let (head, rest) = input.split_first_chunk::<N>().ok_or(Rejected)?;
    *input = rest;
    Ok(*head)
}

/// The extension with this number.
fn find(mut extensions: &[u8], number: u16) -> Result<&[u8], Rejected> {
    while !extensions.is_empty() {
        let kind = array::<2>(&mut extensions)?;
        let body = take::<2>(&mut extensions)?;
        if kind == number.to_be_bytes() {
            return Ok(body);
        }
    }
    Err(Rejected)
}

impl Tls {
    /// None for the few random numbers that are no valid secret.
    pub fn new(trust: &'static Trust, random: &Key, secret: &Key) -> Option<Self> {
        let secret = crypto::secret(secret)?;
        let mut hello = vec![CLIENT_HELLO];
        list::<3>(&mut hello, |m| {
            m.extend([3, 3]);
            m.extend(random);
            list::<1>(m, |_| ());
            list::<2>(m, |m| m.extend(AES_128_GCM_SHA256));
            list::<1>(m, |m| m.push(0));
            list::<2>(m, |m| {
                let mut extension = |number: u16, write: &dyn Fn(&mut Vec<u8>)| {
                    m.extend(number.to_be_bytes());
                    list::<2>(m, write);
                };
                extension(0, &|m| {
                    list::<2>(m, |m| {
                        m.push(0);
                        list::<2>(m, |m| m.extend(trust.name.as_bytes()));
                    })
                });
                extension(10, &|m| list::<2>(m, |m| m.extend(P256)));
                extension(13, &|m| list::<2>(m, |m| m.extend(SIGNATURES.as_flattened())));
                extension(43, &|m| list::<1>(m, |m| m.extend(TLS_1_3)));
                extension(51, &|m| {
                    list::<2>(m, |m| {
                        m.extend(P256);
                        list::<2>(m, |m| m.extend(crypto::public(&secret).as_bytes()));
                    })
                });
            });
        });
        let mut tls = Self {
            trust,
            step: Step::Hello,
            secret,
            input: Vec::new(),
            messages: Vec::new(),
            transcript: hello.clone(),
            server_key: Vec::new(),
            unchecked: Vec::new(),
            handshake_secret: [0; 32],
            server_secret: [0; 32],
            client_secret: [0; 32],
            reading: None,
            writing: None,
            out: Vec::new(),
        };
        tls.write(HANDSHAKE, &hello);
        Some(tls)
    }

    pub fn is_open(&self) -> bool {
        self.step == Step::Open
    }

    pub fn receive(&mut self, data: &[u8]) -> Result<(), Failure> {
        // Doubling a nearly complete record can require over 30 KiB of contiguous RAM.
        // Leave the connection cleanly if even the exact size no longer fits.
        self.input.try_reserve_exact(data.len()).map_err(|_| NO_MEMORY)?;
        self.input.extend_from_slice(data);
        Ok(())
    }

    /// Bytes that wait to be sent.
    pub fn output(&mut self) -> &mut Vec<u8> {
        &mut self.out
    }

    /// Encrypts for the server. Only for an open connection.
    pub fn send(&mut self, data: &[u8]) {
        if self.is_open() {
            data.chunks(MAX_RECORD).for_each(|part| self.write(DATA, part));
        }
    }

    fn write(&mut self, kind: u8, data: &[u8]) {
        let Some(cipher) = &mut self.writing else {
            self.out.extend([kind, 3, 3]);
            list::<2>(&mut self.out, |out| out.extend(data));
            return;
        };
        let len = (data.len() + 1 + crypto::TAG) as u16;
        let head = [DATA, 3, 3, (len >> 8) as u8, len as u8];
        let mut body = Vec::with_capacity(len.into());
        body.extend(data);
        body.push(kind);
        cipher.seal(&head, &mut body);
        self.out.extend(head);
        self.out.extend(body);
    }

    /// Does one step, so that the calculations of a handshake come in pieces: one signature,
    /// one message, or one record. Returns the data in it, and None when there is nothing more to do.
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>, Failure> {
        if let Some(signature) = self.unchecked.pop() {
            return signature.check().map(|()| Some(Vec::new())).map_err(|_| "TlsCertificate".into());
        }
        if let Some(message) = self.message()? {
            let done = if self.is_open() { self.later(&message) } else { self.handshake(&message) };
            return done.map(|()| Some(Vec::new()));
        }
        let Some((kind, body)) = self.record()? else { return Ok(None) };
        match kind {
            HANDSHAKE if self.messages.len() + body.len() <= MAX_HANDSHAKE => self.messages.extend(body),
            DATA if self.is_open() => return Ok(Some(body)),
            // For old network devices, without a meaning.
            CHANGE_CIPHER if !self.is_open() => (),
            ALERT if body.last() == Some(&0) => return Err("TlsClosed".into()),
            ALERT => return Err(alloc::format!("TlsAlert {}", body.last().unwrap_or(&0)).into()),
            _ => return Err("TlsRecord".into()),
        }
        Ok(Some(Vec::new()))
    }

    fn message(&mut self) -> Result<Option<Vec<u8>>, Failure> {
        let [_, a, b, c, rest @ ..] = &self.messages[..] else { return Ok(None) };
        let len = usize::from(*a) << 16 | usize::from(*b) << 8 | usize::from(*c);
        if len > MAX_HANDSHAKE - 4 {
            return Err("TlsMessage".into());
        }
        Ok((rest.len() >= len).then(|| self.messages.drain(..4 + len).collect()))
    }

    /// The next whole record, decrypted.
    fn record(&mut self) -> Result<Option<(u8, Vec<u8>)>, Failure> {
        let [kind, 3, minor, a, b, rest @ ..] = &self.input[..] else {
            return if self.input.len() < 5 { Ok(None) } else { Err("TlsRecord".into()) };
        };
        let (kind, len) = (*kind, usize::from(*a) << 8 | usize::from(*b));
        if len > MAX_RECORD + 256 {
            return Err("TlsRecord".into());
        }
        if rest.len() < len {
            // Reserve once for this validated length instead of moving the record on every TCP read.
            self.input.try_reserve_exact(len - rest.len()).map_err(|_| NO_MEMORY)?;
            return Ok(None);
        }
        // Decrypt in the receive buffer. Only the beginning of the next record needs a copy.
        let head = [kind, 3, *minor, *a, *b];
        let mut next = Vec::new();
        next.try_reserve_exact(rest.len() - len).map_err(|_| NO_MEMORY)?;
        next.extend_from_slice(&rest[len..]);
        let mut body = core::mem::replace(&mut self.input, next);
        body.truncate(5 + len);
        body.drain(..5);
        let Some(cipher) = self.reading.as_mut().filter(|_| kind != CHANGE_CIPHER) else {
            return Ok(Some((kind, body)));
        };
        if kind != DATA || cipher.open(&head, &mut body).is_err() {
            return Err("TlsRecord".into());
        }
        // The real kind is behind the content, and zeros may follow it.
        while body.last() == Some(&0) {
            body.pop();
        }
        let kind = body.pop().filter(|k| *k != CHANGE_CIPHER && body.len() <= MAX_RECORD);
        Ok(Some((kind.ok_or("TlsRecord")?, body)))
    }

    fn handshake(&mut self, message: &[u8]) -> Result<(), Failure> {
        let body = &message[4..];
        match (self.step, message[0]) {
            (Step::Hello, SERVER_HELLO) => {
                let shared = self.hello(body).map_err(|_| "TlsHello")?;
                self.transcript.extend(message);
                let early = hmac(&[0; 32], &[&[0; 32]]);
                self.handshake_secret = hmac(&expand(&early, "derived", &sha256(&[]), 32), &[&shared]);
                let hash = sha256(&[&self.transcript]);
                self.client_secret = expand(&self.handshake_secret, "c hs traffic", &hash, 32);
                self.server_secret = expand(&self.handshake_secret, "s hs traffic", &hash, 32);
                self.reading = Some(Cipher::new(self.server_secret));
                self.step = Step::Extensions;
                // Nothing may be left from before the keys changed.
                return if self.messages.is_empty() { Ok(()) } else { Err("TlsHello".into()) };
            }
            (Step::Extensions, EXTENSIONS) => self.step = Step::Certificate,
            (Step::Certificate, CERTIFICATE) => {
                let chain = self.certificates(body).map_err(|_| "TlsCertificate")?;
                (self.server_key, self.unchecked) = (chain.key, chain.signatures);
                self.step = Step::Verify;
            }
            (Step::Verify, VERIFY) => {
                self.signature(body).map_err(|_| "TlsSignature")?;
                self.step = Step::Finished;
            }
            (Step::Finished, FINISHED) => {
                let expected = hmac(&expand(&self.server_secret, "finished", &[], 32), &[&sha256(&[&self.transcript])]);
                if !ct_eq(&expected, body) || !self.messages.is_empty() {
                    return Err("TlsFinished".into());
                }
                self.transcript.extend(message);
                self.open();
                return Ok(());
            }
            _ => return Err("TlsMessage".into()),
        }
        self.transcript.extend(message);
        Ok(())
    }

    /// Returns the shared secret.
    fn hello(&self, mut m: &[u8]) -> Result<Key, Rejected> {
        // The random number, which also marks a request for another hello, is only hashed. Such
        // a request has no key, so it ends here.
        array::<34>(&mut m)?;
        if !take::<1>(&mut m)?.is_empty() || array(&mut m)? != AES_128_GCM_SHA256 || array(&mut m)? != [0] {
            return Err(Rejected);
        }
        let extensions = take::<2>(&mut m)?;
        let mut share = find(extensions, 51)?;
        if find(extensions, 43)? != TLS_1_3 || array(&mut share)? != P256 {
            return Err(Rejected);
        }
        crypto::agree(&self.secret, take::<2>(&mut share)?)
    }

    fn certificates(&self, mut m: &[u8]) -> Result<cert::Chain, Rejected> {
        if !take::<1>(&mut m)?.is_empty() {
            return Err(Rejected);
        }
        let mut entries = take::<3>(&mut m)?;
        let mut list = Vec::new();
        // Nobody is authenticated yet, so a long list must not fill the memory.
        while !entries.is_empty() && list.len() <= cert::MAX_BETWEEN {
            list.push(take::<3>(&mut entries)?);
            // Extensions, and we asked for none.
            take::<2>(&mut entries)?;
        }
        cert::chain(&list, self.trust)
    }

    fn signature(&self, mut m: &[u8]) -> Result<(), Rejected> {
        if array(&mut m)? != SIGNATURES[usize::from(self.server_key.len() == 97)] {
            return Err(Rejected);
        }
        let hash = sha256(&[&self.transcript]);
        let signed = [&[b' '; 64][..], b"TLS 1.3, server CertificateVerify\0", &hash].concat();
        crypto::verify(&self.server_key, &signed, take::<2>(&mut m)?)
    }

    /// The server is who it should be, so prove that we have the keys and take the final ones.
    fn open(&mut self) {
        let hash = sha256(&[&self.transcript]);
        let master = hmac(&expand(&self.handshake_secret, "derived", &sha256(&[]), 32), &[&[0; 32]]);
        let finished = hmac(&expand(&self.client_secret, "finished", &[], 32), &[&hash]);
        self.writing = Some(Cipher::new(self.client_secret));
        self.write(HANDSHAKE, &[&[FINISHED, 0, 0, 32], &finished[..]].concat());
        self.writing = Some(Cipher::new(expand(&master, "c ap traffic", &hash, 32)));
        self.reading = Some(Cipher::new(expand(&master, "s ap traffic", &hash, 32)));
        self.step = Step::Open;
        (self.transcript, self.server_key) = (Vec::new(), Vec::new());
        for secret in [&mut self.handshake_secret, &mut self.server_secret, &mut self.client_secret] {
            *secret = [0; 32];
        }
    }

    /// Messages of an open connection.
    fn later(&mut self, message: &[u8]) -> Result<(), Failure> {
        match message {
            // We never resume.
            [TICKET, ..] => Ok(()),
            [KEY_UPDATE, 0, 0, 1, answer @ 0..=1] if self.messages.is_empty() => {
                self.reading = self.reading.as_ref().map(Cipher::next);
                if *answer == 1 {
                    self.write(HANDSHAKE, &[KEY_UPDATE, 0, 0, 1, 0]);
                    self.writing = self.writing.as_ref().map(Cipher::next);
                }
                Ok(())
            }
            _ => Err("TlsMessage".into()),
        }
    }
}
