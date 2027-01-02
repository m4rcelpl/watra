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

/// Changes with every file. The files mention each other as `/app.js?v=<version>`.
const VERSION: &str = env!("PANEL_VERSION");
/// In quotes, as HTTP wants it.
const TAG: &str = concat!("\"", env!("PANEL_VERSION"), "\"");

macro_rules! packed {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".gz"))
    };
}

const HTML: &str = "text/html; charset=utf-8";
const MANIFEST: &str = "application/manifest+json";
const SCRIPT: &str = "text/javascript; charset=utf-8";

/// Packed with gzip, which every browser understands. The look is shared with the front end of the hub, only the connection is different.
static FILES: [File; 19] = [
    file("/recovery.js", SCRIPT, packed!("recovery.js")),
    file("/panel.webmanifest", MANIFEST, packed!("panel.webmanifest")),
    file("/button.webmanifest", MANIFEST, packed!("button.webmanifest")),
    file("/icon192.png", "image/png", packed!("icon192.png")),
    file("/icon512.png", "image/png", packed!("icon512.png")),
    file("/", HTML, packed!("index.html")),
    // One button for one person, opened with a link from the owner.
    file("/przycisk", HTML, packed!("button.html")),
    file("/style.css", "text/css; charset=utf-8", packed!("style.css")),
    file("/language.js", SCRIPT, packed!("language.js")),
    file("/app.js", SCRIPT, packed!("app.js")),
    file("/chart.js", SCRIPT, packed!("chart.js")),
    file("/qr.js", SCRIPT, packed!("qr.js")),
    file("/connection.js", SCRIPT, packed!("connection.js")),
    file("/protocol.js", SCRIPT, packed!("protocol.js")),
    file("/button.js", SCRIPT, packed!("button.js")),
    file("/offline.js", SCRIPT, packed!("offline.js")),
    file("/protocol.bin", "application/octet-stream", packed!("protocol.bin")),
    file("/icon.svg", "image/svg+xml", packed!("icon.svg")),
    file("/icon.png", "image/png", packed!("icon.png")),
];

/// How long a browser may use a copy.
#[derive(Clone, Copy, PartialEq)]
pub enum Keep {
    /// It must ask every time whether the copy is still good.
    Ask,
    /// The address contains the version, so this never changes.
    Forever,
}

pub enum Content<'a> {
    File(&'static File, Keep),
    /// The browser has this file already.
    Known(&'static File, Keep),
    /// The body of `POST /packet`.
    Packet(&'a [u8]),
    /// On the network of the device itself every other page leads to the panel.
    Elsewhere,
    /// With the status to say so.
    Refused(&'static str),
}

pub struct Request<'a> {
    pub content: Content<'a>,
    /// Remaining packets in this request, if any.
    pub next: Option<Batch>,
    /// Bytes consumed up to and including this packet.
    pub len: usize,
    /// The browser may send another request on the same connection.
    pub keep: bool,
}

// A full WRITE has the request type, id, operation, step, release number and offset.
const FRAME: usize = watra_proto::session::OVERHEAD + 1 + 8 + 1 + 1 + 4 + 4 + watra_proto::msg::update::PIECE;

/// Leave the rest in TCP so that even a large upload takes only one packet per poll.
#[derive(Clone, Copy)]
pub struct Batch {
    left: usize,
    keep: bool,
}

impl Batch {
    pub fn read(self, input: &[u8]) -> Option<Request<'_>> {
        let data = input.get(..FRAME)?;
        if data.first() != Some(&watra_proto::packet::DATA) {
            return Some(Request { content: Content::Refused("400 Bad Request"), len: FRAME, keep: false, next: None });
        }
        let next = (self.left > 1).then(|| Self { left: self.left - 1, keep: self.keep });
        Some(Request { content: Content::Packet(data), len: FRAME, keep: self.keep, next })
    }
}

/// Returns None while the request is not complete. `portal` means the network of the device itself.
pub fn parse(input: &[u8], portal: bool) -> Option<Request<'_>> {
    let refused = |status, len| Some(Request { content: Content::Refused(status), len, keep: false, next: None });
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
    let (mut host, mut origin) = (None, None);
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
            host = Some(value);
        } else if name.eq_ignore_ascii_case("origin") {
            origin = Some(value);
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
    if method == "POST" && target == "/packets" {
        if portal || !is_our_page(host, origin) {
            return refused("403 Forbidden", input.len());
        }
        let bytes = len - start;
        if !bytes.is_multiple_of(FRAME) || !(2..=16).contains(&(bytes / FRAME)) {
            return bad;
        }
        let mut request = Batch { left: bytes / FRAME, keep }.read(input.get(start..)?)?;
        request.len += start;
        return Some(request);
    }
    if len > watra_net::tcp::WINDOW {
        return refused("413 Content Too Large", input.len());
    }
    let body = input.get(start..len)?;
    let content = match route(method, target, known, body) {
        _ if !here => Content::Elsewhere,
        Content::Packet(_) if !is_our_page(host, origin) => Content::Refused("403 Forbidden"),
        content => content,
    };
    Some(Request { content, len, keep, next: None })
}

