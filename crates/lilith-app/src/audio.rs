//! Her voice clips and sound effects (the game's WAVs from the rip). One clip at a time, like life.js playClip:
//! a new line replaces the last; an animation's sound effect never cuts a spoken line off.
// shortcut: PlaySound has no 12 ms fade-in/out (life.js Web Audio graph); upgrade to XAudio2 if clips pop on some outputs.
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Audio { speech_until: Option<Instant>, pub enabled: bool }

/// Length of a PCM WAV from its header (data bytes / byte rate).
pub fn wav_secs(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" { return None; }
    let (mut i, mut rate) = (12usize, 0u32);
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let n = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
        if id == b"fmt " && i + 20 <= bytes.len() { rate = u32::from_le_bytes(bytes[i + 16..i + 20].try_into().ok()?); }
        if id == b"data" { return (rate > 0).then(|| n as f64 / rate as f64); }
        i += 8 + n + (n & 1);
    }
    None
}

impl Audio {
    pub fn new() -> Audio { Audio { speech_until: None, enabled: true } }

    pub fn speaking(&self) -> bool { self.speech_until.is_some_and(|t| Instant::now() < t) }

    /// Play a clip. speech: a spoken line (a sound effect never interrupts one). Returns its length in seconds.
    pub fn play(&mut self, path: &Path, speech: bool) -> Option<f64> {
        if !self.enabled || (!speech && self.speaking()) { return None; }
        let bytes = std::fs::read(path).ok()?;
        let secs = wav_secs(&bytes).unwrap_or(0.0);
        if !play_file(path) { return None; }
        self.speech_until = speech.then(|| Instant::now() + Duration::from_secs_f64(secs));
        Some(secs)
    }

    pub fn stop(&mut self) { self.speech_until = None; stop_all(); }
}

#[cfg(windows)]
fn play_file(path: &Path) -> bool {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let w: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe { PlaySoundW(windows::core::PCWSTR(w.as_ptr()), None, SND_ASYNC | SND_FILENAME | SND_NODEFAULT).as_bool() }
}
#[cfg(windows)]
fn stop_all() { unsafe { let _ = windows::Win32::Media::Audio::PlaySoundW(None, None, windows::Win32::Media::Audio::SND_ASYNC); } }
#[cfg(not(windows))]
fn play_file(_: &Path) -> bool { true }
#[cfg(not(windows))]
fn stop_all() {}

#[cfg(test)]
mod tests {
    #[test]
    fn wav_length_from_header() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data".to_vec();
        w.extend((32000u32).to_le_bytes());   // 32000 bytes at 32000 B/s
        assert_eq!(super::wav_secs(&w), Some(1.0));
        assert_eq!(super::wav_secs(b"nope"), None);
    }
}
