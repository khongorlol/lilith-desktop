//! alive.js: her mood (saved, settles back to neutral with a 6 h half-life), poke spam -> sulking, being dragged,
//! days away, and the after-midnight nag levels. Pure state: the app plays the poses and lines it asks for.
use serde_json::json;
use std::path::PathBuf;

const HALF_LIFE: f64 = 6.0 * 3_600_000.0;
pub const SULK_MS: i64 = 10 * 60_000;

pub struct Mood { pub v: f64, pub t: i64, pub sulk_until: i64, abs_at: i64, file: Option<PathBuf>, pat_at: i64, drags: Vec<i64>, pokes: Vec<i64>, warned_at: i64, pub sulk_pats: u32 }

#[derive(Debug, PartialEq)]
pub enum Poke { Fine, Warn, Sulk }

impl Mood {
    pub fn load(file: Option<PathBuf>, now: i64, absence: Option<&str>) -> Mood {
        let o = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).unwrap_or_default();
        let (v, t) = match (o["v"].as_f64(), o["t"].as_i64()) { (Some(v), Some(t)) if v.is_finite() => (v, t), _ => (0.0, now) };
        let mut m = Mood { v, t, sulk_until: 0, abs_at: o["absAt"].as_i64().unwrap_or(0), file, pat_at: 0, drags: vec![], pokes: vec![], warned_at: 0, sulk_pats: 0 };
        // days away hurt, once per sitting (a restart within 6 h doesn't count it twice)
        let hurt = match absence { Some("absence_1d") => 5.0, Some("absence_1w") => 20.0, Some("absence_1m") => 35.0, Some("absence_3m") => 45.0, Some("absence_1y") => 50.0, _ => 0.0 };
        if hurt > 0.0 && now - m.abs_at > 6 * 3_600_000 { m.abs_at = now; m.add(-hurt, now); }
        m
    }
    fn save(&self) {
        if let Some(f) = &self.file { let _ = std::fs::write(f, json!({ "v": self.v, "t": self.t, "sulkUntil": self.sulk_until, "absAt": self.abs_at }).to_string()); }
    }
    pub fn value(&self, now: i64) -> f64 { self.v * 0.5f64.powf((now - self.t).max(0) as f64 / HALF_LIFE) }
    pub fn add(&mut self, d: f64, now: i64) { self.v = (self.value(now) + d).clamp(-100.0, 100.0); self.t = now; self.save(); }
    /// life.js talkRate factor: happy she talks more, hurt less.
    pub fn rate(&self, now: i64) -> f64 { let m = self.value(now); if m > 40.0 { 1.3 } else if m < -30.0 { 0.6 } else { 1.0 } }
    /// Idle poses by mood now and then (None: the usual pool).
    pub fn pool(&self, now: i64, casual: bool, r: f64) -> Option<&'static [&'static str]> {
        let m = self.value(now);
        if m > 40.0 && r < 0.3 { return Some(if casual { &["stand_casual_blush", "stand_casual_shy_giggle", "stand_casual_happy_sigh"] } else { &["stand_pajamas_rub_head", "stand_pajamas_stretch"] }); }
        if m < -30.0 && r < 0.35 { return Some(if casual { &["stand_casual_pout", "stand_casual_fake_wronged", "stand_casual_look_down"] } else { &["stand_pajamas_tsundere", "stand_pajamas_drowsy_slump"] }); }
        None
    }
    pub fn pat(&mut self, now: i64) { if now - self.pat_at > 20_000 { self.pat_at = now; self.add(5.0, now); } }
    /// A drag starts. from_bed: she was asleep (the caller remembers 'woken').
    pub fn drag(&mut self, from_bed: bool, now: i64) {
        if from_bed { self.add(-10.0, now); }
        self.drags.push(now);
        self.drags.retain(|&t| now - t <= 60_000);
        if self.drags.len() >= 3 { self.drags.clear(); self.add(-5.0, now); }
    }
    /// A plain click on her: attention now and then, a stream of them is not.
    pub fn poke(&mut self, now: i64) -> Poke {
        self.pokes.retain(|&t| now - t < 8000);
        self.pokes.push(now);
        if self.pokes.len() >= 7 { self.pokes.clear(); return Poke::Sulk; }
        if self.pokes.len() == 4 && now - self.warned_at > 60_000 { self.warned_at = now; self.add(-3.0, now); return Poke::Warn; }
        self.add(if self.pokes.len() <= 2 { 1.0 } else { -2.0 }, now);
        Poke::Fine
    }
    pub fn start_sulk(&mut self, ms: i64, poke: bool, now: i64) { self.sulk_pats = 0; self.sulk_until = now + ms; self.add(if poke { -15.0 } else { -8.0 }, now); }
    /// A click while she sulks. head: a pat. true = forgiven (three pats).
    pub fn sulk_click(&mut self, head: bool, now: i64) -> bool {
        if head { self.sulk_pats += 1; return self.sulk_pats >= 3; }
        self.sulk_until = self.sulk_until.max(now) + 60_000;   // more poking: longer
        false
    }
    pub fn end_sulk(&mut self, forgiven: bool, now: i64) { self.sulk_until = 0; if forgiven { self.add(12.0, now); } else { self.save(); } }
}

