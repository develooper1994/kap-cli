//! `UreqTransport` against a throwaway HTTP server on 127.0.0.1 (no outside traffic).

use kapetl_net::{HttpRequest, Transport, UreqTransport};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// One parsed request: request line, lower-cased headers, body.
struct Seen {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':').unwrap();
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
    }
    let len = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .map_or(0, |(_, v)| v.parse().unwrap());
    let mut body = vec![0; len];
    reader.read_exact(&mut body).unwrap();
    Seen {
        line: line.trim_end().to_owned(),
        headers,
        body,
    }
}

/// Serve the given raw responses to consecutive connections; report each request seen.
fn serve(responses: Vec<String>) -> (String, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for response in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let seen = read_request(&mut stream);
            tx.send(seen).unwrap();
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });
    (base, rx)
}

fn request(url: String, body: Option<&str>) -> HttpRequest {
    HttpRequest {
        url,
        body: body.map(|b| b.as_bytes().to_vec()),
        accept: "application/json".into(),
        accept_language: "tr".into(),
        user_agent: "kapetl-test".into(),
    }
}

fn read_all(mut r: impl Read) -> String {
    let mut s = String::new();
    r.read_to_string(&mut s).unwrap();
    s
}

#[test]
fn get_post_errors_and_cookies() {
    let (base, seen) = serve(vec![
        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\n\
         Set-Cookie: sid=abc; Path=/\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]"
            .into(),
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 4\r\n\
         Connection: close\r\n\r\nslow"
            .into(),
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\
         Connection: close\r\n\r\nok"
            .into(),
    ]);
    let t = UreqTransport::new(Duration::from_secs(10));

    let r = t.send(&request(format!("{base}/api/a"), None)).unwrap();
    assert_eq!(
        (r.status, r.content_type.as_str()),
        (200, "application/json")
    );
    assert_eq!(read_all(r.body), "[]");
    let s = seen.recv().unwrap();
    assert_eq!(s.line, "GET /api/a HTTP/1.1");
    assert_eq!(s.header("accept"), Some("application/json"));
    assert_eq!(s.header("accept-language"), Some("tr"));
    assert_eq!(s.header("user-agent"), Some("kapetl-test"));

    // statuses >= 400 come back as responses, with Retry-After and a text/plain default
    let r = t
        .send(&request(format!("{base}/api/b"), Some("{\"x\":1}")))
        .unwrap();
    assert_eq!(r.status, 429);
    assert_eq!(r.retry_after.as_deref(), Some("7"));
    assert_eq!(r.content_type, "text/plain");
    assert_eq!(read_all(r.body), "slow");
    let s = seen.recv().unwrap();
    assert_eq!(s.line, "POST /api/b HTTP/1.1");
    assert_eq!(s.header("content-type"), Some("application/json"));
    assert_eq!(s.body, b"{\"x\":1}");
    // the cookie from the first response is sent back
    assert_eq!(s.header("cookie"), Some("sid=abc"));

    let r = t.send(&request(format!("{base}/c"), None)).unwrap();
    assert_eq!((r.status, r.content_type.as_str()), (200, "text/html"));
    assert_eq!(read_all(r.body), "ok");
}

#[test]
fn unreachable_host_is_a_transport_error() {
    // bind and drop to get a port nothing listens on
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let t = UreqTransport::new(Duration::from_secs(5));
    assert!(t
        .send(&request(format!("http://127.0.0.1:{port}/"), None))
        .is_err());
}
