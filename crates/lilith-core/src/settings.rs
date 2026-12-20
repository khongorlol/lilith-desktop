//! settings.js: persistent pet settings + pure window layout.
//! Settings stay a JSON object (not a struct) so keys this version doesn't know, written by 1.0.x
//! or a later 2.x, survive a load/save round trip: no data loss on upgrade.
use crate::js_round;
use serde_json::{json, Map, Value};
use std::path::Path;

pub type Settings = Map<String, Value>;

pub const SIZES: &[(&str, f64)] = &[("mini", 0.25), ("small", 0.45), ("medium", 0.65), ("large", 0.85)];
pub const ASPECT: f64 = 0.6;
pub const SIZE_MIN: f64 = 0.2;
pub const SIZE_MAX: f64 = 0.75;   // her window is 1.3 x her height: past ~0.77 it stops growing
pub const SIDE: f64 = 2.4;
pub const HEAD: f64 = 1.3;
pub const PEEK: f64 = 0.35;
pub const TUCK_W: f64 = 1.6;

/// (tag, label, game voice track)
pub const LANGS: &[(&str, &str, Option<&str>)] = &[
    ("en", "English", None), ("zh-CN", "简体中文", Some("cn")), ("zh-Hant", "繁體中文", Some("cn")), ("zh-HK", "粵語 (香港)", Some("cn")),
    ("ja", "日本語", Some("jp")), ("ko", "한국어", None), ("de", "Deutsch", None), ("fr", "Français", None), ("es-419", "Español", None),
    ("pt-BR", "Português (Brasil)", None), ("it", "Italiano", None), ("pl", "Polski", None), ("ru", "Русский", None),
    ("uk", "Українська", None), ("tr", "Türkçe", None), ("vi", "Tiếng Việt", None), ("th", "ไทย", None), ("id", "Bahasa Indonesia", None),
];

pub fn defaults() -> Settings {
    let Value::Object(m) = json!({ "aiSpeech": false, "aiSpeechDevice": "auto", "aiVoiceEn": 0, "aiVoiceZh": 43, "aiSpeechSpeed": 1,
        "display": "primary", "size": "small", "alwaysOnTop": true, "pos": null, "voice": "jp", "dayCycle": true, "profile": null,
        "lang": null, "listen": false, "quality": "auto", "appAware": true, "chatter": "normal", "clockClothes": true,
        "hideFullscreen": true, "claudeHook": true, "since": 0, "volume": 100, "sizeFrac": 0 }) else { unreachable!() };
    m
}

fn choices(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "aiSpeechDevice" => &["auto", "gpu", "cpu"],
        "size" => &["mini", "small", "medium", "large"],
        "quality" => &["auto", "high", "low"],
        "voice" => &["jp", "cn", "off"],
        "chatter" => &["chatty", "normal", "quiet"],
        _ => return None,
    })
}

/// OS locale ('en-US', 'zh-TW', 'pt-BR', 'mn'...) -> one of LANGS, English if the game has no match.
pub fn lang_from_locale(loc: &str) -> &'static str {
    let l = loc.to_lowercase();
    if l.starts_with("zh") {
        return if l.contains("hk") || l.contains("mo") { "zh-HK" } else if l.contains("tw") || l.contains("hant") { "zh-Hant" } else { "zh-CN" };
    }
    if l.starts_with("es") { return "es-419"; }
    if l.starts_with("pt") { return "pt-BR"; }
    let two: String = l.chars().take(2).collect();
    LANGS.iter().find(|(t, ..)| *t == two).map_or("en", |(t, ..)| t)
}

pub fn voice_for(lang: &str) -> Option<&'static str> {
    LANGS.iter().find(|(t, ..)| *t == lang).and_then(|(.., v)| *v)
}

/// Chinese/Japanese text always gets its own voice track; other languages use the voice you picked. 'off' wins.
pub fn effective_voice(s: &Settings) -> &'static str {
    let voice = s.get("voice").and_then(Value::as_str);
    if voice == Some("off") { return "off"; }
    s.get("lang").and_then(Value::as_str).and_then(voice_for).unwrap_or(if voice == Some("cn") { "cn" } else { "jp" })
}

