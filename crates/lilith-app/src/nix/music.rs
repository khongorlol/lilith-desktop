//! Spotify on Linux (MPRIS over dbus-send) and macOS (AppleScript): now playing + transport controls, no login.
//! Only Spotify counts, as on Windows. Mounted as crate::music.
use std::sync::{Arc, Mutex};

pub use crate::pet::Song;

/// Latest state; None while Spotify isn't running.
pub type Now = Arc<Mutex<Option<Song>>>;

#[cfg(target_os = "linux")]
fn dbus(args: &[&str]) -> Option<String> {
    let o = std::process::Command::new("dbus-send").args(["--session", "--print-reply", "--reply-timeout=1000", "--dest=org.mpris.MediaPlayer2.spotify", "/org/mpris/MediaPlayer2"]).args(args)
        .stderr(std::process::Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The first quoted string after `key` in dbus-send's reply.
#[cfg(any(target_os = "linux", test))]
fn after(reply: &str, key: &str) -> String {
    let Some(i) = reply.find(key) else { return String::new() };
    let rest = &reply[i + key.len()..];
    rest.find("string \"").map(|j| { let s = &rest[j + 8..]; s[..s.find("\"\n").or_else(|| s.rfind('"')).unwrap_or(s.len())].to_owned() }).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn now() -> Option<Song> {
    let get = |p: &str| dbus(&["org.freedesktop.DBus.Properties.Get", "string:org.mpris.MediaPlayer2.Player", &format!("string:{p}")]);
    let status = get("PlaybackStatus")?;
    let meta = get("Metadata").unwrap_or_default();
    Some(Song { playing: status.contains("\"Playing\""), title: after(&meta, "\"xesam:title\""), artist: after(&meta, "\"xesam:artist\"") })
}

#[cfg(target_os = "linux")]
fn send(action: &str) -> Option<()> {
    let m = match action { "play" => "Play", "toggle" => "PlayPause", "next" => "Next", "prev" => "Previous", _ => return Some(()) };
    dbus(&[&format!("org.mpris.MediaPlayer2.Player.{m}")]).map(|_| ())
}

#[cfg(target_os = "macos")]
fn osa(script: &str) -> Option<String> {
    let o = std::process::Command::new("osascript").args(["-e", script]).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

#[cfg(target_os = "macos")]
fn now() -> Option<Song> {
    // never starts Spotify: only asks while it runs
    let r = osa("if application \"Spotify\" is running then tell application \"Spotify\" to return (player state as string) & \"\n\" & name of current track & \"\n\" & artist of current track")?;
    let mut l = r.lines();
    let state = l.next().filter(|s| !s.is_empty())?;
    Some(Song { playing: state == "playing", title: l.next().unwrap_or("").to_owned(), artist: l.next().unwrap_or("").to_owned() })
}

#[cfg(target_os = "macos")]
fn send(action: &str) -> Option<()> {
    let c = match action { "play" => "play", "toggle" => "playpause", "next" => "next track", "prev" => "previous track", _ => return Some(()) };
    osa(&format!("if application \"Spotify\" is running then tell application \"Spotify\" to {c}")).map(|_| ())
}

/// Watches every 1.5 s on its own thread.
pub fn watch() -> Now {
    let now_: Now = Arc::new(Mutex::new(None));
    let out = now_.clone();
    std::thread::spawn(move || loop {
        let s = now();
        *out.lock().unwrap() = s;
        std::thread::sleep(std::time::Duration::from_millis(1500));
    });
    now_
}

/// toggle | next | prev, then the song it lands on; None while Spotify isn't running.
pub fn control(action: &str) -> Option<Song> {
    send(action)?;
    if action != "toggle" && action != "play" { std::thread::sleep(std::time::Duration::from_millis(600)); }   // Spotify updates its info a moment after skipping
    else { std::thread::sleep(std::time::Duration::from_millis(150)); }
    now()
}

#[cfg(test)]
mod tests {
    #[test]
    fn mpris_reply_parsing() {
        let meta = "method return\n   variant       array [\n         dict entry(\n            string \"xesam:title\"\n            variant                string \"Moonlight \\\"x\\\"\"\n         )\n         dict entry(\n            string \"xesam:artist\"\n            variant                array [\n                  string \"Someone\"\n               ]\n         )\n";
        assert_eq!(super::after(meta, "\"xesam:title\""), "Moonlight \\\"x\\\"");
        assert_eq!(super::after(meta, "\"xesam:artist\""), "Someone");
        assert_eq!(super::after(meta, "\"xesam:album\""), "");
    }
}
