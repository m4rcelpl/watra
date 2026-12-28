//! As much of HTTP/1.1 as Apple Home sends.

use alloc::{format, vec::Vec};
use watra_json::Json;
use watra_proto::crypto::Rejected;

/// Longest request with its head. The longest real one is far below 1 kB.
pub const MAX_REQUEST: usize = 4096;

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
    /// Bytes of the whole request.
    pub len: usize,
}

impl<'a> Request<'a> {
    /// None while the request is not complete. After an error nobody knows where the next one starts.
    pub fn parse(input: &'a [u8]) -> Result<Option<Self>, Rejected> {
        let too_long = input.len() >= MAX_REQUEST;
        let Some(end) = input.windows(4).position(|w| w == b"\r\n\r\n") else {
            return if too_long { Err(Rejected) } else { Ok(None) };
        };
        let (head, rest) = (&input[..end], &input[end + 4..]);
        let mut lines = core::str::from_utf8(head).map_err(|_| Rejected)?.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some("HTTP/1.1"), None) =
            (first.next(), first.next(), first.next(), first.next())
        else {
            return Err(Rejected);
        };
        let mut length = None;
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(Rejected)?;
            if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(Rejected);
            }
            if name.eq_ignore_ascii_case("content-length") {
                let value = value.trim();
                if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Rejected);
                }
                length = Some(value.parse::<usize>().map_err(|_| Rejected)?);
            }
        }
        let length = length.unwrap_or(0);
        if length > MAX_REQUEST - 4 - end.min(MAX_REQUEST - 4) {
            return Err(Rejected);
        }
        let Some(body) = rest.get(..length) else { return Ok(None) };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Ok(Some(Self { method, path, query, body, len: end + 4 + length }))
    }
}

pub struct Response {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
}

impl Response {
    pub fn tlv(body: Vec<u8>) -> Self {
        Self { status: "200 OK", kind: "application/pairing+tlv8", body }
    }

    pub fn json(status: &'static str, body: &Json) -> Self {
        Self { status, kind: "application/hap+json", body: format!("{body}").into_bytes() }
    }

    pub fn empty(status: &'static str) -> Self {
        Self { status, kind: "", body: Vec::new() }
    }

    pub fn encode(&self) -> Vec<u8> {
        self.message("HTTP/1.1")
    }

    /// Something that nobody asked for, about a change.
    pub fn event(body: &Json) -> Vec<u8> {
        Self::json("200 OK", body).message("EVENT/1.0")
    }

    fn message(&self, version: &str) -> Vec<u8> {
        let mut out = format!("{version} {}\r\n", self.status);
        if !self.kind.is_empty() {
            out += &format!("Content-Type: {}\r\nContent-Length: {}\r\n", self.kind, self.body.len());
        } else if !self.status.starts_with("204") {
            out += "Content-Length: 0\r\n";
        }
        out += "\r\n";
        let mut out = out.into_bytes();
        out.extend(&self.body);
        out
    }
}
