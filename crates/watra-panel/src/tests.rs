use crate::http::{Content, Keep, Response, parse, route};
use alloc::{string::String, vec::Vec};

/// What the device does with a request: the path it serves, the packet, or the status.
fn outcome(input: &str) -> Option<(String, usize, bool)> {
    let r = parse(input.as_bytes(), false)?;
    let what = match r.content {
        Content::File(f, k) => Response::file(f, k).head(true).split("\r\n").nth(1).unwrap().into(),
        Content::Packet(p) => String::from_utf8(p.to_vec()).unwrap(),
        Content::Known(..) => "known".into(),
        Content::Elsewhere => "elsewhere".into(),
        Content::Refused(s) => s.into(),
    };
    Some((what, r.len, r.keep))
}
fn status(input: &str) -> String {
    outcome(input).unwrap().0
}

#[test]
fn reads_requests_also_in_pieces() {
    let get = "GET /?x=1 HTTP/1.1\r\nHost: a\r\n\r\n";
    assert_eq!(outcome(get), Some(("Content-Type: text/html; charset=utf-8".into(), get.len(), true)));
    let post = "POST /packet HTTP/1.1\r\ncontent-LENGTH: 5\r\nConnection: Close\r\n\r\nhello";
    let two = [post, get].concat();
    assert_eq!(outcome(&two), Some(("hello".into(), post.len(), false)));
    for n in 0..post.len() {
        assert_eq!(outcome(&post[..n]), None, "{n}");
    }
}

#[test]
fn a_browser_keeps_the_page_until_it_changes() {
    let head = match parse(b"GET /app.js HTTP/1.1\r\n\r\n", false).unwrap().content {
        Content::File(f, keep) => Response::file(f, keep),
        _ => panic!("the page has this file"),
    }
    .head(true);
    assert!(head.contains("no-cache"));
    let version = head.lines().find_map(|l| l.strip_prefix("ETag: ")).unwrap();
    // Cloudflare marks a version as weak when it changes the packing.
    for known in [version.into(), ["W/", version].concat()] {
        assert_eq!(status(&["GET /app.js HTTP/1.1\r\nIf-None-Match: ", &known, "\r\n\r\n"].concat()), "known");
    }
    let other = "GET /app.js HTTP/1.1\r\nIf-None-Match: \"0\"\r\n\r\n";
    assert_eq!(status(other), "Content-Type: text/javascript; charset=utf-8");
    let Content::Known(f, Keep::Ask) = route("GET", "/", version, &[]) else { panic!("the browser has it already") };
    assert!(!Response::known(f, Keep::Ask).head(true).contains("Length") && head.contains("gzip"));
    assert!(Response::packet(Some([1].into())).head(true).contains("no-store"));
}

#[test]
fn versions_never_mix() {
    let page = |path: &str| match route("GET", path, "", &[]) {
        Content::File(f, keep) => Response::file(f, keep).head(true),
        _ => String::from("refused"),
    };
    let html = page("/");
    let version = html.lines().find_map(|l| l.strip_prefix("ETag: ")).unwrap().trim_matches('"');
    let language = page(&["/language.js?v=", version].concat());
    assert!(language.contains("immutable") && language.contains("Type: text/javascript"));
    let now = page(&["/app.js?v=", version].concat());
    assert!(now.contains("immutable") && now.contains("public"));
    // Also when the browser asks again, or the copy would be worth less afterwards.
    let etag = ["\"", version, "\""].concat();
    let again = route("GET", &["/app.js?v=", version].concat(), &etag, &[]);
    let Content::Known(f, Keep::Forever) = again else { panic!("the browser has it already") };
    let head = Response::known(f, Keep::Forever).head(true);
    assert!(head.contains("immutable") && head.contains("Type: text/javascript"), "{head}");
    assert_eq!(page("/app.js?v=0123456789abcdef"), "refused");
    assert_eq!(page("/app.js?v="), "refused");
    for path in ["/", "/przycisk", "/offline.js", "/przycisk?from=home"] {
        assert!(page(path).contains("private, no-cache"), "{path}");
    }
}

#[test]
fn leads_phones_on_its_own_network_to_the_page() {
    let elsewhere = |host: &str, path: &str| {
        let request = ["GET ", path, " HTTP/1.1\r\nHost: ", host, "\r\n\r\n"].concat();
        matches!(parse(request.as_bytes(), true).unwrap().content, Content::Elsewhere)
    };
    assert!(elsewhere("captive.apple.com", "/hotspot-detect.html"));
    assert!(elsewhere("connectivitycheck.gstatic.com", "/generate_204"));
    assert!(elsewhere("example.com", "/"));
    assert!(!elsewhere("192.168.4.1", "/") && !elsewhere("watra-01020304.local", "/app.js"));
    let head = Response::elsewhere().head(true);
    assert!(head.starts_with("HTTP/1.1 302 Found\r\n") && head.contains("\r\nLocation: http://192.168.4.1/\r\n"));
}

