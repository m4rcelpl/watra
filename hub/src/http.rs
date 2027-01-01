//! The web server: front end, API and live updates.
//!
//! Protections, because every web page in the browser can send requests to this address:
//! - it listens on the loopback interface only,
//! - `Host` must be the local one, which stops DNS rebinding,
//! - changes need `Origin` to be this page and JSON as the content type, which stops forgery,
//! - everything except the login needs a session cookie that scripts cannot read,
//! - a strict content security policy: no foreign and no inline scripts.

use crate::{
    core::{Hub, unix_ms},
    flash,
    json::Json,
    map,
    store::{hex, unhex},
    update,
};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use watra_proto::{
    codec::Writer,
    crypto::{Key, ct_eq, hmac},
    msg::Op,
};

const MAX_HEAD: u64 = 16 * 1024;
const MAX_BODY: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 64;
const SESSION_MS: u64 = 30 * 24 * 3600 * 1000;

const FILES: [(&str, &str, &[u8]); 8] = [
    ("/", "text/html; charset=utf-8", include_bytes!("../../web/index.html")),
    ("/style.css", "text/css; charset=utf-8", include_bytes!("../../web/style.css")),
    ("/language.js", "text/javascript; charset=utf-8", include_bytes!("../../web/language.js")),
    ("/app.js", "text/javascript; charset=utf-8", include_bytes!("../../web/app.js")),
    ("/connection.js", "text/javascript; charset=utf-8", include_bytes!("../../web/connection.js")),
    ("/qr.js", "text/javascript; charset=utf-8", include_bytes!("../../web/qr.js")),
    ("/chart.js", "text/javascript; charset=utf-8", include_bytes!("../../web/chart.js")),
    ("/icon.svg", "image/svg+xml", include_bytes!("../../web/icon.svg")),
];

pub struct Server {
    pub hub: Arc<Hub>,
    pub key: Key,
    pub port: u16,
    /// Where our firmware is built.
    pub firmware: PathBuf,
    /// Signed releases of it.
    pub releases: PathBuf,
    /// Reads the front end from here instead of the built-in copy, for work on it.
    pub web: Option<PathBuf>,
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }
}

struct Response {
    status: &'static str,
    kind: &'static str,
    extra: String,
    body: Vec<u8>,
}

fn json(status: &'static str, body: Json) -> Response {
    Response { status, kind: "application/json", extra: String::new(), body: body.to_string().into_bytes() }
}
fn error(status: &'static str, code: &str) -> Response {
    json(status, map! { "error": code })
}

pub fn run(server: Server) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, server.port))?;
    let server = Arc::new(server);
    let count = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if count.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
            count.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let (server, count) = (server.clone(), count.clone());
        thread::spawn(move || {
            // The browser closed the connection: nothing to do about it.
            let _ = server.serve(stream);
            count.fetch_sub(1, Ordering::Relaxed);
        });
    }
    Ok(())
}

/// For the whole request. With a limit only for each piece, one byte now and then would keep a connection for ever.
const REQUEST: Duration = Duration::from_secs(10);

struct Until<'a> {
    stream: &'a TcpStream,
    end: Instant,
}

impl Read for Until<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

fn read_request(stream: &TcpStream, time: Duration) -> io::Result<Option<Request>> {
    let mut reader = BufReader::new(Until { stream, end: Instant::now() + time }.take(MAX_HEAD));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else { return Ok(None) };
    let (method, path) = (method.to_string(), path.split('?').next().unwrap_or_default().to_string());
    let mut headers = Vec::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None); // cut off, or too long
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((k, v)) = line.split_once(':') else { return Ok(None) };
        headers.push((k.to_ascii_lowercase(), v.trim().to_string()));
    }
    let mut request = Request { method, path, headers, body: Vec::new() };
    let len = match request.header("content-length") {
        None => 0,
        Some(v) => match v.parse::<usize>() {
            Ok(n) if n <= MAX_BODY => n,
            _ => return Ok(None),
        },
    };
    reader.get_mut().set_limit(len as u64);
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    request.body = body;
    Ok(Some(request))
}

