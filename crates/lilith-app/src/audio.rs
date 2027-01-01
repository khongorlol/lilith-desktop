//! Her voice clips and sound effects (the game's WAVs from the rip). One clip at a time, like life.js playClip:
//! a new line replaces the last; an animation's sound effect never cuts a spoken line off.
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Audio { speech_until: Option<Instant>, pub enabled: bool, pub volume: f32, buf: Option<Vec<u8>> }   // buf: the scaled clip PlaySound reads while it plays

/// Length of a PCM WAV from its header (data bytes / byte rate).
pub fn wav_secs(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" { return None; }
    let (mut i, mut rate) = (12usize, 0u32);
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let n = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
        if id == b"fmt " && i + 20 <= bytes.len() { rate = u32::from_le_bytes(bytes[i + 16..i + 20].try_into().ok()?); }
        if id == b"data" { return (rate > 0).then_some(n as f64 / rate as f64); }
        i += 8 + n + (n & 1);
    }
    None
}

/// A copy of a 16-bit PCM WAV (every clip in the game's rip) scaled by vol (0..1), with life.js's 12 ms fade in and
/// out so a clip never starts or stops with a click. None for any other format (played as it is).
pub fn scale_pcm16(bytes: &[u8], vol: f32) -> Option<Vec<u8>> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" { return None; }
    let (mut i, mut pcm16, mut ch, mut rate) = (12usize, false, 1usize, 0u32);
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let n = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
        if id == b"fmt " && i + 24 <= bytes.len() {
            pcm16 = bytes[i + 8..i + 10] == [1, 0] && bytes[i + 22..i + 24] == [16, 0];
            ch = u16::from_le_bytes([bytes[i + 10], bytes[i + 11]]).max(1) as usize;
            rate = u32::from_le_bytes(bytes[i + 12..i + 16].try_into().ok()?);
        }
        if id == b"data" {
            if !pcm16 { return None; }
            let mut out = bytes.to_vec();
            let end = (i + 8 + n).min(out.len());
            let frames = (end - i - 8) / (2 * ch);
            let ramp = ((rate as usize * 12 / 1000).max(1)).min(frames / 2).max(1);
            for (k, c) in out[i + 8..end].as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let f = k / ch;
                let g = vol * ((f.min(frames.saturating_sub(1 + f)) as f32 + 0.5) / ramp as f32).min(1.0);
                let v = (i16::from_le_bytes([c[0], c[1]]) as f32 * g).round().clamp(-32768.0, 32767.0) as i16;
                c.copy_from_slice(&v.to_le_bytes());
            }
            return Some(out);
        }
        i += 8 + n + (n & 1);
    }
    None
}

impl Audio {
    pub fn new() -> Audio { Audio { speech_until: None, enabled: true, volume: 1.0, buf: None } }

    pub fn speaking(&self) -> bool { self.speech_until.is_some_and(|t| Instant::now() < t) }

    /// Play a clip. speech: a spoken line (a sound effect never interrupts one). Returns its length in seconds.
    pub fn play(&mut self, path: &Path, speech: bool) -> Option<f64> {
        if !self.enabled || (!speech && self.speaking()) { return None; }
        let bytes = std::fs::read(path).ok()?;
        let secs = wav_secs(&bytes).unwrap_or(0.0);
        let vol = self.volume.clamp(0.0, 1.0);
        if vol <= 0.0 { stop_all(); }   // muted: no sound, but her mouth and timing still follow the line
        else if let Some(b) = scale_pcm16(&bytes, vol) {
            if !play_mem(&b) { return None; }
            self.buf = Some(b);   // the previous buffer is freed only after PlaySound moved to this one
        } else if !play_file(path) { return None; }   // not 16-bit PCM (none in the game's rip): as it is
        self.speech_until = speech.then(|| Instant::now() + Duration::from_secs_f64(secs));
        Some(secs)
    }
}

#[cfg(windows)]
fn play_file(path: &Path) -> bool {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let w: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe { PlaySoundW(windows::core::PCWSTR(w.as_ptr()), None, SND_ASYNC | SND_FILENAME | SND_NODEFAULT).as_bool() }
}
#[cfg(windows)]
fn play_mem(b: &[u8]) -> bool {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    unsafe { PlaySoundW(windows::core::PCWSTR(b.as_ptr().cast()), None, SND_ASYNC | SND_MEMORY | SND_NODEFAULT).as_bool() }
}
#[cfg(windows)]
fn stop_all() { unsafe { let _ = windows::Win32::Media::Audio::PlaySoundW(None, None, windows::Win32::Media::Audio::SND_ASYNC); } }

// Linux / macOS: the system's own player (afplay; pw-play, paplay or aplay), one at a time like PlaySound.
#[cfg(not(windows))]
static PLAYER: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);
#[cfg(not(windows))]
fn stop_all() { if let Some(mut c) = PLAYER.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); } }
#[cfg(not(windows))]
fn play_file(path: &Path) -> bool {
    use std::process::{Command, Stdio};
    stop_all();
    let players: &[&str] = if cfg!(target_os = "macos") { &["afplay"] } else { &["pw-play", "paplay", "aplay"] };
    for p in players {
        let mut c = Command::new(p);
        if *p == "aplay" { c.arg("-q"); }
        if let Ok(child) = c.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() { *PLAYER.lock().unwrap() = Some(child); return true; }
    }
    false
}
#[cfg(not(windows))]
fn play_mem(b: &[u8]) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    static N: AtomicU32 = AtomicU32::new(0);   // two files in turn: the one playing is never rewritten under its player
    let f = crate::nix::data_dir().join(format!("clip{}.wav", N.fetch_add(1, SeqCst) % 2));
    std::fs::write(&f, b).is_ok() && play_file(&f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn wav_length_from_header() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data".to_vec();
        w.extend((32000u32).to_le_bytes());   // 32000 bytes at 32000 B/s
        assert_eq!(super::wav_secs(&w), Some(1.0));
        assert_eq!(super::wav_secs(b"nope"), None);
        let mut p = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x04\0\0\0".to_vec();
        p.extend(1000i16.to_le_bytes()); p.extend((-2000i16).to_le_bytes());
        let q = super::scale_pcm16(&p, 0.5).unwrap();   // 2 frames at 16 kHz: both inside the fade (half of 0.5 each)
        assert_eq!(&q[q.len() - 4..], [250i16.to_le_bytes(), (-500i16).to_le_bytes()].concat());
        // 1 s of full-scale samples: 12 ms ramps at both ends, full gain in the middle
        let mut long = p[..44].to_vec();
        long[40..44].copy_from_slice(&32000u32.to_le_bytes());
        for _ in 0..16000 { long.extend(10000i16.to_le_bytes()); }
        let q = super::scale_pcm16(&long, 1.0).unwrap();
        let at = |f: usize| i16::from_le_bytes([q[44 + 2 * f], q[45 + 2 * f]]);
        assert!(at(0) < 100 && at(15999) < 100, "ends faded");
        assert_eq!(at(8000), 10000);
        assert!(at(100) < at(190) && at(192) == 10000, "ramp is 192 frames (12 ms at 16 kHz)");
        assert_eq!(super::scale_pcm16(b"nope", 0.5), None);
    }
}