#[test]
fn packets_come_only_from_the_own_page() {
    let post = |heads: &str| status(&["POST /packet HTTP/1.1\r\nContent-Length: 2\r\n", heads, "\r\nhi"].concat());
    for (host, origin) in [
        ("192.168.1.7", "http://192.168.1.7"),
        ("127.0.0.1:8480", "http://127.0.0.1:8480"),
        ("watra-01020304.local", "http://watra-01020304.local"),
        ("Watra.fritz.box", "http://Watra.fritz.box"),
        ("watra", "http://watra"),
    ] {
        assert_eq!(post(&["Host: ", host, "\r\nOrigin: ", origin, "\r\n"].concat()), "hi", "{host}");
    }
    assert_eq!(post(""), "hi", "a program, not a browser");
    for (host, origin) in [
        ("192.168.1.7", "http://evil.example"),
        ("192.168.1.7", "https://192.168.1.7"),
        ("192.168.1.7", "http://192.168.1.8"),
        ("192.168.1.7", "null"),
        ("192.168.1.7", ""),
        // A name of somebody else that leads here now.
        ("evil.example", "http://evil.example"),
        ("evil.example:80", "http://evil.example:80"),
        ("192.168.1.7.evil.example", "http://192.168.1.7.evil.example"),
        ("evillocal.com", "http://evillocal.com"),
    ] {
        assert_eq!(
            post(&["Host: ", host, "\r\nOrigin: ", origin, "\r\n"].concat()),
            "403 Forbidden",
            "{host} {origin}"
        );
    }
    assert_eq!(post("Host: evil.example\r\n"), "403 Forbidden");
    assert_eq!(post("Origin: http://evil.example\r\n"), "403 Forbidden");
}

#[test]
fn refuses_what_it_does_not_understand() {
    assert_eq!(status("GET /../key HTTP/1.1\r\n\r\n"), "404 Not Found");
    assert_eq!(status("GET /packet HTTP/1.1\r\n\r\n"), "404 Not Found");
    assert_eq!(status("PUT / HTTP/1.1\r\n\r\n"), "405 Method Not Allowed");
    assert_eq!(status("POST /packet HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), "411 Length Required");
    assert_eq!(status("POST /packet HTTP/1.1\r\nContent-Length: 5000\r\n\r\n"), "413 Content Too Large");
    for bad in ["1\r\nContent-Length: 2", "-1", "+1", "", "99999999999999999999"] {
        let request = ["POST /packet HTTP/1.1\r\nContent-Length: ", bad, "\r\n\r\nxx"].concat();
        assert_eq!(status(&request), "400 Bad Request", "{bad}");
    }
    for bad in ["\r\n\r\n", "GET /\r\n\r\n", "GET / HTTP/1.1\r\nnonsense\r\n\r\n", "\u{0}\r\n\r\n"] {
        assert_eq!(status(bad), "400 Bad Request");
    }
    let max = ["POST /packet HTTP/1.1\r\nContent-Length: ", "18446744073709551615", "\r\n\r\n"].concat();
    assert!(["400 Bad Request", "413 Content Too Large"].contains(&status(&max).as_str()));
}

#[test]
fn garbage_never_panics() {
    let mut random = 1u32;
    let alphabet = b"GET POST/packet HTTP/1.1:\r\n\r\ncontent-length09\xff\x00";
    for _ in 0..50_000 {
        let mut next = || {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (random >> 16) as usize
        };
        let len = next() % 60;
        let input: Vec<u8> = (0..len).map(|_| alphabet[next() % alphabet.len()]).collect();
        let _ = parse(&input, random & 1 == 0);
    }
}

#[test]
fn local_batches_consume_one_sealed_frame_at_a_time() {
    let frame = [watra_proto::packet::DATA; 1072];
    let head = b"POST /packets HTTP/1.1\r\nHost: watra\r\nOrigin: http://watra\r\nContent-Length: 17152\r\n\r\n";
    let first = [&head[..], &frame].concat();
    assert!(parse(&first[..first.len() - 1], false).is_none());
    let request = parse(&first, false).unwrap();
    assert_eq!(request.len, first.len());
    assert!(matches!(request.content, Content::Packet(p) if p == frame));
    let mut next = request.next;
    for _ in 1..16 {
        let batch = next.unwrap();
        assert!(batch.read(&frame[..1000]).is_none());
        let data = [&frame[..], b"GET / HTTP/1.1\r\n\r\n"].concat();
        let r = batch.read(&data).unwrap();
        assert!(matches!(r.content, Content::Packet(p) if p == frame));
        assert!(r.keep && r.len == frame.len());
        next = r.next;
    }
    assert!(next.is_none());
    let invalid = request.next.unwrap().read(&[0; 1072]).unwrap();
    assert!(matches!(invalid.content, Content::Refused(_)) && !invalid.keep);
    assert!(matches!(parse(&first, true).unwrap().content, Content::Refused(_)));
    assert_eq!(
        status("POST /packets HTTP/1.1\r\nHost: watra\r\nOrigin: http://other\r\nContent-Length: 2144\r\n\r\n"),
        "403 Forbidden"
    );
    for length in [0, 1072, 2143, 17153, 18224] {
        let request = alloc::format!("POST /packets HTTP/1.1\r\nContent-Length: {length}\r\n\r\n");
        assert_eq!(status(&request), "400 Bad Request");
    }
}

#[test]
fn serves_installable_pages_and_their_recovery_script() {
    for path in ["/panel.webmanifest", "/button.webmanifest"] {
        let Content::File(f, keep) = route("GET", path, "", &[]) else { panic!("missing manifest") };
        let head = Response::file(f, keep).head(true);
        assert!(head.contains("Content-Type: application/manifest+json"));
    }
    for path in ["/", "/przycisk"] {
        let Content::File(f, keep) = route("GET", path, "", &[]) else { panic!("missing page") };
        let head = Response::file(f, keep).head(true);
        assert!(head.contains("manifest-src 'self'") && head.contains("worker-src 'self'"));
    }
    for path in ["/recovery.js", "/icon192.png", "/icon512.png"] {
        assert!(matches!(route("GET", path, "", &[]), Content::File(..)));
    }
}
