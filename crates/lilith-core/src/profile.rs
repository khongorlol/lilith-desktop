//! profile.js: first-run profile (name / age / gender / birthday) validation and persona lines.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const GENDERS: &[(&str, &str, &str)] = &[
    ("male", "Boy", "he/him"), ("female", "Girl", "she/her"), ("nonbinary", "Non-binary", "they/them"), ("unsaid", "Rather not say", "they/them"),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Profile { pub name: String, pub age: Option<u32>, pub gender: String, pub birthday: Option<String> }

/// Game rule (PlayerNameRule): width 1..16, CJK/full-width characters count 2.
pub fn name_width(s: &str) -> usize {
    s.chars().map(|c| match c as u32 {
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 => 2,
        _ => 1,
    }).sum()
}

pub fn clean(p: &Value) -> Option<Profile> {
    let p = p.as_object()?;
    let raw = match p.get("name") { Some(Value::String(s)) => s.clone(), Some(Value::Null) | None => String::new(), Some(v) => v.to_string() };
    let name: String = raw.chars().filter(|c| !matches!(*c as u32, 0..=0x1f | 0x7f) && !"{}<>".contains(*c)).collect();
    let name = name.trim().to_owned();
    if name.is_empty() || name_width(&name) > 16 { return None; }
    let age = p.get("age").and_then(Value::as_f64).filter(|a| a.fract() == 0.0 && (1.0..=120.0).contains(a)).map(|a| a as u32);
    let gender = p.get("gender").and_then(Value::as_str).filter(|g| GENDERS.iter().any(|(k, ..)| k == g)).unwrap_or("unsaid").to_owned();
    let birthday = p.get("birthday").and_then(Value::as_str).filter(|b| {
        let bs = b.as_bytes();
        if bs.len() != 5 || bs[2] != b'-' || !bs.iter().enumerate().all(|(i, c)| i == 2 || c.is_ascii_digit()) { return false; }
        let (m, d): (u32, u32) = (b[..2].parse().unwrap(), b[3..].parse().unwrap());
        (1..=12).contains(&m) && (1..=31).contains(&d)
    }).map(str::to_owned);
    Some(Profile { name, age, gender, birthday })
}

pub fn persona_lines(p: Option<&Profile>) -> String {
    let Some(p) = p else { return String::new() };
    let pron = GENDERS.iter().find(|(k, ..)| *k == p.gender).map_or("they/them", |g| g.2);
    let mut out = format!("Their name is {0}; call them {0}. Pronouns: {pron}.", p.name);
    match p.age {
        Some(a) if a < 18 => out.push_str(&format!(" They are {a}, a minor: be a warm, wholesome older-friend figure. Never flirt, never romantic, nothing suggestive.")),
        Some(a) => out.push_str(&format!(" They are {a}.")),
        None => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn validation() {
        assert_eq!(name_width("Khongor"), 7);
        assert_eq!(name_width("莉莉丝"), 6);
        let p = clean(&json!({ "name": " <K>{x}\u{7}\n ", "age": 30, "gender": "robot", "birthday": "13-01" })).unwrap();
        assert_eq!(p, Profile { name: "Kx".into(), age: Some(30), gender: "unsaid".into(), birthday: None });
        assert!(clean(&json!({ "name": "莉".repeat(9) })).is_none(), "width 18");
        assert!(clean(&json!({ "name": "" })).is_none());
        assert_eq!(clean(&json!({ "name": "A", "age": 1.5, "birthday": "02-29" })).unwrap().age, None);
        assert_eq!(clean(&json!({ "name": "A", "birthday": "02-29" })).unwrap().birthday.as_deref(), Some("02-29"));
        let minor = clean(&json!({ "name": "A", "age": 15, "gender": "female" })).unwrap();
        assert!(persona_lines(Some(&minor)).contains("she/her") && persona_lines(Some(&minor)).contains("a minor"));
        assert_eq!(persona_lines(None), "");
    }
}
