//! dialogue.js: the game's dialogue graph (nodes.json: which line on which trigger, inside which time window, with
//! which expression and action, what follows) and her memory of you (absences, things you told her, stories told).
use crate::lines::{unresolved, Lines};
use crate::timefit;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const TRIG: &[(&str, i64)] = &[("Idle", 0), ("TouchHead", 2), ("TouchBody", 3), ("DoubleClick", 4), ("DragStart", 5), ("DragEnd", 6),
    ("TimeMorning", 7), ("TimeNight", 8), ("TimeLateNight", 9), ("Event", 10), ("Greet", 12), ("PlayerInitiated", 13), ("Neglect", 14),
    ("Birthday", 15), ("Weekend", 16), ("TimeAware", 17), ("TouchFace", 18), ("TouchChest", 19), ("TouchHand", 20), ("TouchSkirt", 21),
    ("TouchLeg", 22), ("Sleep", 23), ("WakeUp", 24), ("SleepDisturb", 25), ("SleepDisturbFatiguedFirst", 26), ("SleepDisturbFatiguedSecond", 27),
    ("EnterGame", 28), ("Grow", 29), ("Shrink", 30), ("Changing", 31), ("MaxSize", 32), ("Overtime", 33), ("CallLilith", 34), ("WriteNote", 35),
    ("NeglectComeback", 36), ("GoodNight", 37), ("AppAwareCoding", 38), ("AppAwareVideo", 39), ("Farewell", 40), ("SitSpaceNotEnough", 41),
    ("Alarm", 42), ("BirthdayNote", 43), ("ChangeToPajamas", 44), ("PajamasIdleLie", 45), ("SleepNoisyDisturb", 46), ("SleepNoisyWake", 47),
    ("SleepStayUpTalk", 48), ("PlayerDisappearComeback", 49), ("FarewellPajamas", 50), ("FarewellLying", 55), ("SitOnWindowLowHeadroom", 56),
    ("FarewellPajamasDay", 57), ("AppAwareCodingLate", 61), ("AppAwareCodingMusic", 62), ("AppAwareMusicOnly", 63), ("EnterGameListeningMusic", 66)];

/// LilithActionType -> animation suffix (stand_<outfit>_<suffix>).
pub const ACT: &[&str] = &["idle", "idle_side", "idle_angle", "blink", "drag", "falling", "falled", "greet", "yawn", "stretch", "tsundere", "walk",
    "walkend", "shy_giggle", "screen_peek", "pout", "half_awake", "stern_smile", "fake_cry", "fake_angry", "fake_wronged", "pucker",
    "happy_hop", "empty_hands", "lazy_wave", "blush", "squint", "sleepy_reach", "drowsy", "pillow_lie", "beside_pat", "rub_face",
    "rub_eyes", "hug_ask", "tilt_head", "soft_wish", "happy_sigh", "lazy_reach", "blanket_hold", "blanket_blush", "blanket_peek",
    "blanket_hug", "perk_yawn", "small_yawn", "peek_idle", "peek_end", "sleep", "shake_leg", "turnhead", "snap", "arrange",
    "look_around", "up_left", "confuse", "intro", "spread", "think", "secret_hide", "hide", "cake_up", "cake_idle", "cake_end",
    "flirt", "confetti", "magic_cast", "dessert_up", "dessert_idle", "music", "mumble", "rub_head", "cover_blanket", "tense",
    "sneeze_tiny", "take_blanket", "twitch_bare", "drowsy_slump", "stand_up", "gift_give", "clap", "lie_stand_up", "sofa_doubt",
    "sofa_stand_up"];
/// Pajama stand-ins for casual-only actions (dialogue.js PAJ_ACT).
const PAJ_ACT: &[(&str, &str)] = &[("pout", "tsundere"), ("fake_angry", "tsundere"), ("stern_smile", "tsundere"), ("squint", "tsundere"),
    ("fake_wronged", "tsundere"), ("small_yawn", "yawn"), ("perk_yawn", "yawn"), ("half_awake", "yawn"), ("rub_eyes", "yawn"),
    ("drowsy", "drowsy_slump"), ("lazy_reach", "stretch"), ("sleepy_reach", "stretch"), ("blush", "rub_head"), ("shy_giggle", "rub_head"),
    ("happy_sigh", "rub_head"), ("soft_wish", "rub_head"), ("spread", "magic_cast"), ("confetti", "magic_cast")];
