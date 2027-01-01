//! timefit.js: when a game line can be said, from its English text (the time words decide).
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub enum When { Any, Never, At { ranges: Vec<(u32, u32)>, days: Vec<u32> } }

const DAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

/// None = never, Some(None) = any time, Some(Some(ranges)): hour ranges.
type Rule = Option<Option<Vec<(u32, u32)>>>;

struct Re { rules: Vec<(Regex, Rule)>, noon12: Regex, ampm: Regex, inthe: Regex, oclock: Regex, weekend: Regex, days: Vec<Regex> }

fn re() -> &'static Re {
    static R: OnceLock<Re> = OnceLock::new();
    R.get_or_init(|| {
        let r = |s: &str| Regex::new(&format!("(?i){s}")).unwrap();
        // None = never, Some(None) = any time, Some(Some(ranges))
        let rules: Vec<(&str, Rule)> = vec![
            (r"birthday|new year|christmas|halloween|valentine|yesterday|past (week|month|year)|whole (week|month|year|season)|a whole year|this past|been at (the|your) (desk|computer)|been sitting for ages", None),
            (r"morning and (good )?night|night and (good )?morning", Some(None)),
            (r"last night", Some(Some(vec![(5, 12)]))),
            (r"worked all day|how was your day", Some(Some(vec![(17, 24)]))),
            (r"\bmidnight\b|\b(so|this|too) late\b|stay(ing|ed)? up|up (so|this) late|late at night|late-night|late into the night|wee hours", Some(Some(vec![(23, 5)]))),
            (r"\bdawn\b|\bsunrise\b", Some(Some(vec![(4, 7)]))),
            (r"\btonight\b", Some(Some(vec![(18, 4)]))),
            (r"good night|night-night|nighty|bedtime|sweet dreams|sleep tight|go(ing)? to (bed|sleep)|off to bed|\bnight\b", Some(Some(vec![(20, 4)]))),
            (r"\bevening\b|\bdinner\b|\bsunset\b", Some(Some(vec![(17, 22)]))),
            (r"\bafternoon\b", Some(Some(vec![(12, 17)]))),
            (r"\bnoon\b|\blunch\b", Some(Some(vec![(11, 14)]))),
            (r"\bmorning\b|\bbreakfast\b|rise and shine|new day", Some(Some(vec![(5, 11)]))),
        ];
        Re {
            rules: rules.into_iter().map(|(s, w)| (r(s), w)).collect(),
            noon12: r(r"\b12 noon\b"),
            ampm: r(r"\b(\d{1,2})(?::\d{2})?\s?(am|pm|a\.m\.|p\.m\.)"),
            inthe: r(r"\b(\d{1,2}) in the (morning|afternoon|evening|night)"),
            oclock: r(r"\b(\d{1,2}) o'clock"),
            weekend: r(r"\bweekend\b"),
            days: DAYS.iter().map(|d| r(&format!(r"\b{d}\b"))).collect(),
        }
    })
}

fn at(h: u32) -> (u32, u32) { (h % 24, (h + 1) % 24) }

pub fn when_of(en: &str) -> When {
    let r = re();
    let mut days = vec![];
    if r.weekend.is_match(en) { days.extend([0, 6]); }
    for (i, d) in r.days.iter().enumerate() { if d.is_match(en) { days.push(i as u32); } }
    let w = |ranges: Vec<(u32, u32)>| When::At { ranges, days: days.clone() };
    if r.noon12.is_match(en) { return w(vec![at(12)]); }
    if let Some(m) = r.ampm.captures(en) {
        let h: u32 = m[1].parse().unwrap_or(0);
        return w(vec![at(h % 12 + if m[2].to_lowercase().starts_with('p') { 12 } else { 0 })]);
    }
    if let Some(m) = r.inthe.captures(en) {
        let h = m[1].parse::<u32>().unwrap_or(0) % 12;
        let p = &m[2].to_lowercase();
        return w(vec![at(if p == "morning" || (p == "night" && h < 5) { h } else { h + 12 })]);
    }
    if let Some(m) = r.oclock.captures(en) { let h = m[1].parse::<u32>().unwrap_or(0) % 12; return w(vec![at(h), at(h + 12)]); }
    for (re, rule) in &r.rules {
        if re.is_match(en) {
            return match rule { None => When::Never, Some(Some(rg)) => w(rg.clone()), Some(None) => if days.is_empty() { When::Any } else { w(vec![(0, 24)]) } };
        }
    }
    if days.is_empty() { When::Any } else { w(vec![(0, 24)]) }
}

fn in_range((a, b): (u32, u32), h: u32) -> bool { if a <= b { h >= a && h < b } else { h >= a || h < b } }

/// weekday: 0 = Sunday (JS getDay).
pub fn fits(w: &When, hour: u32, weekday: u32) -> bool {
    match w {
        When::Any => true,
        When::Never => false,
        When::At { ranges, days } => ranges.iter().any(|&r| in_range(r, hour)) && (days.is_empty() || days.contains(&weekday)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_timefit_js() {
        assert_eq!(when_of("Good morning~"), When::At { ranges: vec![(5, 11)], days: vec![] });
        assert_eq!(when_of("Happy birthday!"), When::Never);
        assert_eq!(when_of("It's 3 PM already"), When::At { ranges: vec![(15, 16)], days: vec![] });
        assert_eq!(when_of("3 in the morning?!"), When::At { ranges: vec![(3, 4)], days: vec![] });
        assert_eq!(when_of("It's 12 o'clock"), When::At { ranges: vec![(0, 1), (12, 13)], days: vec![] });
        assert_eq!(when_of("Together, morning and night~"), When::Any);
        assert_eq!(when_of("Weekend at last"), When::At { ranges: vec![(0, 24)], days: vec![0, 6] });
        assert_eq!(when_of("Just a line"), When::Any);
        let late = when_of("Staying up so late again?");
        assert!(fits(&late, 23, 1) && fits(&late, 2, 1) && !fits(&late, 12, 1));
        assert!(!fits(&when_of("Good night"), 12, 3));
    }
}

/// Parity with timefit.js over the player's corpus: TIMEFIT_OUT=<file> writes "id\twhen" per line.
#[cfg(test)]
#[test]
#[ignore]
fn dump_corpus() {
    let rip = std::path::PathBuf::from(std::env::var("LILITH_RIP").unwrap());
    let mut out = String::new();
    for row in std::fs::read_to_string(rip.join("dialogue/corpus.jsonl")).unwrap().lines() {
        let v: serde_json::Value = serde_json::from_str(row).unwrap();
        let w = match when_of(v["en"].as_str().unwrap_or("")) { When::Any => "null".into(), When::Never => "never".into(),
            When::At { ranges, days } => format!("{ranges:?}{days:?}").replace(' ', "") };
        out += &format!("{}\t{w}\n", v["id"]);
    }
    std::fs::write(std::env::var("TIMEFIT_OUT").unwrap(), out).unwrap();
}