/// A missing file = first run. A broken one is kept as settings.json.bad and she starts on defaults.
pub fn load(file: &Path) -> Settings {
    let Ok(raw) = std::fs::read_to_string(file) else { return defaults() };
    if let Ok(Value::Object(s)) = serde_json::from_str::<Value>(&raw) {
        let mut merged = defaults();
        merged.extend(s);
        return clean(merged);
    }
    let mut bad = file.as_os_str().to_owned();
    bad.push(".bad");
    let _ = std::fs::rename(file, bad);
    defaults()
}

/// JS `typeof` for the same-type check.
fn js_type(v: &Value) -> &'static str {
    match v {
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Null | Value::Array(_) | Value::Object(_) => "object",
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub fn clean(mut s: Settings) -> Settings {
    s.insert("aiSpeech".into(), false.into());   // AI speech is parked until its voice quality is approved again
    for (k, v) in defaults() {
        if k == "display" || v.is_null() { continue; }
        let cur = s.get(&k).unwrap_or(&Value::Null);
        let bad_choice = choices(&k).is_some_and(|c| !cur.as_str().is_some_and(|x| c.contains(&x)));
        if js_type(cur) != js_type(&v) || bad_choice { s.insert(k, v); }
    }
    s.insert("aiVoiceEn".into(), 0.into());
    s.insert("aiVoiceZh".into(), 43.into());
    if !s.get("aiSpeechSpeed").and_then(Value::as_f64).is_some_and(|x| [0.9, 1.0, 1.1].contains(&x)) {
        s.insert("aiSpeechSpeed".into(), 1.into());
    }
    if truthy(s.get("pos")) && !s["pos"].get("x").and_then(Value::as_f64).is_some_and(f64::is_finite) {
        s.insert("pos".into(), Value::Null);
    }
    if truthy(s.get("profile")) && !matches!(s["profile"], Value::Object(_) | Value::Array(_)) {
        s.insert("profile".into(), Value::Null);
    }
    if let Some(l) = s.get("lang").filter(|v| !v.is_null()) {
        if !l.as_str().is_some_and(|l| LANGS.iter().any(|(t, ..)| *t == l)) { s.insert("lang".into(), Value::Null); }
    }
    s
}

pub fn save(file: &Path, s: &Settings) -> std::io::Result<()> {
    crate::write_json_atomic(file, &Value::Object(s.clone()))
}

// ---- layout (DIP, Electron's Display shape) ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 }

#[derive(Clone, Debug, PartialEq)]
pub struct Display { pub id: String, pub bounds: Rect, pub work_area: Rect, pub scale_factor: f64, pub size: (f64, f64) }

fn pixels(d: &Display) -> f64 { d.size.0 * d.size.1 * d.scale_factor * d.scale_factor }

/// choice: "primary" | "largest" | a display id.
pub fn pick_display<'a>(displays: &'a [Display], primary_id: &str, choice: &str) -> &'a Display {
    let primary = displays.iter().find(|d| d.id == primary_id).unwrap_or(&displays[0]);
    match choice {
        "largest" => displays.iter().fold(&displays[0], |a, b| if pixels(b) > pixels(a) { b } else { a }),
        "primary" => primary,
        id => displays.iter().find(|d| d.id == id).unwrap_or(primary),
    }
}

/// Keep the whole ordinary window on-screen; tuck_bounds is the intentional exception.
pub fn clamp_x(x: f64, width: f64, wa: &Rect) -> f64 {
    let left = wa.x;
    let right = left.max(wa.x + wa.width - width);
    js_round((if x.is_finite() { x } else { left }).max(left).min(right))
}

/// settings.display as a string id ('primary', 'largest', or a number written by 1.0.x).
pub fn display_choice(s: &Settings) -> String {
    match s.get("display") {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => "primary".into(),
    }
}

