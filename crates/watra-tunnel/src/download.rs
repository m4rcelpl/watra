//! One HTTPS GET at a time. Only the model and a release number leave the device.
use crate::{
    Carrier, Failure, Wire,
    cert::{Authority, Trust},
    tls::{NO_MEMORY, Tls},
};
use alloc::{boxed::Box, format, vec::Vec};
use watra_proto::{
    crypto::Key,
    msg::update::{HEAD, PIECE},
};

/// Cloudflare chooses who certifies watra.cc and changes it without asking, so we know the roots and
/// not the issuers below them. Independent of the firmware signing key.
#[rustfmt::skip]
static HOST: Trust = Trust {
    name: "watra.cc",
    authorities: &[
        // Google Trust Services, valid until June 2036.
        Authority {
            name: "GTS Root R4",
            key: &[
                0x04,0xf3,0x74,0x73,0xa7,0x68,0x8b,0x60,0xae,0x43,0xb8,0x35,0xc5,0x81,0x30,
                0x7b,0x4b,0x49,0x9d,0xfb,0xc1,0x61,0xce,0xe6,0xde,0x46,0xbd,0x6b,0xd5,0x61,
                0x18,0x35,0xae,0x40,0xdd,0x73,0xf7,0x89,0x91,0x30,0x5a,0xeb,0x3c,0xee,0x85,
                0x7c,0xa2,0x40,0x76,0x3b,0xa9,0xc6,0xb8,0x47,0xd8,0x2a,0xe7,0x92,0x91,0x6a,
                0x73,0xe9,0xb1,0x72,0x39,0x9f,0x29,0x9f,0xa2,0x98,0xd3,0x5f,0x5e,0x58,0x86,
                0x65,0x0f,0xa1,0x84,0x65,0x06,0xd1,0xdc,0x8b,0xc9,0xc7,0x73,0xc8,0x8c,0x6a,
                0x2f,0xe5,0xc4,0xab,0xd1,0x1d,0x8a,
            ],
        },
        // Let's Encrypt, valid until September 2045.
        Authority {
            name: "Root YE",
            key: &[
                0x04,0x3c,0x12,0xff,0xab,0xe1,0xad,0xc5,0x6a,0x71,0xb0,0x68,0xfb,0x08,0x1d,
                0x23,0x77,0xf0,0x9f,0xdc,0x7b,0x0c,0xd2,0x49,0x39,0x8f,0xe5,0x4c,0xeb,0x62,
                0xd2,0xf9,0x30,0xb9,0x13,0x7c,0xed,0x18,0x44,0x85,0x31,0xf5,0xec,0x4e,0xd7,
                0xc8,0x58,0xd6,0xb0,0xf6,0x21,0x20,0xfb,0x7f,0xc3,0x33,0xaa,0xc5,0x37,0x76,
                0x6f,0xee,0x19,0x24,0xdc,0xbd,0x20,0x3d,0x38,0x63,0x2c,0x05,0xf5,0x4e,0x73,
                0x6a,0xc0,0xd5,0xc8,0x64,0x8d,0x12,0xb5,0x4d,0xb7,0x3f,0x2e,0x48,0x68,0x79,
                0x8b,0x35,0xbc,0xee,0x3e,0xfb,0x19,
            ],
        },
        // SSL.com, valid until August 2046.
        Authority {
            name: "SSL.com TLS ECC Root CA 2022",
            key: &[
                0x04,0x45,0x29,0x35,0x73,0xfa,0xc2,0xb8,0x23,0xce,0x14,0x7d,0xa8,0xb1,0x4d,
                0xa0,0x5b,0x36,0xee,0x2a,0x2c,0x53,0xc3,0x60,0x09,0x35,0xb2,0x24,0x66,0x26,
                0x69,0xc0,0xb3,0x95,0xd6,0x5d,0x92,0x40,0x19,0x0e,0xc6,0xa5,0x13,0x70,0xf4,
                0xef,0x12,0x51,0x28,0x5d,0xe7,0xcc,0xbd,0xf9,0x3c,0x85,0xc1,0xcf,0x94,0x90,
                0xc9,0x2b,0xce,0x92,0x42,0x58,0x59,0x67,0xfd,0x94,0x27,0x10,0x64,0x8c,0x4f,
                0x04,0xb1,0x4d,0x49,0xe4,0x7b,0x4f,0x9b,0xf5,0xe7,0x08,0xf8,0x03,0x88,0xf7,
                0xa7,0xc3,0x92,0x4b,0x19,0x54,0x81,
            ],
        },
    ],
};

/// The server answers, but has no such file.
pub const MISSING: &str = "Missing";

#[derive(Default)]
pub struct Download(Option<Box<Request>>);

struct Request {
    tls: Tls,
    sent: bool,
    until: u64,
    idle: u64,
    response: Response,
}

