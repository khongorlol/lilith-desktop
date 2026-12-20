//! day.js: your day at the PC (fed every 15 s): active time per app today, time without a break, lunch.
//! Only app names and minutes are kept (never window titles), in day.json; it starts over each day.
//! The JSON shape is unchanged from 1.0.x so an upgraded install keeps today's numbers.
use chrono::{DateTime, Local, TimeZone, Timelike, Datelike};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const ACTIVE_S: f64 = 120.0;
const BREAK_MS: f64 = 5.0 * 60000.0;
const LUNCH_GAP_MS: f64 = 20.0 * 60000.0;
const STREAK_GAP_MS: f64 = 15.0 * 60000.0;
const HOURS: [f64; 3] = [2.0, 4.0, 6.0];
const BREAK_H: f64 = 2.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AppStat { pub ms: f64, pub kind: Option<String>, pub said: usize, pub streak: f64, pub seen: f64 }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Lunch { pub active: f64, pub max_gap: f64, pub said: bool }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DayState {
    pub date: String,
    pub apps: BTreeMap<String, AppStat>,
    pub stretch_start: f64,
    pub break_said: u32,
    pub last_active: f64,
    pub lunch: Lunch,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum DayEvent {
    /// 2 / 4 / 6 h in one app today. since: the hour you started, if it's one sitting.
    Hours { app: String, kind: Option<String>, h: u32, since: Option<u32> },
    /// 2 h at the PC without a 5-minute break (again every 2 h).
    Break { h: u32 },
    /// At the PC through 11:30-14:00 without a 20-minute gap.
    Lunch,
}

pub struct Tick<'a> { pub app: Option<&'a str>, pub kind: Option<&'a str>, pub idle: f64 }

fn local(ms: f64) -> DateTime<Local> {
    Local.timestamp_millis_opt(ms as i64).single().unwrap_or_else(Local::now)
}
fn day_key(d: &DateTime<Local>) -> String { format!("{}-{}-{}", d.year(), d.month(), d.day()) }
fn fresh(d: &DateTime<Local>) -> DayState {
    DayState { date: day_key(d), apps: BTreeMap::new(), stretch_start: 0.0, break_said: 0, last_active: 0.0, lunch: Lunch::default() }
}

pub struct Day<C: Fn() -> f64> { file: Option<PathBuf>, now: C, s: DayState, last: f64, dirty: bool }

impl<C: Fn() -> f64> Day<C> {
    /// now: ms since the epoch (a fake clock in tests).
    pub fn new(file: Option<PathBuf>, now: C) -> Self {
        let t = now();
        let today = local(t);
        let s = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|raw| serde_json::from_str::<DayState>(&raw).ok())
            .filter(|s| s.date == day_key(&today))
            .unwrap_or_else(|| fresh(&today));
        Day { file, now, s, last: t, dirty: false }
    }

    pub fn state(&self) -> &DayState { &self.s }

    pub fn save(&mut self) {
        if !self.dirty { return; }
        let Some(f) = &self.file else { return };
        self.dirty = false;
        let _ = std::fs::write(f, serde_json::to_string(&self.s).expect("serializable"));
    }

    pub fn tick(&mut self, ev: Tick) -> Vec<DayEvent> {
        let t = (self.now)();
        let d = local(t);
        let dt = (t - self.last).clamp(0.0, 60000.0);
        self.last = t;
        if self.s.date != day_key(&d) { self.s = fresh(&d); }
        let s = &mut self.s;
        let mut out = vec![];
        let active = ev.idle < ACTIVE_S;
        let mins = d.hour() * 60 + d.minute();
        let lunch_time = (11 * 60 + 30..14 * 60).contains(&mins);
        if lunch_time && s.last_active != 0.0 { s.lunch.max_gap = s.lunch.max_gap.max(t - s.last_active); }
        if !active {
            if s.last_active != 0.0 && t - s.last_active >= BREAK_MS { s.stretch_start = 0.0; s.break_said = 0; }   // you took a break
            self.dirty = true;
        } else {
            if s.stretch_start == 0.0 || (s.last_active != 0.0 && t - s.last_active >= BREAK_MS) { s.stretch_start = t; s.break_said = 0; }
            if lunch_time { s.lunch.active += dt; }
            s.last_active = t;
            self.dirty = true;
            let h = (t - s.stretch_start) / 3600000.0;
            if h >= BREAK_H * (s.break_said + 1) as f64 { s.break_said += 1; out.push(DayEvent::Break { h: h.floor() as u32 }); }
            if let Some(app) = ev.app {
                let kind = ev.kind.map(str::to_owned);
                let a = s.apps.entry(app.to_owned()).or_insert_with(|| AppStat { ms: 0.0, kind: kind.clone(), said: 0, streak: t, seen: t });
                if t - a.seen > STREAK_GAP_MS { a.streak = t; }   // away from this app a while: a new sitting
                a.ms += dt;
                a.seen = t;
                a.kind = kind.clone();
                if let Some(&next) = HOURS.get(a.said) {
                    if a.ms >= next * 3600000.0 {
                        a.said += 1;
                        let since = (t - a.streak >= (next - 0.5) * 3600000.0).then(|| local(a.streak).hour());
                        out.push(DayEvent::Hours { app: app.to_owned(), kind, h: next as u32, since });
                    }
                }
            }
        }
        if (14 * 60..15 * 60).contains(&mins) && !s.lunch.said {
            s.lunch.said = true;
            if s.lunch.active >= 90.0 * 60000.0 && s.lunch.max_gap < LUNCH_GAP_MS { out.push(DayEvent::Lunch); }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn at(y: i32, mo: u32, d: u32, h: u32) -> f64 {
        Local.with_ymd_and_hms(y, mo, d, h, 0, 0).single().unwrap().timestamp_millis() as f64
    }
    fn kinds(ev: &[DayEvent]) -> Vec<&'static str> {
        ev.iter().map(|e| match e { DayEvent::Hours { .. } => "hours", DayEvent::Break { .. } => "break", DayEvent::Lunch => "lunch" }).collect()
    }

    #[test]
    fn self_check_from_day_js() {
        let dir = crate::temp_dir("day");
        let file = dir.join("day.json");
        let t = Cell::new(at(2026, 10, 30, 10));   // JS month 9 = October
        let mut d = Day::new(Some(file.clone()), || t.get());
        let run = |d: &mut Day<_>, min: u32, idle: f64| {
            let mut out = vec![];
            for _ in 0..min * 4 { t.set(t.get() + 15000.0); out.extend(d.tick(Tick { app: Some("VS Code"), kind: Some("coding"), idle })); }
            out
        };
        assert_eq!(run(&mut d, 119, 3.0), vec![], "nothing before 2 h");
        let mut ev = kinds(&run(&mut d, 2, 3.0));
        ev.sort();
        assert_eq!(ev, ["break", "hours"]);
        assert_eq!(run(&mut d, 10, 400.0), vec![]);
        let ev = run(&mut d, 121, 3.0);   // 12:11 -> 14:12
        assert_eq!(kinds(&ev), ["lunch", "hours", "break"], "{ev:?}");
        assert_eq!(ev[1], DayEvent::Hours { app: "VS Code".into(), kind: Some("coding".into()), h: 4, since: Some(10) }, "a 10-minute gap is still one sitting");
        d.save();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["apps"]["VS Code"]["said"], 2, "saved: 4 h in VS Code mentioned");
        assert!(saved.get("stretchStart").is_some(), "1.0.x key names");
        // reload the same day: state carries over
        let d2 = Day::new(Some(file), || t.get());
        assert_eq!(d2.state().apps["VS Code"].said, 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_hours_event_carries_since() {
        let t = Cell::new(at(2026, 10, 30, 10));
        let mut d = Day::new(None, || t.get());
        let mut all = vec![];
        for _ in 0..121 * 4 { t.set(t.get() + 15000.0); all.extend(d.tick(Tick { app: Some("VS Code"), kind: Some("coding"), idle: 3.0 })); }
        assert!(all.contains(&DayEvent::Hours { app: "VS Code".into(), kind: Some("coding".into()), h: 2, since: Some(10) }));
    }

    #[test]
    fn long_lunch_gap_means_no_lunch_comment() {
        let t = Cell::new(at(2026, 10, 31, 11));
        let mut d = Day::new(None, || t.get());
        let mut r = vec![];
        for _ in 0..(4.0 * 60.0 * 3.5) as u32 {
            t.set(t.get() + 15000.0);
            let m = local(t.get());
            let m = m.hour() * 60 + m.minute();
            let idle = if (12 * 60..12 * 60 + 40).contains(&m) { 900.0 } else { 1.0 };
            r.extend(d.tick(Tick { app: Some("Brave"), kind: Some("browsing"), idle }));
        }
        assert!(!r.contains(&DayEvent::Lunch), "went for lunch");
    }
}
