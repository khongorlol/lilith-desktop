//! Claude Code hook -> Lilith: forward a trimmed event to the pet.
//! Never block Claude: no output, always exit 0, give up within 1.5 s.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const MAX_STDIN: u64 = 8_000_000;

fn bail() -> ! { std::process::exit(0) }

/// The registered command carries the port; LILITH_PORT / 47824 keeps older registrations working.
fn port(arg: Option<String>) -> Option<u16> {
    let raw = arg.or_else(|| std::env::var("LILITH_PORT").ok()).unwrap_or_else(|| "47824".into());
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) { return None; }
    raw.parse::<u16>().ok().filter(|p| *p != 0)
}

fn send(port: u16, body: &[u8]) -> std::io::Result<()> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800))?;
    s.set_write_timeout(Some(Duration::from_millis(800)))?;
    s.set_read_timeout(Some(Duration::from_millis(800)))?;
    write!(s, "POST /event HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)?;
    let _ = s.read(&mut [0u8; 64]);   // wait for the 204 so the receiver isn't cut off mid-read
    Ok(())
}

fn main() {
    std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(1500)); bail() });
    let Some(port) = port(std::env::args().nth(1)) else { bail() };
    let mut raw = Vec::new();
    let mut stdin = std::io::stdin().take(MAX_STDIN + 1);
    if stdin.read_to_end(&mut raw).is_err() || raw.len() as u64 > MAX_STDIN { bail() }
    let Ok(evt) = serde_json::from_slice::<serde_json::Value>(&raw) else { bail() };
    let body = serde_json::to_vec(&lilith_core::slim::slim(&evt)).unwrap_or_default();
    let _ = send(port, &body);
    bail()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ports() {
        assert_eq!(port(Some("47824".into())), Some(47824));
        assert_eq!(port(Some("0".into())), None);
        assert_eq!(port(Some("70000".into())), None);
        assert_eq!(port(Some("12a".into())), None);
        assert_eq!(port(Some("-1".into())), None);
    }
}