struct Response {
    headers: bool,
    first: bool,
    left: usize,
    data: Vec<u8>,
}

impl Response {
    fn new(size: u32) -> Self {
        Self { headers: true, first: true, left: HEAD + size as usize, data: Vec::new() }
    }

    fn push(&mut self, data: Vec<u8>) -> Result<(), Failure> {
        if self.data.is_empty() {
            self.data = data;
        } else {
            // A partial flash piece can straddle records. Avoid doubling the previous record.
            self.data.try_reserve_exact(data.len()).map_err(|_| NO_MEMORY)?;
            self.data.extend_from_slice(&data);
        }
        if self.headers {
            let end = self.data.windows(4).position(|w| w == b"\r\n\r\n");
            if end.unwrap_or(self.data.len()) > 4096 {
                return Err("Header".into());
            }
            let Some(end) = end else { return Ok(()) };
            let mut lines = core::str::from_utf8(&self.data[..end]).map_err(|_| "Header")?.split("\r\n");
            let status = lines.next().unwrap_or_default();
            if status.starts_with("HTTP/1.1 404 ") {
                return Err(MISSING.into());
            }
            if !status.starts_with("HTTP/1.1 200 ") {
                return Err("Status".into());
            }
            let mut length = None;
            for line in lines {
                let (name, value) = line.split_once(':').ok_or("Header")?;
                if name.eq_ignore_ascii_case("content-length") {
                    if length.is_some() {
                        return Err("Size".into());
                    }
                    length = Some(value.trim().parse::<usize>().map_err(|_| "Size")?);
                }
                if name.eq_ignore_ascii_case("transfer-encoding") || name.eq_ignore_ascii_case("content-encoding") {
                    return Err("Encoding".into());
                }
            }
            if length != Some(self.left) {
                return Err("Size".into());
            }
            self.data.drain(..end + 4);
            self.headers = false;
        }
        if self.data.len() > self.left {
            return Err("Size".into());
        }
        Ok(())
    }

    // A few bytes left after the last flash write must not hold an entire TLS record
    // while the next record is assembled.
    fn compact(&mut self) -> Result<(), Failure> {
        if !self.headers && self.data.capacity() > PIECE && self.data.len() < PIECE {
            let mut tail = Vec::new();
            tail.try_reserve_exact(self.data.len()).map_err(|_| NO_MEMORY)?;
            tail.extend_from_slice(&self.data);
            self.data = tail;
        }
        Ok(())
    }

    fn take(&mut self) -> Option<Vec<u8>> {
        let n = if self.first { HEAD } else { PIECE.min(self.left) };
        if self.headers || n == 0 || self.data.len() < n {
            return None;
        }
        self.first = false;
        self.left -= n;
        Some(self.data.drain(..n).collect())
    }
}

impl Download {
    pub fn stop(&mut self, line: &mut impl Carrier) {
        if self.0.take().is_some() {
            line.close();
        }
    }

    /// The caller keeps the same target until completion. Return at most one flash write per poll.
    pub fn poll(
        &mut self,
        now: u64,
        board: &str,
        number: u32,
        size: u32,
        random: &mut impl FnMut() -> Key,
        line: &mut impl Carrier,
    ) -> Result<Option<Vec<u8>>, Failure> {
        if self.0.is_none() {
            let tls = Tls::new(&HOST, &random(), &random()).ok_or("Secret")?;
            line.open(HOST.name, 443, random());
            self.0 = Some(Box::new(Request {
                tls,
                sent: false,
                until: now + 600_000,
                idle: now + 25_000,
                response: Response::new(size),
            }));
        }
        let Some(req) = self.0.as_mut() else { return Err("Request".into()) };
        let result = req.poll(now, board, number, line);
        if result.is_err() || req.response.left == 0 {
            self.stop(line);
        }
        result
    }
}

