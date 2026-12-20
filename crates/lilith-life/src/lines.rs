//! The game's voiced lines (dialogue/corpus.jsonl + lines_<lang>.json from the player's own extraction), text
//! variables, and which voice clip goes with a line. Ports the line parts of life.js.
use crate::timefit::{self, When};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct Line { pub id: i64, pub en: String, pub text: String, pub sound_id: String, pub when: When }

/// What {placeholders} resolve to right now.
pub struct Vars { pub name: String, pub time: String, pub date: String, pub weekday: String, pub song: Option<String> }

pub struct Lines {
    pub by_id: HashMap<i64, Line>,
    pool: Vec<i64>,                // ids of the random-line pool (text < 160 chars), in corpus order
    voices: HashSet<String>,       // "<soundId>_<jp|cn>" present in rip/voice
    voice_dir: PathBuf,
}

/// Which pool sayLine picks from.
pub enum Filter<'a> { Any, Ids(&'a [i64]), En(&'a Regex) }

impl Lines {
    /// rip: the LilithRip folder. Missing files give an empty set (she stays quiet instead of failing).
    pub fn load(rip: &Path, lang: &str) -> Lines {
        let dlg = rip.join("dialogue");
        let mut tr: HashMap<i64, String> = HashMap::new();
        if lang != "en" {
            if let Ok(v) = std::fs::read(dlg.join(format!("lines_{lang}.json"))).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).map_err(|e| e.to_string())) {
                for l in v.as_array().into_iter().flatten() {
                    if let (Some(id), Some(t)) = (l["id"].as_i64(), l["text"].as_str()) { tr.insert(id, t.to_owned()); }
                }
            }
        }
        let mut by_id = HashMap::new();
        let mut pool = vec![];
        for row in std::fs::read_to_string(dlg.join("corpus.jsonl")).unwrap_or_default().lines() {
            let Ok(l) = serde_json::from_str::<serde_json::Value>(row) else { continue };
            let (Some(id), Some(en)) = (l["id"].as_i64(), l["en"].as_str()) else { continue };
            if en.is_empty() { continue; }
            let text = if lang == "en" { en.to_owned() } else { match tr.remove(&id) { Some(t) => t, None => continue } };
            if text.is_empty() { continue; }
            if text.chars().count() < 160 { pool.push(id); }
            by_id.insert(id, Line { id, when: timefit::when_of(en), en: en.to_owned(), text, sound_id: l["soundId"].as_str().unwrap_or("").to_owned() });
        }
        let voice_dir = rip.join("voice");
        let voices = std::fs::read_dir(&voice_dir).into_iter().flatten().flatten()
            .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned())).collect();
        Lines { by_id, pool, voices, voice_dir }
    }

    pub fn is_empty(&self) -> bool { self.by_id.is_empty() }

    /// life.js lineVoice: rip/voice/<soundId>_<cn|jp>.wav, None without a recording. voice: settings "voice".
    pub fn voice(&self, sound_id: &str, voice: &str) -> Option<PathBuf> {
        if sound_id.is_empty() || voice == "off" { return None; }
        let key = format!("{sound_id}_{}", if voice == "cn" { "cn" } else { "jp" });
        self.voices.contains(&key).then(|| self.voice_dir.join(format!("{key}.wav")))
    }

    /// life.js sayLine: a voiced line that fits the clock (filter first), else any line that fits.
    /// None when the filter matches nothing or no line fits.
    pub fn say_line(&self, filter: Filter, hour: u32, weekday: u32, song: bool, voice: &str, rng: &mut crate::Rng) -> Option<&Line> {
        let ok = |l: &&Line| !unresolved(&l.text, song) && timefit::fits(&l.when, hour, weekday);
        let all: Vec<&Line> = self.pool.iter().map(|id| &self.by_id[id]).filter(ok).collect();
        let mut pool: Vec<&Line> = all.iter().copied().filter(|l| self.voice(&l.sound_id, voice).is_some()).collect();
        let matched: Option<Vec<&Line>> = match filter {
            Filter::Any => None,
            Filter::Ids(ids) => Some(pool.iter().copied().filter(|l| ids.contains(&l.id)).collect()),
            Filter::En(re) => Some(pool.iter().copied().filter(|l| re.is_match(&l.en)).collect()),
        };
        if let Some(m) = matched { if m.is_empty() { return None; } pool = m; }
        if pool.is_empty() { pool = all; }
        rng.pick(&pool).copied()
    }
}

fn known() -> &'static (Regex, Regex) {
    static R: OnceLock<(Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| (Regex::new(r"\{(player_name|player|current_time|current_date|current_weekday)\}").unwrap(), Regex::new(r"\{[a-z_]+\}").unwrap()))
}

/// A variable we can't fill ({song} without music, {years}...): the line is skipped.
pub fn unresolved(text: &str, song: bool) -> bool {
    let (k, any) = known();
    let rest = k.replace_all(text, "");
    let rest = if song { rest.replace("{song}", "") } else { rest.into_owned() };
    any.is_match(&rest)
}

pub fn resolve(text: &str, v: &Vars) -> String {
    if !text.contains('{') { return text.to_owned(); }
    let s = text.replace("{player_name}", &v.name).replace("{player}", &v.name)
        .replacen("{current_time}", &v.time, 1).replacen("{current_date}", &v.date, 1).replacen("{current_weekday}", &v.weekday, 1);
    match &v.song { Some(song) => s.replace("{song}", song), None => s }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variables() {
        let v = Vars { name: "Khongor".into(), time: "21:05".into(), date: "December 20".into(), weekday: "Sunday".into(), song: None };
        assert_eq!(resolve("Hi {player_name}, it's {current_time}", &v), "Hi Khongor, it's 21:05");
        assert!(unresolved("Love {song}!", false));
        assert!(!unresolved("Love {song}!", true));
        assert!(unresolved("{years} years", true));
        assert!(!unresolved("Hi {player}", false));
    }

    /// Needs the player's extraction: LILITH_RIP=<rip> cargo test -p lilith-life real_lines -- --ignored
    #[test]
    #[ignore]
    fn real_lines() {
        let rip = PathBuf::from(std::env::var("LILITH_RIP").unwrap());
        let l = Lines::load(&rip, "en");
        assert!(l.by_id.len() > 1000, "{}", l.by_id.len());
        let mut rng = crate::Rng(5);
        let night = Regex::new("(?i)night|sleep|bed|dream|late").unwrap();
        // the filter only looks at voiced lines (life.js): with the voice folder staged, a night line at 23:00
        if let Some(line) = l.say_line(Filter::En(&night), 23, 2, false, "jp", &mut rng) { assert!(night.is_match(&line.en)); }
        assert!(l.say_line(Filter::Any, 12, 2, false, "jp", &mut rng).is_some());
    }
}