impl Server {
    fn serve(&self, mut stream: TcpStream) -> io::Result<()> {
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let Some(request) = read_request(&stream, REQUEST)? else {
            return self.reply(&mut stream, error("400 Bad Request", "bad_request"));
        };
        if let Err(refused) = self.check(&request) {
            return self.reply(&mut stream, refused);
        }
        if request.method == "GET" && request.path == "/api/events" {
            return self.events(stream);
        }
        let response = self.route(&request);
        self.reply(&mut stream, response)
    }

    fn check(&self, r: &Request) -> Result<(), Response> {
        let hosts = [format!("127.0.0.1:{}", self.port), format!("localhost:{}", self.port)];
        let host = r.header("host").unwrap_or_default();
        if !hosts.iter().any(|h| h == host) {
            return Err(error("421 Misdirected Request", "wrong_host"));
        }
        match r.method.as_str() {
            "GET" => (),
            "POST" => {
                let same_origin = r.header("origin") == Some(&format!("http://{host}"));
                if !same_origin || r.header("content-type") != Some("application/json") {
                    return Err(error("403 Forbidden", "wrong_origin"));
                }
            }
            _ => return Err(error("405 Method Not Allowed", "method")),
        }
        if r.path.starts_with("/api/") && r.path != "/api/login" && !self.logged_in(r) {
            return Err(error("401 Unauthorized", "login"));
        }
        Ok(())
    }

    fn token(&self, expires: u64) -> String {
        format!("{expires}.{}", hex(&hmac(&self.key, &[b"watra-session", &expires.to_le_bytes()])))
    }