/// Whether a packet comes from the page of this device. Any page in the browser can send requests here, and
/// one with a name that suddenly leads to this address could also read the answers. Programs send no origin.
fn is_our_page(host: Option<&str>, origin: Option<&str>) -> bool {
    let same = origin.is_none_or(|o| host.is_some_and(|h| o.strip_prefix("http://") == Some(h)));
    same && host.is_none_or(is_home_name)
}

/// An address, or a name that only a home network gives. Whoever owns a name on the internet can point it here.
fn is_home_name(host: &str) -> bool {
    const ENDS: [&str; 8] =
        [".local", ".lan", ".home", ".home.arpa", ".internal", ".localdomain", ".fritz.box", ".localhost"];
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name).trim_end_matches('.');
    let ends = |end: &&str| {
        let at = name.len().checked_sub(end.len());
        at.and_then(|at| name.get(at..)).is_some_and(|last| last.eq_ignore_ascii_case(end))
    };
    !name.contains('.') || name.parse::<core::net::Ipv4Addr>().is_ok() || ENDS.iter().any(ends)
}

/// What a request asks for, no matter how it came here. `known` are the versions that the browser
/// has, from `If-None-Match`.
pub fn route<'a>(method: &str, target: &str, known: &str, body: &'a [u8]) -> Content<'a> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let keep = match query.split('&').find_map(|q| q.strip_prefix("v=")) {
        None => Keep::Ask,
        Some(VERSION) => Keep::Forever,
        // A page from before an update. The rest of it must not come from after that.
        Some(_) => return Content::Refused("404 Not Found"),
    };
    match (method, path) {
        ("POST", "/packet") => Content::Packet(body),
        ("GET", _) => match FILES.iter().find(|f| f.path == path) {
            None => Content::Refused("404 Not Found"),
            Some(f) if known.contains(TAG) => Content::Known(f, keep),
            Some(f) => Content::File(f, keep),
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
         manifest-src 'self'; worker-src 'self'; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'",
    ),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
];

pub struct Response {
    pub status: &'static str,
    kind: &'static str,
    /// A file of the page, or the news that it is still the same.
    page: Option<Keep>,
    elsewhere: bool,
    pub body: Cow<'static, [u8]>,
}

impl Response {
    pub fn file(f: &'static File, keep: Keep) -> Self {
        Self { status: "200 OK", kind: f.kind, page: Some(keep), elsewhere: false, body: f.data.into() }
    }

    /// With the same headers as the file, because a browser takes them over into its copy.
    pub fn known(f: &'static File, keep: Keep) -> Self {
        Self { status: "304 Not Modified", body: Cow::Borrowed(&[]), ..Self::file(f, keep) }
    }

    /// Leads to the page. A phone that looks for the internet takes this as "you have to log in first".
    pub fn elsewhere() -> Self {
        Self { elsewhere: true, ..Self::refusal("302 Found") }
    }

    pub fn refusal(status: &'static str) -> Self {
        Self { status, kind: "text/plain", page: None, elsewhere: false, body: status.as_bytes().into() }
    }

    /// A refused packet gets no reason, like on every other link.
    pub fn packet(answer: Option<Vec<u8>>) -> Self {
        match answer {
            Some(a) => Self {
                status: "200 OK",
                kind: "application/octet-stream",
                page: None,
                elsewhere: false,
                body: a.into(),
            },
            None => Self::refusal("403 Forbidden"),
        }
    }

    /// Without those that only matter for one connection.
    pub fn headers(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let cache = match self.page {
            None => "no-store",
            Some(Keep::Ask) => "private, no-cache",
            // Also in the copies of Cloudflare, close to the phone. The page is no secret.
            Some(Keep::Forever) => "public, max-age=31536000, immutable",
        };
        let page = self.page.map(|_| [("ETag", TAG), ("Content-Encoding", "gzip")]);
        let kept = page.into_iter().flatten().chain([("Cache-Control", cache)]);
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
