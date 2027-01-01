//! Pure, platform-independent Lilith logic ported 1:1 from the Electron main process (1.0.3).
//! Every module keeps the JS self-checks as Rust tests.

pub mod apps;
pub mod claude_hooks;
pub mod day;
pub mod firstrun;
pub mod profile;
pub mod prompts;
pub mod receiver;
pub mod settings;
pub mod slim;
pub mod stability;

/// JavaScript `Math.round`: halves round toward +infinity (Rust's `round` goes away from zero).
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Truncate to `n` UTF-16 code units like JS `s.slice(0, n)`, so limits match what 1.0.3 sent.
/// Never splits a surrogate pair (JS can; that half-character would be invalid UTF-8 here).
pub fn js_slice_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Atomic JSON write: `<file>.tmp` then rename, as settings.js / claude.js do.
pub fn write_json_atomic(file: &std::path::Path, v: &serde_json::Value) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(v).expect("Value always serializes"))?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("lilith-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_and_slicing() {
        assert_eq!([js_round(2.5), js_round(-2.5), js_round(-2.6)], [3.0, -2.0, -3.0]);
        assert_eq!(js_slice_utf16("abc", 2), "ab");
        assert_eq!(js_slice_utf16("a😀b", 2), "a");
        assert_eq!(js_slice_utf16("a😀b", 3), "a😀");
        assert_eq!(utf16_len("a😀"), 3);
    }
}