/// After midnight and still at the PC: nag level 1..4 every 10 active minutes; idle 5 min (gone to bed) or 05:00 resets.
#[derive(Default)]
pub struct Night { active: i64, pub level: u32, last: i64 }
pub enum NightEv { Reset, Nag(u32) }
impl Night {
    /// Every system idle report (~15 s): idle seconds, now, local hour.
    pub fn check(&mut self, idle_s: f64, now: i64, hour: u32) -> Option<NightEv> {
        let gap = if self.last > 0 { now - self.last } else { 15_000 };
        self.last = now;
        if hour >= 5 || idle_s >= 300.0 { let was = self.level > 0 || self.active > 0; self.active = 0; self.level = 0; return was.then_some(NightEv::Reset); }
        if idle_s < 60.0 { self.active += gap.min(30_000); }
        let want = ((self.active / (10 * 60_000)) as u32).min(4);
        if want > self.level { self.level = want; return Some(NightEv::Nag(want)); }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decays_with_half_life() {
        let mut m = Mood::load(None, 0, None);
        m.add(80.0, 0);
        assert!((m.value(6 * 3_600_000) - 40.0).abs() < 1e-9);
        m.add(100.0, 0);
        assert_eq!(m.value(0), 100.0);
    }
    #[test]
    fn poke_spam_warns_then_sulks() {
        let mut m = Mood::load(None, 0, None);
        const T: i64 = 1_800_000_000_000;
        let r: Vec<Poke> = (0..7).map(|i| m.poke(T + i * 500)).collect();
        assert_eq!(r[3], Poke::Warn);
        assert_eq!(r[6], Poke::Sulk);
        m.start_sulk(SULK_MS, true, T + 4000);
        assert!(!m.sulk_click(true, T + 5000) && !m.sulk_click(true, T + 6000) && m.sulk_click(true, T + 7000));
    }
    #[test]
    fn absence_hurts_once() {
        let f = std::env::temp_dir().join(format!("lilith-mood-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&f);
        const T: i64 = 1_800_000_000_000;
        let m = Mood::load(Some(f.clone()), T, Some("absence_1w"));
        assert_eq!(m.value(T), -20.0);
        let m2 = Mood::load(Some(f.clone()), T + 1000, Some("absence_1w"));
        assert!((m2.value(T + 1000) + 20.0).abs() < 0.01);
        let _ = std::fs::remove_file(f);
    }
    #[test]
    fn night_levels() {
        let mut n = Night::default();
        let mut got = vec![];
        for i in 0..200 { if let Some(NightEv::Nag(l)) = n.check(5.0, i * 15_000, 1) { got.push(l); } }
        assert_eq!(got, vec![1, 2, 3, 4]);
        assert!(matches!(n.check(400.0, 3_000_000, 1), Some(NightEv::Reset)));
    }
}
