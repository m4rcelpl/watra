//! One HTTPS GET at a time. Only the model and a release number leave the device.
use crate::{Carrier, Failure, Wire, cert::Trust, tls::Tls};
use alloc::{boxed::Box, format, vec::Vec};
use watra_proto::{
    crypto::Key,
    msg::update::{HEAD, PIECE},
};

// Let's Encrypt YE2, the direct issuer for watra.cc. Independent of the firmware signing key.
#[rustfmt::skip]
static HOST: Trust = Trust {
    name: "watra.cc",
    authority: &[
        0x04,0x71,0x9a,0xb4,0x33,0x91,0xd6,0xc4,0x10,0xbd,0xcc,0xa9,0x7b,0x77,0x74,
        0x94,0x2d,0xb5,0x87,0x38,0xed,0xac,0x64,0x74,0x34,0xc7,0xb9,0xde,0x53,0x3e,
        0xa3,0x36,0xcf,0x9b,0x92,0x0f,0x97,0x26,0x93,0x45,0xab,0x1e,0x55,0x97,0xbe,
        0x79,0x6f,0xa8,0x12,0xea,0x88,0x1d,0xf8,0x92,0x5b,0xb1,0x21,0xb9,0x8c,0xc8,
        0x08,0xaa,0xdf,0xf6,0x03,0xe9,0xef,0x34,0xfe,0xf5,0x76,0xe7,0xd2,0xbc,0x5d,
        0x02,0x1d,0x8c,0x55,0xe5,0xa1,0x83,0x9a,0xd2,0x62,0x14,0xef,0x57,0xfb,0x1d,
        0x0d,0x3d,0x3e,0xf6,0x03,0x97,0x0f,
    ],
};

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
            self.data.extend(data);
        }
        if self.headers {
            let end = self.data.windows(4).position(|w| w == b"\r\n\r\n");
            if end.unwrap_or(self.data.len()) > 4096 {
                return Err("Header".into());
            }
            let Some(end) = end else { return Ok(()) };
            let mut lines = core::str::from_utf8(&self.data[..end]).map_err(|_| "Header")?.split("\r\n");
            let status = lines.next().unwrap_or_default();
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
                        self.tls.receive(&bytes);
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
}