pub fn layout<'a>(displays: &'a [Display], primary_id: &str, s: &Settings) -> (&'a Display, Rect) {
    let d = pick_display(displays, primary_id, &display_choice(s));
    let wa = d.work_area;
    let preset = s.get("size").and_then(Value::as_str).and_then(|k| SIZES.iter().find(|(n, _)| *n == k)).map_or(0.45, |(_, f)| *f);
    // sizeFrac: the scroll wheel's continuous size (fraction of the work-area height); 0 = the preset
    let frac = s.get("sizeFrac").and_then(Value::as_f64).filter(|f| (SIZE_MIN..=SIZE_MAX).contains(f)).unwrap_or(preset);
    let her = js_round(wa.height * frac);
    let h = js_round(her * HEAD).min(wa.height);
    let w = js_round(her * ASPECT * SIDE).min(wa.width);
    let mut x = wa.x + wa.width - w + (w - w / SIDE) / 2.0 - 20.0;
    let y = wa.y + wa.height - h;
    if let Some(pos) = s.get("pos").and_then(Value::as_object) {
        let same = match pos.get("display") { Some(Value::String(v)) => *v == d.id, Some(Value::Number(n)) => n.to_string() == d.id, _ => false };
        if same { x = pos.get("x").and_then(Value::as_f64).unwrap_or(f64::NAN); }
    }
    (d, Rect { x: clamp_x(x, w, &wa), y: js_round(y), width: w, height: h })
}

