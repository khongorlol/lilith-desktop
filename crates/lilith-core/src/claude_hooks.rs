//! claude.js: register the hook in ~/.claude/settings.json (merge-only, backup first, idempotent).
//! 2.0 registers lilith-hook.exe directly (no Node on PATH needed) and still strips 1.0.x `node lilith-hook.js` entries.
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const EVENTS: [&str; 5] = ["SessionStart", "UserPromptSubmit", "PreToolUse", "Notification", "Stop"];
/// Any hook command containing one of these is ours.
const MARKS: [&str; 2] = ["lilith-hook.js", "lilith-hook.exe"];

#[derive(Debug)]
pub enum HookError { BadPath(&'static str), BadPort, BadJson(serde_json::Error), Io(std::io::Error) }
impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            HookError::BadPath(m) => f.write_str(m),
            HookError::BadPort => f.write_str("Claude hook port must be an integer from 1 to 65535."),
            HookError::BadJson(e) => write!(f, "~/.claude/settings.json is not valid JSON, left alone: {e}"),
            HookError::Io(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for HookError {}
impl From<std::io::Error> for HookError { fn from(e: std::io::Error) -> Self { HookError::Io(e) } }

pub fn settings_path(home: &Path) -> PathBuf { home.join(".claude").join("settings.json") }

fn load(file: &Path) -> Result<Map<String, Value>, HookError> {
    if !file.exists() { return Ok(Map::new()); }
    match serde_json::from_str(&std::fs::read_to_string(file)?).map_err(HookError::BadJson)? {
        Value::Object(m) => Ok(m),
        _ => Err(HookError::BadPath("~/.claude/settings.json is not a JSON object, left alone.")),
    }
}

fn is_ours(h: &Value) -> bool {
    let cmd = match h.get("command") { Some(Value::String(s)) => s.clone(), Some(v) => v.to_string(), None => String::new() };
    MARKS.iter().any(|m| cmd.contains(m))
}

pub fn strip(mut s: Map<String, Value>) -> Map<String, Value> {
    if let Some(Value::Object(hooks)) = s.get_mut("hooks") {
        let keys: Vec<String> = hooks.keys().cloned().collect();
        for ev in keys {
            let Some(Value::Array(groups)) = hooks.get_mut(&ev) else { continue };
            for g in groups.iter_mut() {
                if let Some(obj) = g.as_object_mut() {
                    let kept: Vec<Value> = obj.get("hooks").and_then(Value::as_array).map(|a| a.iter().filter(|h| !is_ours(h)).cloned().collect()).unwrap_or_default();
                    obj.insert("hooks".into(), Value::Array(kept));
                }
            }
            groups.retain(|g| g.get("hooks").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
            if groups.is_empty() { hooks.shift_remove(&ev); }
        }
    }
    s
}

fn write(file: &Path, s: Map<String, Value>) -> Result<(), HookError> {
    let mut bak = file.as_os_str().to_owned();
    bak.push(".lilith-bak");
    if let Some(d) = file.parent() { std::fs::create_dir_all(d)?; }
    if file.exists() && !Path::new(&bak).exists() { std::fs::copy(file, &bak)?; }
    Ok(crate::write_json_atomic(file, &Value::Object(s))?)
}

/// Hook commands run through a shell: quoting keeps spaces, but these characters still expand inside quotes.
pub fn quoted_hook_path(hook: &Path) -> Result<String, HookError> {
    let s = hook.to_str().ok_or(HookError::BadPath("Claude hook path is not valid Unicode."))?;
    if s.is_empty() || s.chars().any(|c| (c as u32) < 0x20 || c == '\x7f' || "\"%$`!".contains(c)) {
        return Err(HookError::BadPath("Claude hook path contains unsupported shell characters. Use a path without quotes, control characters, %, $, ` or !."));
    }
    if !hook.is_absolute() { return Err(HookError::BadPath("Claude hook path must be absolute.")); }
    Ok(format!("\"{}\"", s.replace('\\', "/")))
}

pub fn hook_command(hook_exe: &Path, port: u32) -> Result<String, HookError> {
    if !(1..=65535).contains(&port) { return Err(HookError::BadPort); }
    Ok(format!("{} {port}", quoted_hook_path(hook_exe)?))
}

pub fn install(hook_exe: &Path, home: &Path, port: u32) -> Result<PathBuf, HookError> {
    let file = settings_path(home);
    let command = hook_command(hook_exe, port)?;   // reject before touching the file
    let mut s = strip(load(&file)?);
    let hooks = s.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() { *hooks = json!({}); }
    let hooks = hooks.as_object_mut().unwrap();
    for ev in EVENTS {
        let mut group = json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
        if ev == "PreToolUse" { group.as_object_mut().unwrap().insert("matcher".into(), "*".into()); }
        let list = hooks.entry(ev).or_insert_with(|| json!([]));
        if !list.is_array() { *list = json!([]); }
        list.as_array_mut().unwrap().push(group);
    }
    write(&file, s)?;
    Ok(file)
}

pub fn uninstall(home: &Path) -> Result<PathBuf, HookError> {
    let file = settings_path(home);
    if file.exists() { write(&file, strip(load(&file)?))?; }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_merge_only_and_idempotent() {
        let home = crate::temp_dir("hooks");
        let file = settings_path(&home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let user = json!({ "model": "opus", "hooks": {
            "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }, { "hooks": [{ "type": "command", "command": "node \"C:/x/lilith-hook.js\" 47824" }] }],
            "PostToolUse": [{ "matcher": "Edit", "hooks": [{ "type": "command", "command": "fmt" }] }] } });
        std::fs::write(&file, serde_json::to_string(&user).unwrap()).unwrap();
        let exe = home.join("Lilith Pet").join("lilith-hook.exe");
        install(&exe, &home, 47824).unwrap();
        install(&exe, &home, 47824).unwrap();
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(s["model"], "opus");
        assert_eq!(s["hooks"]["PostToolUse"], user["hooks"]["PostToolUse"], "others' hooks untouched");
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "user hook + one of ours, old node hook retired");
        assert_eq!(stop[0]["hooks"][0]["command"], "say done");
        let ours = stop[1]["hooks"][0]["command"].as_str().unwrap();
        assert!(ours.ends_with("lilith-hook.exe\" 47824") && ours.starts_with('"'), "{ours}");
        assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], "*");
        let bak: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude/settings.json.lilith-bak")).unwrap()).unwrap();
        assert_eq!(bak, user, "backup is the original");
        uninstall(&home).unwrap();
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(s["hooks"].as_object().unwrap().keys().collect::<Vec<_>>(), ["Stop", "PostToolUse"]);
        std::fs::write(&file, "{ broken").unwrap();
        assert!(matches!(install(&exe, &home, 47824), Err(HookError::BadJson(_))));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken", "bad JSON left alone");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn path_and_port_checks() {
        let base = std::env::temp_dir();
        assert!(quoted_hook_path(&base.join("a%b").join("lilith-hook.exe")).is_err());
        assert!(quoted_hook_path(Path::new("rel/lilith-hook.exe")).is_err());
        assert!(matches!(hook_command(&base.join("lilith-hook.exe"), 0), Err(HookError::BadPort)));
        assert!(matches!(hook_command(&base.join("lilith-hook.exe"), 70000), Err(HookError::BadPort)));
    }
}