const DAY: i64 = 86_400_000;

#[derive(Deserialize, Clone, Debug)]
pub struct Cond { #[serde(default)] pub s: String, #[serde(default)] pub e: String, #[serde(default)] pub d: String }
#[derive(Deserialize, Clone, Debug)]
pub struct Reply { pub pl: i64, pub next: i64 }
#[derive(Deserialize, Clone, Debug)]
pub struct Node {
    pub id: i64, #[serde(default)] pub w: i64, #[serde(default)] pub t: Vec<i64>, #[serde(default)] pub line: i64,
    #[serde(default)] pub emo: String, #[serde(default)] pub dur: f64, #[serde(default)] pub act: i64, #[serde(default)] pub snd: String,
    pub cond: Cond, #[serde(default)] pub next: i64, #[serde(default)] pub ps: Vec<String>, #[serde(default)] pub plo: Vec<Reply>,
}
#[derive(Deserialize, Clone, Debug)]
pub struct PlayerLine { pub id: i64, pub line: i64, pub group: i64, #[serde(default)] pub ps: Vec<String> }

/// The clock as dialogue.js reads it (local time).
#[derive(Clone, Copy, Debug)]
pub struct Clock { pub ms: i64, pub hour: u32, pub minute: u32, pub month: u32, pub day: u32, pub weekday: u32, pub year: i32 }
impl Clock {
    pub fn now() -> Clock {
        use chrono::{Datelike, Timelike};
        let t = chrono::Local::now();
        Clock { ms: t.timestamp_millis(), hour: t.hour(), minute: t.minute(), month: t.month(), day: t.day(), weekday: t.weekday().num_days_from_sunday(), year: t.year() }
    }
    pub fn date_key(&self) -> String { format!("{}-{}-{}", self.year, self.month, self.day) }
    fn yesterday_key(&self) -> String {
        use chrono::Datelike;
        let d = chrono::NaiveDate::from_ymd_opt(self.year, self.month, self.day).and_then(|d| d.pred_opt());
        d.map_or_else(String::new, |d| format!("{}-{}-{}", d.year(), d.month(), d.day()))
    }
}

/// "06:00" / "1899/12/31 6:00:00" -> minutes.
fn minutes(s: &str) -> Option<u32> {
    let t = s.trim().rsplit(' ').next()?;
    let mut it = t.split(':');
    let h: u32 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.get(..2)?.parse().ok()?;
    (h < 24).then_some(h * 60 + m)
}

/// Her memory of you (dialogue.js mem + played), persisted as JSON.
pub struct Memory { pub v: Map<String, Value>, file: Option<PathBuf>, pub absence: Option<&'static str> }
impl Memory {
    pub fn load(file: Option<PathBuf>, now: i64) -> Memory {
        let v = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let mut m = Memory { v, file, absence: None };
        for k in ["flags", "once", "played"] { if !m.v.get(k).is_some_and(Value::is_object) { m.v.insert(k.into(), Value::Object(Map::new())); } }
        let last = m.v.get("lastSeen").and_then(Value::as_i64).unwrap_or(0);
        let gap = if last > 0 { now - last } else { 0 };
        m.absence = if gap >= 365 * DAY { Some("absence_1y") } else if gap >= 90 * DAY { Some("absence_3m") } else if gap >= 30 * DAY { Some("absence_1m") }
            else if gap >= 7 * DAY { Some("absence_1w") } else if gap >= DAY { Some("absence_1d") } else { None };
        if last == 0 { m.v.insert("lastSeen".into(), now.into()); }
        m
    }
    pub fn save(&self) {
        if let Some(f) = &self.file {
            let tmp = f.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_vec(&self.v).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, f); }
        }
    }
    fn map(&mut self, k: &str) -> &mut Map<String, Value> { self.v.get_mut(k).and_then(Value::as_object_mut).expect("init in load") }
    fn get(&self, k: &str, f: &str) -> Option<i64> { self.v.get(k)?.get(f)?.as_i64() }
    pub fn flag(&self, f: &str) -> Option<i64> { self.get("flags", f) }
    pub fn remember(&mut self, f: &str, now: i64) { self.map("flags").insert(f.into(), now.into()); self.save(); }
    pub fn seen(&mut self, now: i64) { self.v.insert("lastSeen".into(), now.into()); self.save(); }
    pub fn str(&self, k: &str) -> &str { self.v.get(k).and_then(Value::as_str).unwrap_or("") }
    pub fn set_str(&mut self, k: &str, s: String) { self.v.insert(k.into(), s.into()); self.save(); }
    /// Claude / typing late at night (23-05): "you stayed up coding last night..." the next day.
    pub fn note_late_work(&mut self, c: &Clock) {
        if c.hour >= 23 { let k = c.date_key(); self.set_str("overtime", k); } else if c.hour < 5 { let k = c.yesterday_key(); self.set_str("overtime", k); }
    }
}

pub struct Graph { pub by_id: HashMap<i64, Node>, by_trig: HashMap<i64, Vec<i64>>, pub players: Vec<PlayerLine> }

/// A node to play: the caller shows the text, plays the voice, sets the face and the action.
#[derive(Debug, Clone)]
pub struct Play { pub id: i64, pub line: Option<i64>, pub voice_sound: String, pub emo: String, pub act: Option<&'static str>, pub ms: f64, pub next: Option<i64>, pub replies: Vec<Reply> }

pub struct Ctx<'a> { pub lines: &'a Lines, pub clock: Clock, pub adult: bool, pub song: bool }

impl Graph {
    pub fn load(rip: &Path) -> Option<Graph> {
        let dlg = rip.join("dialogue");
        let nodes: Vec<Node> = serde_json::from_slice(&std::fs::read(dlg.join("nodes.json")).ok()?).ok()?;
        let players: Vec<PlayerLine> = std::fs::read(dlg.join("player_lines.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut by_trig: HashMap<i64, Vec<i64>> = HashMap::new();
        for n in &nodes { for &t in &n.t { by_trig.entry(t).or_default().push(n.id); } }
        Some(Graph { by_id: nodes.into_iter().map(|n| (n.id, n)).collect(), by_trig, players })
    }

    fn cond_ok(n: &Node, c: &Clock) -> bool {
        let t = c.hour * 60 + c.minute;
        if let (Some(a), Some(b)) = (minutes(&n.cond.s), minutes(&n.cond.e)) {
            if !(if a <= b { t >= a && t <= b } else { t >= a || t <= b }) { return false; }
        }
        if !n.cond.d.is_empty() {
            let md = format!("{:02}-{:02}", c.month, c.day);
            if !n.cond.d.split([',', ';', ' ', '\t']).any(|x| x == md) { return false; }
        }
        true
    }

    /// Some(ok) when the node carries memory rules (mood:/need:/once_story:), None when it has none.
    fn memory_rule(n: &Node, m: &Memory, c: &Clock) -> Option<bool> {
        let rules: Vec<&String> = n.ps.iter().filter(|x| x.starts_with("mood:") || x.starts_with("need:") || x.starts_with("once_story:")).collect();
        if rules.is_empty() { return None; }
        Some(rules.iter().all(|r| {
            let (kind, v) = r.split_once(':').unwrap_or(("", ""));
            match kind {
                "once_story" => m.get("once", v).is_none(),
                "need" => m.flag(v).is_some_and(|t| c.ms - t < 7 * DAY),
                _ if v.starts_with("absence_") => m.absence == Some(v),
                _ => match v {
                    "woken" => m.flag("woken").is_some_and(|t| c.ms - t < 10 * 60_000),
                    "sulk" => m.flag("sulk").is_some_and(|t| c.ms - t < 30 * 60_000),
                    "overtime_last_night" => m.str("overtime") == c.yesterday_key(),
                    _ => false,
                },
            }
        }))
    }

    fn sayable(n: &Node, m: &Memory, x: &Ctx) -> bool {
        if !Self::cond_ok(n, &x.clock) { return false; }
        let rule = Self::memory_rule(n, m, &x.clock);
        if rule == Some(false) { return false; }
        let l = (n.line > 0).then(|| x.lines.by_id.get(&n.line));
        if matches!(l, Some(None)) { return false; }
        if let Some(Some(l)) = l {
            if unresolved(&l.text, x.song) { return false; }
            if l.when == timefit::When::Never { if rule.is_none() { return false; } }
            else if !timefit::fits(&l.when, x.clock.hour, x.clock.weekday) { return false; }
            let follow_up = ["doctor", "feeling any better", "feel any better", "still feel awful"].iter().any(|w| l.en.to_lowercase().contains(w));
            if rule.is_none() && follow_up && !m.flag("sick").is_some_and(|t| x.clock.ms - t < 7 * DAY) { return false; }
        }
        let flirty = ["flirt", "blush", "hug_ask", "soft_wish"];
        if !x.adult && ACT.get(n.act as usize).is_some_and(|a| flirty.contains(a)) { return false; }
        true
    }

    fn pick(&self, mut list: Vec<&Node>, m: &Memory, x: &Ctx, rng: &mut crate::Rng) -> Option<i64> {
        if list.is_empty() { return None; }
        let special: Vec<&Node> = list.iter().copied().filter(|n| Self::memory_rule(n, m, &x.clock).is_some()).collect();
        if !special.is_empty() { list = special; }
        list.sort_by_key(|n| m.get("played", &n.id.to_string()).unwrap_or(0));   // stable: ties keep graph order
        let oldest = &list[..list.len().div_ceil(2).max(1)];
        let mut r = rng.f() * oldest.iter().map(|n| n.w.max(1) as f64).sum::<f64>();
        for n in oldest { r -= n.w.max(1) as f64; if r <= 0.0 { return Some(n.id); } }
        Some(oldest[0].id)
    }

    /// Candidates for a trigger; the talk menu passes topic states, other triggers take nodes without topic states.
    pub fn candidates(&self, trig: &str, states: Option<&[&str]>, m: &Memory, x: &Ctx) -> Vec<&Node> {
        let Some(&(_, t)) = TRIG.iter().find(|(k, _)| *k == trig) else { return vec![] };
        let topic = |s: &String| !(s.starts_with("mood:") || s.starts_with("need:") || s.starts_with("set:") || s.starts_with("once_story:"));
        self.by_trig.get(&t).into_iter().flatten().filter_map(|id| self.by_id.get(id))
            .filter(|n| Self::sayable(n, m, x) && match states { Some(st) => n.ps.iter().any(|s| st.contains(&s.as_str())), None => !n.ps.iter().any(topic) })
            .collect()
    }

    /// dialogue.js fire(): the node to play for a trigger, None when nothing fits (the caller falls back).
    pub fn fire(&self, trig: &str, states: Option<&[&str]>, m: &mut Memory, x: &Ctx, rng: &mut crate::Rng) -> Option<Play> {
        let id = self.pick(self.candidates(trig, states, m, x), m, x, rng)?;
        Some(self.run(id, m, x))
    }

    /// Like fire, from a fixed set of nodes (alive.js comeback by how long you were gone).
    pub fn fire_ids(&self, ids: &[i64], m: &mut Memory, x: &Ctx, rng: &mut crate::Rng) -> Option<Play> {
        let list: Vec<&Node> = ids.iter().filter_map(|id| self.by_id.get(id)).filter(|n| Self::sayable(n, m, x)).collect();
        let id = self.pick(list, m, x, rng)?;
        Some(self.run(id, m, x))
    }

    /// Mark a node played (and its memory side effects) and describe what to do. Also used for chains (next / replies).
    pub fn run(&self, id: i64, m: &mut Memory, x: &Ctx) -> Play {
        let n = &self.by_id[&id];
        m.map("played").insert(id.to_string(), x.clock.ms.into());
        for s in &n.ps {
            let (kind, v) = s.split_once(':').unwrap_or(("", ""));
            match kind {
                "set" => { m.map("flags").insert(v.into(), x.clock.ms.into()); }
                "need" => { m.map("flags").remove(v); }
                "once_story" => { m.map("once").insert(v.into(), 1.into()); }
                _ => {}
            }
        }
        m.save();
        let line = (n.line > 0).then_some(n.line).filter(|l| x.lines.by_id.contains_key(l));
        let text_len = line.map_or(0, |l| x.lines.by_id[&l].text.chars().count());
        let ms = if line.is_some() { (n.dur.max(0.0) * 1000.0).max(2500.0).max(text_len as f64 * 70.0) } else { (n.dur * 1000.0).max(400.0) };
        let voice_sound = if !n.snd.is_empty() { n.snd.clone() } else { line.map_or(String::new(), |l| x.lines.by_id[&l].sound_id.clone()) };
        Play { id, line, voice_sound, emo: n.emo.clone(), act: ACT.get(n.act.max(-1) as usize).copied().filter(|_| n.act >= 0),
            ms, next: (n.next > 0 && self.by_id.contains_key(&n.next)).then_some(n.next), replies: n.plo.clone() }
    }
}

/// dialogue.js doAction: the animation for a node's action in this outfit, None for actions that would break a pose.
pub fn action_anim(suffix: &str, pajamas: bool, has: impl Fn(&str) -> bool) -> Option<String> {
    let skip = ["idle", "blink", "drag", "falling", "falled", "walk", "walkend", "peek_idle", "peek_end", "sleep", "hide", "secret_hide",
        "screen_peek", "pillow_lie", "lie_stand_up", "stand_up", "music", "drowsy_slump"];
    if skip.contains(&suffix) || suffix.contains("blanket") || suffix.starts_with("sofa_") { return None; }
    if pajamas {
        let alt = PAJ_ACT.iter().find(|(k, _)| *k == suffix).map(|(_, v)| *v);
        [Some(suffix), alt].into_iter().flatten().map(|s| format!("stand_pajamas_{s}")).find(|a| has(a))
    } else {
        Some(format!("stand_casual_{suffix}")).filter(|a| has(a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clock(h: u32) -> Clock { Clock { ms: 1_800_000_000_000, hour: h, minute: 0, month: 12, day: 20, weekday: 0, year: 2026 } }

    #[test]
    fn minutes_parse() {
        assert_eq!(minutes("1899/12/31 6:00:00"), Some(360));
        assert_eq!(minutes("23:59"), Some(1439));
        assert_eq!(minutes(""), None);
    }

    #[test]
    fn memory_survives_bad_files() {
        let f = std::env::temp_dir().join(format!("lilith-mem-{}.json", std::process::id()));
        std::fs::write(&f, b"[1,2]").unwrap();
        let mut m = Memory::load(Some(f.clone()), 1000);
        m.remember("sick", 1000);
        let m2 = Memory::load(Some(f.clone()), 1000 + 8 * DAY);
        assert_eq!(m2.flag("sick"), Some(1000));
        assert_eq!(m2.absence, Some("absence_1w"));   // lastSeen saved with remember(): 8 days ago
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn late_work_dates() {
        let mut m = Memory::load(None, 0);
        m.note_late_work(&clock(2));
        assert_eq!(m.str("overtime"), "2026-12-19");
        m.note_late_work(&clock(23));
        assert_eq!(m.str("overtime"), "2026-12-20");
    }

    #[test]
    fn pajama_actions() {
        let has = |a: &str| ["stand_pajamas_tsundere", "stand_casual_pout"].contains(&a);
        assert_eq!(action_anim("pout", true, has).as_deref(), Some("stand_pajamas_tsundere"));
        assert_eq!(action_anim("pout", false, has).as_deref(), Some("stand_casual_pout"));
        assert_eq!(action_anim("sleep", false, has), None);
    }

    /// LILITH_RIP=<rip> cargo test -p lilith-life real_graph -- --ignored
    #[test]
    #[ignore]
    fn real_graph() {
        let rip = PathBuf::from(std::env::var("LILITH_RIP").unwrap());
        let g = Graph::load(&rip).expect("nodes.json");
        let lines = Lines::load(&rip, "en");
        let mut m = Memory::load(None, clock(14).ms);
        let mut rng = crate::Rng(9);
        let x = Ctx { lines: &lines, clock: clock(14), adult: true, song: false };
        for t in ["TouchHead", "TouchBody", "TouchFace", "DragStart", "EnterGame", "Idle"] {
            let p = g.fire(t, None, &mut m, &x, &mut rng);
            eprintln!("{t}: {:?}", p.as_ref().map(|p| (p.id, p.line.map(|l| &lines.by_id[&l].text), &p.act)));
        }
        // least recently played first: firing TouchHead many times rotates through its nodes
        let ids: std::collections::HashSet<i64> = (0..20).filter_map(|_| g.fire("TouchHead", None, &mut m, &x, &mut rng).map(|p| p.id)).collect();
        assert!(ids.len() > 3, "{ids:?}");
        let night = Ctx { clock: clock(23), ..x };
        assert!(g.fire("TimeNight", None, &mut m, &night, &mut rng).is_some());
    }
}
