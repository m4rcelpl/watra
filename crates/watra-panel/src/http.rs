//! As much of HTTP/1.1 as the panel needs. No sockets here.

use alloc::{borrow::Cow, format, string::String, vec::Vec};

pub struct File {
    path: &'static str,
    kind: &'static str,
    data: &'static [u8],
}

const fn file(path: &'static str, kind: &'static str, data: &'static [u8]) -> File {
    File { path, kind, data }
}

/// The look is shared with the front end of the hub, only the connection is different.
static FILES: [File; 7] = [
    file("/", "text/html; charset=utf-8", include_bytes!("../web/index.html")),
    file("/style.css", "text/css; charset=utf-8", include_bytes!("../../../web/style.css")),
    file("/app.js", "text/javascript; charset=utf-8", include_bytes!("../../../web/app.js")),
    file("/chart.js", "text/javascript; charset=utf-8", include_bytes!("../../../web/chart.js")),
    file("/connection.js", "text/javascript; charset=utf-8", include_bytes!("../web/connection.js")),
    file("/protocol.wasm", "application/wasm", include_bytes!(env!("PANEL_WASM"))),
    file("/icon.svg", "image/svg+xml", include_bytes!("../../../web/icon.svg")),
];

pub enum Content<'a> {
    File(&'static File),
    /// The body of `POST /packet`.
    Packet(&'a [u8]),
    /// With the status to say so.
    Refused(&'static str),
}

pub struct Request<'a> {
    pub content: Content<'a>,
    /// Bytes of the whole request.
    pub len: usize,
    /// The browser may send another request on the same connection.
    pub keep: bool,
}

/// Returns None while the request is not complete.
pub fn parse(input: &[u8]) -> Option<Request<'_>> {
    let refused = |status, len| Some(Request { content: Content::Refused(status), len, keep: false });
    let bad = refused("400 Bad Request", input.len());
    let end = input.windows(4).position(|w| w == b"\r\n\r\n")?;
    let Ok(head) = core::str::from_utf8(&input[..end]) else { return bad };
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) = (first.next(), first.next(), first.next(), first.next())
    else {
        return bad;
    };
    let (mut length, mut keep) = (None, version == "HTTP/1.1");
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { return bad };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            // Two lengths, or something else than digits, and nobody knows where the next request starts.
            let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            match value.parse::<usize>() {
                Ok(n) if digits && length.is_none() => length = Some(n),
                _ => return bad,
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return refused("411 Length Required", input.len());
        } else if name.eq_ignore_ascii_case("connection") && value.eq_ignore_ascii_case("close") {
            keep = false;
        }
    }
    let start = end + 4;
    let Some(len) = start.checked_add(length.unwrap_or(0)) else { return bad };
    if len > watra_net::tcp::WINDOW {
        return refused("413 Content Too Large", input.len());
    }
    let body = input.get(start..len)?;
    let path = target.split('?').next().unwrap_or_default();
    let content = match (method, path) {
        ("POST", "/packet") => Content::Packet(body),
        ("GET", _) => FILES.iter().find(|f| f.path == path).map_or(Content::Refused("404 Not Found"), Content::File),
        _ => Content::Refused("405 Method Not Allowed"),
    };
    Some(Request { content, len, keep })
}

pub struct Response {
    status: &'static str,
    kind: &'static str,
    pub body: Cow<'static, [u8]>,
}

impl Response {
    pub fn file(f: &'static File) -> Self {
        Self { status: "200 OK", kind: f.kind, body: f.data.into() }
    }

    pub fn refusal(status: &'static str) -> Self {
        Self { status, kind: "text/plain", body: status.as_bytes().into() }
    }

    /// A refused packet gets no reason, like on every other link.
    pub fn packet(answer: Option<Vec<u8>>) -> Self {
        match answer {
            Some(a) => Self { status: "200 OK", kind: "application/octet-stream", body: a.into() },
            None => Self::refusal("403 Forbidden"),
        }
    }

    pub fn head(&self, keep: bool) -> String {
        format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\nCache-Control: no-store\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
             img-src 'self'; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'\r\n\
             X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n\r\n",
            self.status,
            self.kind,
            self.body.len(),
            if keep { "keep-alive" } else { "close" },
        )
    }
}
