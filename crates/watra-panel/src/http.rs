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

/// Changes with every file, in quotes as HTTP wants it.
const VERSION: &str = env!("PANEL_VERSION");

macro_rules! packed {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".gz"))
    };
}

/// Packed with gzip, which every browser understands. The look is shared with the front end of the hub, only the connection is different.
static FILES: [File; 8] = [
    file("/", "text/html; charset=utf-8", packed!("index.html")),
    file("/style.css", "text/css; charset=utf-8", packed!("style.css")),
    file("/app.js", "text/javascript; charset=utf-8", packed!("app.js")),
    file("/chart.js", "text/javascript; charset=utf-8", packed!("chart.js")),
    file("/connection.js", "text/javascript; charset=utf-8", packed!("connection.js")),
    file("/offline.js", "text/javascript; charset=utf-8", packed!("offline.js")),
    file("/protocol.wasm", "application/wasm", packed!("watra_browser.wasm")),
    file("/icon.svg", "image/svg+xml", packed!("icon.svg")),
];

pub enum Content<'a> {
    File(&'static File),
    /// The browser has this file already.
    Known,
    /// The body of `POST /packet`.
    Packet(&'a [u8]),
    /// On the network of the device itself every other page leads to the panel.
    Elsewhere,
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

/// Returns None while the request is not complete. `portal` means the network of the device itself.
pub fn parse(input: &[u8], portal: bool) -> Option<Request<'_>> {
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
    let (mut length, mut keep, mut known, mut here) = (None, version == "HTTP/1.1", "", !portal);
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
        } else if name.eq_ignore_ascii_case("host") {
            here |= value == ADDRESS || value.ends_with(".local");
        } else if name.eq_ignore_ascii_case("if-none-match") {
            known = value;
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
    let content = if here { route(method, target, known, body) } else { Content::Elsewhere };
    Some(Request { content, len, keep })
}

/// What a request asks for, no matter how it came here. `known` are the versions that the browser
/// has, from `If-None-Match`.
pub fn route<'a>(method: &str, target: &str, known: &str, body: &'a [u8]) -> Content<'a> {
    let path = target.split('?').next().unwrap_or_default();
    match (method, path) {
        ("POST", "/packet") => Content::Packet(body),
        ("GET", _) => match FILES.iter().find(|f| f.path == path) {
            None => Content::Refused("404 Not Found"),
            Some(_) if known.contains(VERSION) => Content::Known,
            Some(f) => Content::File(f),
        },
        _ => Content::Refused("405 Method Not Allowed"),
    }
}

/// Of the device on its own network, as text and as the address of the page.
const ADDRESS: &str = "192.168.4.1";
const PAGE: &str = "http://192.168.4.1/";
const _: () = assert!(matches!(watra_net::host::IP, [192, 168, 4, 1]));

/// The page may load only its own files, and no other page may use it.
const RULES: [(&str, &str); 4] = [
    (
        "Content-Security-Policy",
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; \
         connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'",
    ),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
];

pub struct Response {
    pub status: &'static str,
    kind: &'static str,
    /// A file of the page, or the news that it is still the same.
    page: bool,
    elsewhere: bool,
    pub body: Cow<'static, [u8]>,
}

impl Response {
    pub fn file(f: &'static File) -> Self {
        Self { status: "200 OK", kind: f.kind, page: true, elsewhere: false, body: f.data.into() }
    }

    pub fn known() -> Self {
        let body = Cow::Borrowed(&[][..]);
        Self { status: "304 Not Modified", kind: "text/plain", page: true, elsewhere: false, body }
    }

    /// Leads to the page. A phone that looks for the internet takes this as "you have to log in first".
    pub fn elsewhere() -> Self {
        Self { elsewhere: true, ..Self::refusal("302 Found") }
    }

    pub fn refusal(status: &'static str) -> Self {
        Self { status, kind: "text/plain", page: false, elsewhere: false, body: status.as_bytes().into() }
    }

    /// A refused packet gets no reason, like on every other link.
    pub fn packet(answer: Option<Vec<u8>>) -> Self {
        match answer {
            Some(a) => Self {
                status: "200 OK",
                kind: "application/octet-stream",
                page: false,
                elsewhere: false,
                body: a.into(),
            },
            None => Self::refusal("403 Forbidden"),
        }
    }

    /// Without those that only matter for one connection.
    pub fn headers(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        // A browser may keep the page, but must ask every time whether it is still the same.
        let page = [("Cache-Control", "private, no-cache"), ("ETag", VERSION), ("Content-Encoding", "gzip")];
        let answer = [("Cache-Control", "no-store")];
        let (page, answer) = if self.page { (&page[..], &[][..]) } else { (&[][..], &answer[..]) };
        let kept: Vec<_> = page.iter().chain(answer).copied().collect();
        let elsewhere = self.elsewhere.then_some(("Location", PAGE));
        [("Content-Type", self.kind)].into_iter().chain(elsewhere).chain(kept).chain(RULES)
    }

    pub fn head(&self, keep: bool) -> String {
        let connection = if keep { "keep-alive" } else { "close" };
        let mut head = format!("HTTP/1.1 {}\r\n", self.status);
        for (name, value) in self.headers() {
            head += &format!("{name}: {value}\r\n");
        }
        // This answer never has a body, and a length would be that of the file.
        if !self.status.starts_with("304") {
            head += &format!("Content-Length: {}\r\n", self.body.len());
        }
        head + &format!("Connection: {connection}\r\n\r\n")
    }
}