/// Tuck: slide most of her off a screen edge with no neighbouring monitor. cx: her centre x before tucking.
pub fn tuck_bounds(displays: &[Display], d: &Display, h: f64, cx: f64) -> Rect {
    let w = h / HEAD * ASPECT;
    let wa = d.work_area;
    let mid_y = wa.y + wa.height / 2.0;
    let has_neighbour = |x: f64| displays.iter().any(|o| o.id != d.id && x >= o.bounds.x && x < o.bounds.x + o.bounds.width && mid_y >= o.bounds.y && mid_y < o.bounds.y + o.bounds.height);
    // shortcut: if both sides have a monitor, she peeks out onto the right-hand one; fine for 2-screen setups
    let left_free = !has_neighbour(d.bounds.x - 1.0);
    let right_free = !has_neighbour(d.bounds.x + d.bounds.width + 1.0);
    let left = left_free && (cx < wa.x + wa.width / 2.0 || !right_free);
    let big_w = js_round(w * TUCK_W);
    let centre = if left { wa.x - (0.5 - PEEK) * w } else { wa.x + wa.width + (0.5 - PEEK) * w };
    Rect { x: js_round(centre - big_w / 2.0), y: wa.y + wa.height - h, width: big_w, height: h }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WinRect { pub id: u64, pub x: f64, pub y: f64, pub w: f64, pub h: f64, pub max: bool }

/// Gravity target: the nearest visible title bar under her feet, else the floor. wins: front to back.
pub fn landing(wins: &[WinRect], foot_x: f64, feet_y: f64, floor_y: f64) -> (f64, Option<u64>) {
    let mut best = (floor_y, None);
    for (i, r) in wins.iter().enumerate() {
        if r.max || foot_x < r.x + 24.0 || foot_x > r.x + r.w - 24.0 { continue; }
        if r.y < feet_y - 4.0 || r.y >= best.0 { continue; }
        let covered = wins[..i].iter().any(|f| foot_x >= f.x && foot_x <= f.x + f.w && r.y + 2.0 >= f.y && r.y + 2.0 <= f.y + f.h);
        if !covered { best = (r.y, Some(r.id)); }
    }
    best
}

pub fn display_label(d: &Display, i: usize, primary_id: &str) -> String {
    let px = format!("{}×{}", js_round(d.size.0 * d.scale_factor), js_round(d.size.1 * d.scale_factor));
    let scale = if d.scale_factor != 1.0 { format!(" @{}%", js_round(d.scale_factor * 100.0)) } else { String::new() };
    format!("Screen {}: {px}{scale}{}", i + 1, if d.id == primary_id { " (primary)" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_self_check_from_settings_js() {
        let dir = crate::temp_dir("set");
        let f = dir.join("settings.json");
        assert_eq!(load(&f), defaults(), "missing file: defaults");
        std::fs::write(&f, r#"{"size": "large", "voice": "cn", "dayC"#).unwrap();
        assert_eq!(load(&f), defaults());
        assert!(dir.join("settings.json.bad").exists(), "broken file kept aside");
        std::fs::write(&f, "null").unwrap();
        assert_eq!(load(&f), defaults());
        std::fs::write(&f, r#"{"size":"huge","voice":7,"dayCycle":"yes","quality":"low","lang":"xx","pos":5,"display":12345,"profile":{"name":"K"},"gameDir":"D:\\G"}"#).unwrap();
        let s = load(&f);
        assert_eq!(
            [&s["size"], &s["voice"], &s["dayCycle"], &s["quality"], &s["lang"], &s["pos"], &s["display"], &s["profile"]["name"]],
            [&json!("small"), &json!("jp"), &json!(true), &json!("low"), &Value::Null, &Value::Null, &json!(12345), &json!("K")]
        );
        assert_eq!(s["gameDir"], "D:\\G", "unknown keys survive");
        save(&f, &s).unwrap();
        assert_eq!(load(&f), s, "round trip");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn langs_and_voice() {
        assert_eq!(["en-US", "zh-TW", "zh-HK", "zh", "pt-PT", "es-MX", "mn", "ja-JP"].map(lang_from_locale),
            ["en", "zh-Hant", "zh-HK", "zh-CN", "pt-BR", "es-419", "en", "ja"]);
        let mut s = defaults();
        s.insert("lang".into(), "de".into());
        s.insert("voice".into(), "cn".into());
        assert_eq!(effective_voice(&s), "cn");
        s.insert("lang".into(), "ja".into());
        assert_eq!(effective_voice(&s), "jp", "Japanese text never gets Chinese audio");
        s.insert("voice".into(), "off".into());
        assert_eq!(effective_voice(&s), "off");
    }

    fn disp(id: &str, x: f64, w: f64, h: f64, scale: f64) -> Display {
        Display { id: id.into(), bounds: Rect { x, y: 0.0, width: w, height: h }, work_area: Rect { x, y: 0.0, width: w, height: h - 40.0 }, scale_factor: scale, size: (w, h) }
    }

    #[test]
    fn layout_tuck_landing() {
        let ds = [disp("1", 0.0, 1920.0, 1080.0, 1.0), disp("2", 1920.0, 2560.0, 1440.0, 1.5)];
        assert_eq!(pick_display(&ds, "1", "largest").id, "2");
        assert_eq!(pick_display(&ds, "1", "9").id, "1");
        let mut s = defaults();
        let (d, b) = layout(&ds, "1", &s);
        assert_eq!(d.id, "1");
        assert_eq!((b.height, b.width, b.y), (608.0, 674.0, 432.0));   // her = round(1040*0.45) = 468
        assert_eq!(b.x + b.width, 1920.0, "clamped on-screen");
        s.insert("pos".into(), json!({ "display": 1, "x": 100 }));
        assert_eq!(layout(&ds, "1", &s).1.x, 100.0, "remembered position per display (1.0.x numeric id)");
        // expected values from settings.js tuckBounds on the same displays
        assert_eq!(tuck_bounds(&ds, &ds[0], 608.0, 1800.0), Rect { x: -267.0, y: 432.0, width: 449.0, height: 608.0 }, "right side has a monitor: tucks left");
        assert_eq!(tuck_bounds(&ds, &ds[1], 608.0, 1950.0), Rect { x: 4298.0, y: 792.0, width: 449.0, height: 608.0 }, "left side has a monitor: tucks right");
        assert_eq!(b.x, 1246.0, "same as settings.js layout");
        let wins = [WinRect { id: 1, x: 0.0, y: 300.0, w: 500.0, h: 400.0, max: false }, WinRect { id: 2, x: 0.0, y: 200.0, w: 800.0, h: 600.0, max: false }];
        assert_eq!(landing(&wins, 600.0, 100.0, 1040.0), (200.0, Some(2)));
        assert_eq!(landing(&wins, 100.0, 100.0, 1040.0), (200.0, Some(2)), "nearest title bar");
        assert_eq!(landing(&wins[..1], 100.0, 350.0, 1040.0), (1040.0, None), "above her feet: floor");
        assert_eq!(display_label(&ds[1], 1, "1"), "Screen 2: 3840×2160 @150%");
    }
}
