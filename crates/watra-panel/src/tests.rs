use crate::http::{Content, Response, parse};
use alloc::{string::String, vec::Vec};

/// What the device does with a request: the path it serves, the packet, or the status.
fn outcome(input: &str) -> Option<(String, usize, bool)> {
    let r = parse(input.as_bytes())?;
    let what = match r.content {
        Content::File(f) => Response::file(f).head(true).split("\r\n").nth(1).unwrap().into(),
        Content::Packet(p) => String::from_utf8(p.to_vec()).unwrap(),
        Content::Known => "known".into(),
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
    let head = Response::file(match parse(b"GET /app.js HTTP/1.1\r\n\r\n").unwrap().content {
        Content::File(f) => f,
        _ => panic!("the page has this file"),
    })
    .head(true);
    let version = head.lines().find_map(|l| l.strip_prefix("ETag: ")).unwrap();
    // Cloudflare marks a version as weak when it changes the packing.
    for known in [version.into(), ["W/", version].concat()] {
        assert_eq!(status(&["GET /app.js HTTP/1.1\r\nIf-None-Match: ", &known, "\r\n\r\n"].concat()), "known");
    }
    let other = "GET /app.js HTTP/1.1\r\nIf-None-Match: \"0\"\r\n\r\n";
    assert_eq!(status(other), "Content-Type: text/javascript; charset=utf-8");
    assert!(!Response::known().head(true).contains("Length") && head.contains("gzip"));
    assert!(Response::packet(Some([1].into())).head(true).contains("no-store"));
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
        let _ = parse(&input);
    }
}
