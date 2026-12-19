//! Runs the real hook binary against the real receiver.
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn hook_exe_delivers_slimmed_event() {
    let (tx, rx) = std::sync::mpsc::channel();
    let addr = lilith_core::receiver::start(0, tx).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lilith-hook")).arg(addr.port().to_string())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(br#"{"hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"C:/a.rs","old_string":"secret"}}"#).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "exit 0, no output");
    let evt = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(evt["tool_input"], serde_json::json!({ "file_path": "C:/a.rs" }));
}

#[test]
fn nothing_listening_still_exits_0_fast() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();   // bound then dropped: closed
    let t = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lilith-hook")).arg(port.to_string()).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{}").unwrap();
    assert!(child.wait().unwrap().success());
    assert!(t.elapsed() < Duration::from_millis(1700));
}

#[test]
fn stdin_never_closed_still_exits_within_watchdog() {
    let t = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lilith-hook")).arg("47824").stdin(Stdio::piped()).spawn().unwrap();
    let _keep_open = child.stdin.take();
    assert!(child.wait().unwrap().success());
    assert!(t.elapsed() < Duration::from_millis(2500));
}
