//! slim.js: whitelist bounded text fields of a Claude Code hook event; drop file contents, diffs and transcripts.
//! Used by lilith-hook before sending and by the receiver again on arrival.
use crate::{js_slice_utf16, utf16_len};
use serde_json::{Map, Value};

pub const LIMITS: &[(&str, usize)] = &[
    ("hook_event_name", 80), ("session_id", 128), ("cwd", 4096), ("tool_name", 80), ("prompt", 300),
    ("message", 2000), ("notification_type", 80), ("last_assistant_message", 4000), ("source", 80), ("reason", 500),
];
// lilith-mcp's own events (hook_event_name "LilithMcp"): what Claude asked her to say, emote, notify or ask
const MCP_LIMITS: &[(&str, usize)] = &[("tool", 20), ("text", 300), ("name", 40), ("title", 300), ("body", 300), ("question", 300)];
const INPUT_LIMITS: &[(&str, usize)] = &[("command", 200), ("pattern", 120), ("description", 200)];

/// JS `cut`: over `n` UTF-16 units -> first `n` + '…'.
pub fn cut(s: &str, n: usize) -> String {
    if utf16_len(s) > n { format!("{}…", js_slice_utf16(s, n)) } else { s.to_owned() }
}

pub fn slim(evt: &Value) -> Value {
    let mut out = Map::new();
    let Some(evt) = evt.as_object() else { return Value::Object(out) };
    for &(key, limit) in LIMITS {
        if let Some(s) = evt.get(key).and_then(Value::as_str) {
            out.insert(key.into(), cut(s, limit).into());
        }
    }
    if let Some(t) = evt.get("tool_input").and_then(Value::as_object) {
        let mut input = Map::new();
        if let Some(f) = ["file_path", "notebook_path", "path"].iter().find_map(|k| t.get(*k).and_then(Value::as_str)) {
            input.insert("file_path".into(), cut(f, 4096).into());
        }
        for &(key, limit) in INPUT_LIMITS {
            if let Some(s) = t.get(key).and_then(Value::as_str) {
                input.insert(key.into(), cut(s, limit).into());
            }
        }
        out.insert("tool_input".into(), Value::Object(input));
    }
    if evt.get("hook_event_name").and_then(Value::as_str) == Some("LilithMcp") {
        for &(key, limit) in MCP_LIMITS {
            if let Some(s) = evt.get(key).and_then(Value::as_str) { out.insert(key.into(), cut(s, limit).into()); }
        }
        if let Some(c) = evt.get("choices").and_then(Value::as_array) {
            out.insert("choices".into(), c.iter().filter_map(Value::as_str).take(4).map(|s| Value::from(cut(s, 60))).collect());
        }
        if let Some(p) = evt.get("reply_port").and_then(Value::as_u64).filter(|p| *p <= 65535) { out.insert("reply_port".into(), p.into()); }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_only_bounded_fields() {
        let e = json!({ "hook_event_name": "PreToolUse", "tool_name": "Edit", "transcript_path": "/x",
            "tool_input": { "notebook_path": "/a.ipynb", "old_string": "secret", "command": "x".repeat(250) },
            "prompt": "p".repeat(301), "session_id": 5 });
        let s = slim(&e);
        assert_eq!(s["hook_event_name"], "PreToolUse");
        assert!(s.get("transcript_path").is_none() && s.get("session_id").is_none());
        assert_eq!(s["tool_input"]["file_path"], "/a.ipynb");
        assert!(s["tool_input"].get("old_string").is_none());
        assert_eq!(s["tool_input"]["command"].as_str().unwrap(), format!("{}…", "x".repeat(200)));
        assert_eq!(utf16_len(s["prompt"].as_str().unwrap()), 301);
        assert_eq!(slim(&json!([1])), json!({}));
        assert_eq!(slim(&json!({ "tool_input": [1] })), json!({}));
        // her MCP fields pass only on LilithMcp events
        let m = json!({ "hook_event_name": "LilithMcp", "tool": "ask", "question": "q", "choices": ["a", "b", 3], "reply_port": 5000, "transcript_path": "/x" });
        assert_eq!(slim(&m), json!({ "hook_event_name": "LilithMcp", "tool": "ask", "question": "q", "choices": ["a", "b"], "reply_port": 5000 }));
        assert!(slim(&json!({ "hook_event_name": "Stop", "text": "t" })).get("text").is_none());
    }
}