    fn logged_in(&self, r: &Request) -> bool {
        let cookies = r.header("cookie").unwrap_or_default();
        let Some(token) = cookies.split("; ").find_map(|c| c.strip_prefix("watra=")) else { return false };
        let expires = token.split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0);
        expires > unix_ms() && ct_eq(self.token(expires).as_bytes(), token.as_bytes())
    }

    fn reply(&self, stream: &mut TcpStream, r: Response) -> io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
             form-action 'none'; base-uri 'none'; frame-ancestors 'none'\r\n\
             X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n{}\r\n",
            r.status,
            r.kind,
            r.body.len(),
            r.extra
        )?;
        stream.write_all(&r.body)
    }

    /// Server-sent events: the whole state after every change, at most ten times a second.
    fn events(&self, mut stream: TcpStream) -> io::Result<()> {
        stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        )?;
        let mut seen = 0;
        loop {
            match self.hub.wait(seen, Duration::from_secs(15)) {
                Some((version, state)) => {
                    seen = version;
                    write!(stream, "data: {state}\n\n")?;
                }
                // Notices when the browser is gone.
                None => stream.write_all(b": still here\n\n")?,
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn route(&self, r: &Request) -> Response {
        if r.method == "GET" {
            if let Some((path, kind, built_in)) = FILES.iter().find(|f| f.0 == r.path) {
                let name = if *path == "/" { "index.html" } else { &path[1..] };
                let body = self.web.as_ref().and_then(|dir| std::fs::read(dir.join(name)).ok());
                return Response {
                    status: "200 OK",
                    kind,
                    extra: String::new(),
                    body: body.unwrap_or_else(|| built_in.to_vec()),
                };
            }
            let parts: Vec<&str> = r.path.split('/').collect();
            if let ["", "api", "devices", id, "history", entity] = parts[..]
                && let Ok(entity) = entity.parse()
            {
                return json("200 OK", self.hub.history(id, entity));
            }
            return error("404 Not Found", "not_found");
        }
        let body = std::str::from_utf8(&r.body).ok().and_then(Json::parse);
        let Some(body) = body else { return error("400 Bad Request", "bad_request") };
        if r.path == "/api/login" {
            return self.login(&body);
        }
        match self.action(&r.path, &body) {
            Ok(v) => json("200 OK", v),
            Err(code) => {
                let status = match code.as_str() {
                    "not_found" | "unknown_device" | "unknown_port" => "404 Not Found",
                    "bad_request" | "unsupported" | "wrong_token" | "no_tool" | "no_firmware" => "400 Bad Request",
                    "offline" | "asleep" | "timeout" | "busy" => "503 Service Unavailable",
                    _ => "500 Internal Server Error",
                };
                error(status, &code)
            }
        }
    }

    fn login(&self, body: &Json) -> Response {
        let ok = body.get("key").str().and_then(|k| unhex::<32>(k.trim())).is_some_and(|k| ct_eq(&k, &self.key));
        if !ok {
            thread::sleep(Duration::from_millis(500));
            return error("403 Forbidden", "wrong_key");
        }
        let token = self.token(unix_ms() + SESSION_MS);
        let mut r = json("200 OK", map! { "ok": true });
        r.extra =
            format!("Set-Cookie: watra={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}\r\n", SESSION_MS / 1000);
        r
    }

    fn action(&self, path: &str, body: &Json) -> Result<Json, String> {
        let bad = || "bad_request".to_string();
        let done = map! { "ok": true };
        let parts: Vec<&str> = path.split('/').collect();
        let (id, what) = match parts[..] {
            ["", "api", "pair"] => {
                self.hub.pair(body.get("port").int().ok_or_else(bad)?)?;
                return Ok(done);
            }
            ["", "api", "factory-reset"] => {
                self.hub.factory_reset(body.get("port").int().ok_or_else(bad)?)?;
                return Ok(done);
            }
            ["", "api", "flash"] => {
                let text = |name: &str| body.get(name).str().unwrap_or_default();
                let settings = flash::Settings {
                    board: text("board"),
                    name: text("name").trim(),
                    ssid: text("ssid"),
                    password: text("password"),
                    pin: text("pin"),
                    bluetooth: text("bluetooth"),
                };
                return flash::run(&self.hub, body.get("port").int().ok_or_else(bad)?, &self.firmware, &settings);
            }
            ["", "api", "devices", id, what] => (id, what),
            _ => return Err("not_found".into()),
        };
        let mut args = vec![0; 256];
        let mut w = Writer::new(&mut args);
        let op = match what {
            "set" => {
                let entity: u8 = body.get("entity").int().ok_or_else(bad)?;
                // Colors use all 32 bits, so accept them as an unsigned number too.
                let value = body.get("value");
                let value = value.int::<i32>().or_else(|| value.int::<u32>().map(|v| v as i32)).ok_or_else(bad)?;
                w.u8(entity).i32(value);
                Op::Set
            }
            "name" => {
                self.hub.rename(id, body.get("name").str().ok_or_else(bad)?.trim())?;
                return Ok(done);
            }
            "wifi" => {
                let (ssid, password) = (body.get("ssid").str(), body.get("password").str());
                w.bytes(ssid.ok_or_else(bad)?.as_bytes()).bytes(password.ok_or_else(bad)?.as_bytes());
                Op::WifiSet
            }
            "pin" => {
                w.bytes(body.get("pin").str().ok_or_else(bad)?.as_bytes());
                Op::Pin
            }
            "bluetooth" => {
                w.bytes(body.get("password").str().ok_or_else(bad)?.as_bytes());
                Op::Bluetooth
            }
            "reset" => {
                self.hub.reset(id)?;
                return Ok(done);
            }
            "wifi-scan" => {
                self.hub.clear_scan(id);
                Op::WifiScan
            }
            "update" => {
                update::start(&self.hub, &self.releases, id, body.get("number").int().ok_or_else(bad)?)?;
                return Ok(done);
            }
            "update-keep" => {
                update::keep(&self.hub, id)?;
                return Ok(done);
            }
            "wifi-clear" => Op::WifiClear,
            "identify" => Op::Identify,
            "controls" => return self.hub.controls(id),
            "apple" => return self.hub.apple(id, None),
            "apple-set" => return self.hub.apple(id, Some(body.get("control").int().ok_or_else(bad)?)),
            "control" => {
                let number = |name: &str| body.get(name).int::<u8>().ok_or_else(bad);
                let pulse: u16 = body.get("pulse").int().ok_or_else(bad)?;
                w.u8(number("id")?).u8(number("pin")?).u8((body.get("inverted") == &Json::Bool(true)) as u8);
                w.raw(&pulse.to_le_bytes()).bytes(body.get("name").str().ok_or_else(bad)?.trim().as_bytes());
                Op::Control
            }
            "control-remove" => {
                w.u8(body.get("id").int().ok_or_else(bad)?);
                Op::Control
            }
            "share" => {
                let (control, name) = (body.get("control").int().ok_or_else(bad)?, body.get("name").str());
                let key = self.hub.share(id, control, name.ok_or_else(bad)?.trim())?;
                return Ok(map! { "ok": true, "key": hex(&key) });
            }
            "unshare" => {
                w.raw(&body.get("id").str().and_then(unhex::<4>).ok_or_else(bad)?);
                Op::Share
            }
            "reboot" => Op::Reboot,
            "tunnel" => {
                let (domain, token) = (body.get("domain").str(), body.get("token").str());
                self.hub.tunnel(id, domain.ok_or_else(bad)?, token.ok_or_else(bad)?)?;
                return Ok(done);
            }
            "forget" => return Ok(map! { "ok": true, "erased": self.hub.forget(id)? }),
            _ => return Err("not_found".into()),
        };
        let len = w.finish().map_err(|_| bad())?;
        args.truncate(len);
        self.hub.request(id, op, args)?;
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn server() -> Server {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("watra-http-{}-{n}", std::process::id()));
        let hub = Hub::new(Store::open(&dir).unwrap()).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        Server {
            hub: Arc::new(hub),
            key: [7; 32],
            port: 1,
            firmware: PathBuf::new(),
            releases: PathBuf::new(),
            web: None,
        }
    }

    fn request(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Request { method: method.into(), path: path.into(), headers, body: b"{}".to_vec() }
    }

    #[test]
    fn refuses_foreign_hosts_origins_and_strangers() {
        let s = server();
        let status = |r: Request| s.check(&r).err().map(|e| e.status);
        let host = ("host", "localhost:1");
        let json = ("content-type", "application/json");
        assert_eq!(status(request("GET", "/", &[host])), None);
        assert_eq!(status(request("GET", "/", &[("host", "evil.example:1")])), Some("421 Misdirected Request"));
        assert_eq!(status(request("GET", "/", &[])), Some("421 Misdirected Request"));
        assert_eq!(status(request("GET", "/api/events", &[host])), Some("401 Unauthorized"));
        assert_eq!(status(request("POST", "/api/login", &[host, json])), Some("403 Forbidden"));
        let evil = ("origin", "http://evil.example");
        assert_eq!(status(request("POST", "/api/login", &[host, json, evil])), Some("403 Forbidden"));
        let ours = ("origin", "http://localhost:1");
        assert_eq!(status(request("POST", "/api/login", &[host, ours])), Some("403 Forbidden"));
        assert_eq!(status(request("POST", "/api/login", &[host, ours, json])), None);
        assert_eq!(status(request("POST", "/api/pair", &[host, ours, json])), Some("401 Unauthorized"));
        assert_eq!(status(request("DELETE", "/", &[host])), Some("405 Method Not Allowed"));
    }

    #[test]
    fn a_slow_request_ends_in_time() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        thread::spawn(move || {
            // One byte at a time, each long before any limit.
            for b in b"GET / HTTP/1.1\r\nHost: ".iter().chain([b'x'; 10_000].iter()) {
                thread::sleep(Duration::from_millis(20));
                if client.write_all(&[*b]).is_err() {
                    return;
                }
            }
        });
        let start = Instant::now();
        assert!(read_request(&stream, Duration::from_millis(300)).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn sessions_expire_and_cannot_be_forged() {
        let s = server();
        let with = |t: String| s.logged_in(&request("GET", "/api/events", &[("cookie", &format!("a=b; watra={t}"))]));
        let good = s.token(unix_ms() + 1000);
        assert!(with(good.clone()));
        assert!(!with(s.token(unix_ms() - 1)));
        let (_, mac) = good.split_once('.').unwrap();
        assert!(!with(format!("{}.{mac}", unix_ms() + 99_999)));
        assert!(!with(String::new()));
        assert!(s.login(&map! { "key": hex(&[7; 32]) }).status.starts_with("200"));
        assert!(s.login(&map! { "key": hex(&[8; 32]) }).status.starts_with("403"));
    }
}