impl Request {
    fn poll(
        &mut self,
        now: u64,
        board: &str,
        number: u32,
        line: &mut impl Carrier,
    ) -> Result<Option<Vec<u8>>, Failure> {
        if now >= self.idle || now >= self.until {
            return Err("Timeout".into());
        }
        if let Some(piece) = self.response.take() {
            return Ok(Some(piece));
        }
        self.response.compact()?;
        // Drain complete records before reading TCP again, even after the peer sent FIN.
        if let Some(data) = self.tls.poll()? {
            if !data.is_empty() {
                if !self.sent {
                    return Err("Early".into());
                }
                self.response.push(data)?;
            }
        } else {
            match line.wire() {
                Wire::Opening => return Ok(None),
                Wire::Closed => return Err("Closed".into()),
                Wire::Open => {
                    let bytes = line.read();
                    if !bytes.is_empty() {
                        self.idle = now + 25_000;
                        self.tls.receive(&bytes)?;
                    }
                }
            }
        }
        if self.tls.is_open() && !self.sent {
            let file = if number == 0 { "latest".into() } else { format!("{number}.watra") };
            let get = format!(
                "GET /firmware/{board}/{file} HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
                HOST.name
            );
            self.tls.send(get.as_bytes());
            self.sent = true;
        }
        if !self.tls.output().is_empty() {
            line.write(core::mem::take(self.tls.output()));
        }
        Ok(self.response.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert;
    use alloc::vec;
    #[test]
    fn reads_a_header_across_encrypted_records_and_closes_the_line() {
        let (tls, mut net) = crate::tests::download_session();
        let mut d =
            Download(Some(Box::new(Request { tls, sent: false, until: 100, idle: 50, response: Response::new(0) })));
        let mut result = None;
        for now in 0..10 {
            result = d.poll(now, "test", 0, 0, &mut || unreachable!(), &mut net).unwrap();
            if result.is_some() {
                break;
            }
        }
        assert_eq!(result, Some(vec![1; 128]));
        assert_eq!(net.wire(), Wire::Closed);
    }
    #[test]
    fn splits_at_flash_boundaries_even_when_headers_and_body_share_a_record() {
        let mut r = Response::new(1028);
        r.push(b"HTTP/1.1 200 OK\r\nContent-Len".to_vec()).unwrap();
        assert!(r.take().is_none());
        r.push([&b"gth: 1156\r\n\r\n"[..], &[1; 128], &[2; 1024], &[3; 4]].concat()).unwrap();
        assert_eq!(r.take(), Some(vec![1; 128]));
        assert_eq!(r.take(), Some(vec![2; 1024]));
        assert_eq!(r.take(), Some(vec![3; 4]));
        assert_eq!(r.left, 0);
    }
    #[test]
    fn a_partial_flash_piece_does_not_keep_the_previous_record_allocated() {
        let mut r = Response::new(16 * 1024);
        let mut first = b"HTTP/1.1 200 OK\r\nContent-Length: 16512\r\n\r\n".to_vec();
        first.extend(vec![1; HEAD + 15 * PIECE + 17]);
        r.push(first).unwrap();
        assert_eq!(r.take(), Some(vec![1; HEAD]));
        for _ in 0..15 {
            assert_eq!(r.take(), Some(vec![1; PIECE]));
        }
        assert!(r.take().is_none());
        r.compact().unwrap();
        assert_eq!(r.data.capacity(), 17);
        r.push(vec![2; PIECE - 17]).unwrap();
        assert_eq!(r.take().unwrap(), [vec![1; 17], vec![2; PIECE - 17]].concat());
        assert_eq!(r.left, 0);
    }

    #[test]
    fn rejects_redirects_unbounded_and_ambiguous_responses() {
        for h in [
            "302 Found\r\nContent-Length: 128",
            "200 OK\r\nContent-Length: 127",
            "200 OK\r\nContent-Length: 128\r\nContent-Length: 128",
            "200 OK\r\nTransfer-Encoding: chunked",
        ] {
            assert!(Response::new(0).push(format!("HTTP/1.1 {h}\r\n\r\n").into_bytes()).is_err());
        }
        assert!(Response::new(0).push(vec![0; 4097]).is_err());
    }
    #[test]
    fn a_file_that_is_not_there_is_no_failure_of_the_server() {
        let answer = |status: &str| {
            Response::new(0).push(format!("HTTP/1.1 {status}\r\nContent-Length: 538\r\n\r\n").into_bytes()).unwrap_err()
        };
        assert_eq!(answer("404 Not Found"), MISSING);
        assert_eq!(answer("503 Unavailable"), "Status");
    }
    /// Real certificates from January 2027.
    #[test]
    fn knows_all_authorities_that_cloudflare_uses_for_us() {
        let google: &[&[u8]] = &[include_bytes!("testdata/google-leaf.der"), include_bytes!("testdata/google-we6.der")];
        let encrypt: &[&[u8]] =
            &[include_bytes!("testdata/letsencrypt-leaf.der"), include_bytes!("testdata/letsencrypt-ye1.der")];
        let ssl: &[&[u8]] = &[
            include_bytes!("testdata/sslcom-leaf.der"),
            include_bytes!("testdata/sslcom-cloudflare.der"),
            include_bytes!("testdata/sslcom-transit.der"),
        ];
        let named = |name| Trust { name, ..HOST };
        for (list, trust) in [(google, &HOST), (encrypt, &named("letsencrypt.org")), (ssl, &named("example.com"))] {
            let chain = cert::chain(list, trust).unwrap();
            assert_eq!(chain.signatures.len(), list.len());
            assert!(chain.signatures.iter().all(|s| s.check().is_ok()));
            assert!(cert::chain(&list[..1], trust).is_err());
        }
        // Right authority, somebody else's name.
        assert!(cert::chain(encrypt, &HOST).is_err());
    }
}
