//! Spotify over Windows' media session (spotify.ps1, natively): now playing + transport controls, no login.
//! Only Spotify's own session counts: other apps playing sound never show up here.
use std::sync::{Arc, Mutex};
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

pub use crate::pet::Song;

/// Latest state; None while Spotify has no media session.
pub type Now = Arc<Mutex<Option<Song>>>;

fn spotify(m: &Manager) -> Option<Session> {
    m.GetSessions().ok()?.into_iter().find(|s| s.SourceAppUserModelId().is_ok_and(|id| id.to_string().to_lowercase().contains("spotify")))
}

fn song(s: &Session) -> Option<Song> {
    let p = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let playing = s.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? == Status::Playing;
    Some(Song { playing, title: p.Title().map(|t| t.to_string()).unwrap_or_default(), artist: p.Artist().map(|t| t.to_string()).unwrap_or_default() })
}

/// Watches every 1.5 s on its own thread (spotify.ps1 watch).
pub fn watch() -> Now {
    let now: Now = Arc::new(Mutex::new(None));
    let out = now.clone();
    std::thread::spawn(move || {
        let Ok(m) = Manager::RequestAsync().and_then(|op| op.get()) else { crate::log_line("music: no media session manager"); return };
        loop {
            let s = spotify(&m).and_then(|s| song(&s));
            *out.lock().unwrap() = s;
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
    });
    now
}

/// toggle | next | prev, then the song it lands on (main.js music); None without a Spotify session.
pub fn control(action: &str) -> Option<Song> {
    let m = Manager::RequestAsync().ok()?.get().ok()?;
    let s = spotify(&m)?;
    let _ = match action { "toggle" => s.TryTogglePlayPauseAsync(), "next" => s.TrySkipNextAsync(), "prev" => s.TrySkipPreviousAsync(), _ => return song(&s) }.ok()?.get();
    if action != "toggle" { std::thread::sleep(std::time::Duration::from_millis(600)); }   // Spotify updates its info a moment after skipping
    song(&s)
}
