//! The Claude Code hook receiver (main.js startHookServer): POST /event on 127.0.0.1, 204 at once,
//! body capped at 1 MB, slimmed again on arrival, handed to the app over a channel. std only.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 47824;
const MAX_BODY: usize = 1_000_000;

/// LILITH_PORT, else 47824 (same rule as 1.0.x: invalid -> default).
pub fn port_from_env() -> u16 {
    std::env::var("LILITH_PORT").ok().and_then(|p| p.parse().ok()).filter(|p| *p != 0).unwrap_or(DEFAULT_PORT)
}

/// Binds 127.0.0.1:port and serves on a background thread. Err = another app owns the port:
/// no Claude reactions, everything else works (the caller shows the hook.busy notice).
pub fn start(port: u16, tx: Sender<serde_json::Value>) -> std::io::Result<std::net::SocketAddr> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let addr = listener.local_addr()?;
    std::thread::Builder::new().name("hook-receiver".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            // one short-lived thread per hook call; hooks are a few per second at most
            let _ = std::thread::Builder::new().name("hook-conn".into()).spawn(move || { let _ = handle(stream, &tx); });
        }
    })?;
    Ok(addr)
}

fn handle(mut stream: TcpStream, tx: &Sender<serde_json::Value>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut r = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, url) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path_ok = url == "/event" || url.starts_with("/event?");
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" { break; }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") { len = v.trim().parse().unwrap_or(usize::MAX); }
        }
    }
    if method != "POST" || !path_ok {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    if len > MAX_BODY {
        return stream.write_all(b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) {
        let _ = tx.send(crate::slim::slim(&v));   // validate and trim again at the receiver
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn post(addr: std::net::SocketAddr, path: &str, body: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(s, "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn receives_and_slims() {
        let (tx, rx) = channel();
        let addr = start(0, tx).unwrap();
        let reply = post(addr, "/event", r#"{"hook_event_name":"Stop","transcript_path":"/secret","last_assistant_message":"hi"}"#);
        assert!(reply.starts_with("HTTP/1.1 204"), "{reply}");
        let evt = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(evt, serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": "hi" }));
        assert!(post(addr, "/other", "{}").starts_with("HTTP/1.1 404"));
        assert!(post(addr, "/event?x=1", "not json").starts_with("HTTP/1.1 204"));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "bad JSON dropped");
    }
}
