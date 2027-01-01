//! stability.js: capped log with once-per-key suppression, restart budget, startup steps, log tail.
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Logger<C: Fn() -> i64> {
    file: PathBuf,
    max: u64,
    quiet: i64,
    now: C,
    size: u64,
    seen: HashMap<String, (i64, u64)>,   // key -> (at, skipped)
    order: VecDeque<String>,
}

fn old(file: &Path) -> PathBuf {
    let mut p = file.as_os_str().to_owned();
    p.push(".old");
    p.into()
}

impl<C: Fn() -> i64> Logger<C> {
    /// now: ms since the epoch. 1.0.3 defaults: max 1 MiB, quiet 60 s.
    pub fn new(file: impl Into<PathBuf>, max: u64, quiet: i64, now: C) -> Self {
        let file = file.into();
        let size = std::fs::metadata(&file).map_or(0, |m| m.len());
        Logger { file, max, quiet, now, size, seen: HashMap::new(), order: VecDeque::new() }
    }

    fn write(&mut self, line: &str) {
        let n = line.len() as u64;
        if self.size + n > self.max {
            let _ = std::fs::rename(&self.file, old(&self.file));   // replaces the previous .old
            self.size = 0;
        }
        // a log that can't be written must never take her down
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            if f.write_all(line.as_bytes()).is_ok() { self.size += n; }
        }
    }

    pub fn log(&mut self, msg: &str) {
        let ts = chrono::DateTime::from_timestamp_millis((self.now)()).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.write(&format!("[{ts}] {msg}\n"));
    }

    /// A repeating message once per `quiet` ms, with how many repeats it skipped.
    pub fn once(&mut self, key: &str, msg: &str) -> bool {
        let t = (self.now)();
        let mut msg = msg.to_owned();
        if let Some(s) = self.seen.get_mut(key) {
            if t - s.0 < self.quiet { s.1 += 1; return false; }
            if s.1 > 0 { msg.push_str(&format!(" (repeated {}x in the last {} s)", s.1, crate::js_round((t - s.0) as f64 / 1000.0))); }
        }
        self.order.retain(|k| k != key);
        self.seen.insert(key.to_owned(), (t, 0));
        self.order.push_back(key.to_owned());
        if self.seen.len() > 500 {
            if let Some(k) = self.order.pop_front() { self.seen.remove(&k); }
        }
        self.log(&msg);
        true
    }
}

/// At most `limit` restarts per `window_ms`: past that, stop and show an error instead of looping.
pub struct Budget<C: Fn() -> i64> { limit: usize, window: i64, now: C, ts: Vec<i64> }
impl<C: Fn() -> i64> Budget<C> {
    pub fn new(limit: usize, window: i64, now: C) -> Self { Budget { limit, window, now, ts: vec![] } }
    pub fn take(&mut self) -> bool {
        let t = (self.now)();
        self.ts.retain(|x| t - x < self.window);
        if self.ts.len() >= self.limit { return false; }
        self.ts.push(t);
        true
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum StartupStep { Reload, Low, Fatal }
/// A start that never draws: 1st time try again, 2nd time at low texture quality, then give up.
pub fn startup_step(fails: u32) -> StartupStep {
    match fails { 0 | 1 => StartupStep::Reload, 2 => StartupStep::Low, _ => StartupStep::Fatal }
}

/// The last `bytes` of the log (and its .old part when the current one is short), from a whole line.
pub fn log_tail(file: &Path, bytes: usize) -> String {
    let read = |f: &Path| std::fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let cur = read(file);
    let all = if cur.len() < bytes { read(&old(file)) + &cur } else { cur };
    let mut start = all.len().saturating_sub(bytes);
    while !all.is_char_boundary(start) { start += 1; }
    let tail = &all[start..];
    match tail.find("\n[") { Some(i) => tail[i + 1..].to_owned(), None => tail.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn self_check_from_stability_js() {
        let dir = crate::temp_dir("log");
        let f = dir.join("x.log");
        let t = Cell::new(0i64);
        let mut log = Logger::new(&f, 2000, 60000, || t.get());
        for _ in 0..1000 { log.once("frame:boom", "renderer error boom"); t.set(t.get() + 16); }
        assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 1, "repeats suppressed");
        t.set(t.get() + 60000);
        log.once("frame:boom", "renderer error boom");
        assert!(std::fs::read_to_string(&f).unwrap().contains("repeated 999x"));
        for i in 0..100 { log.log(&format!("line {i} {}", "x".repeat(40))); }
        assert!(std::fs::metadata(&f).unwrap().len() <= 2000 && std::fs::metadata(old(&f)).unwrap().len() <= 2000, "capped with one backup");
        assert!(log_tail(&f, 1500).starts_with('['));
        assert!(log_tail(&f, 1_000_000).contains("line 99"));
        let mut b = Budget::new(3, 600000, || t.get());
        assert_eq!([b.take(), b.take(), b.take(), b.take()], [true, true, true, false]);
        t.set(t.get() + 600001);
        assert!(b.take());
        assert_eq!([1, 2, 3, 9].map(startup_step), [StartupStep::Reload, StartupStep::Low, StartupStep::Fatal, StartupStep::Fatal]);
        assert_eq!(log_tail(&dir.join("missing.log"), 200000), "");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
