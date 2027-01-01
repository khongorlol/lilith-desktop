//! Claude Code Drive mode: Lilith owns a `claude -p` process and talks stream-json to it.
//!
//! Message shapes below follow the Agent SDK stream-json protocol as documented. They are NOT yet
//! checked against recordings from the user's machine: tests/fixtures/ holds the recordings once
//! scripts/record-cc-fixtures.ps1 has run (plan Phase 0), and `replay.rs` runs every *.jsonl there.
//! Anything unrecognised parses as `Event::Unknown` instead of failing, so a CLI update can't crash her.
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct DriveOpts {
    pub mcp_config: Option<PathBuf>,   // None until lilith-mcp exists
    pub system_prompt_file: PathBuf,
    pub resume: Option<String>,
}

/// Arguments after `claude`. Checked against `claude --help` 2.1.341 on the user's PC: `--permission-mode` has no
/// "default" there (acceptEdits, auto, bypassPermissions, manual, dontAsk, plan), so asking is "manual". Without
/// `--permission-prompt-tool stdio` it never sends can_use_tool and denies everything (probed on the PC, 2.1.341).
pub fn drive_args(o: &DriveOpts) -> Vec<String> {
    let mut a: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
        "--permission-mode", "manual", "--permission-prompts", "host", "--permission-prompt-tool", "stdio"].map(String::from).into();
    if let Some(m) = &o.mcp_config {
        a.push("--mcp-config".into());
        a.push(m.display().to_string());
    }
    a.push("--append-system-prompt-file".into());
    a.push(o.system_prompt_file.display().to_string());
    if let Some(id) = &o.resume {
        a.push("--resume".into());
        a.push(id.clone());
    }
    a
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    SystemInit { session_id: String, model: Option<String>, cwd: Option<String> },
    /// Streaming text (with --include-partial-messages).
    AssistantDelta { text: String },
    /// A whole assistant text block (also sent after the deltas).
    AssistantText { text: String },
    ToolUse { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, is_error: bool },
    PermissionRequest { request_id: String, tool_name: String, input: Value },
    Result { session_id: String, is_error: bool, cost_usd: Option<f64>, duration_ms: Option<u64>, text: Option<String> },
    Unknown(Value),
}

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).map(str::to_owned) }

/// One stdout line -> zero or more events (one assistant message can carry text and several tool uses).
pub fn parse_line(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return vec![] };
    let unknown = || vec![Event::Unknown(v.clone())];
    match v.get("type").and_then(Value::as_str) {
        Some("system") if v.get("subtype").and_then(Value::as_str) == Some("init") => vec![Event::SystemInit {
            session_id: s(&v, "session_id").unwrap_or_default(), model: s(&v, "model"), cwd: s(&v, "cwd") }],
        Some("stream_event") => {
            let d = &v["event"]["delta"];
            if v["event"]["type"] == "content_block_delta" && d["type"] == "text_delta" {
                vec![Event::AssistantDelta { text: s(d, "text").unwrap_or_default() }]
            } else { vec![] }   // message_start, block start/stop etc.: nothing for her to show
        }
        Some("assistant") => blocks(&v).filter_map(|b| match b["type"].as_str() {
            Some("text") => Some(Event::AssistantText { text: s(b, "text").unwrap_or_default() }),
            Some("tool_use") => Some(Event::ToolUse { id: s(b, "id").unwrap_or_default(), name: s(b, "name").unwrap_or_default(), input: b["input"].clone() }),
            _ => None,
        }).collect(),
        Some("user") => blocks(&v).filter(|b| b["type"] == "tool_result").map(|b| Event::ToolResult {
            tool_use_id: s(b, "tool_use_id").unwrap_or_default(), is_error: b["is_error"].as_bool().unwrap_or(false) }).collect(),
        Some("control_request") if v["request"]["subtype"] == "can_use_tool" => vec![Event::PermissionRequest {
            request_id: s(&v, "request_id").unwrap_or_default(), tool_name: s(&v["request"], "tool_name").unwrap_or_default(), input: v["request"]["input"].clone() }],
        Some("result") => vec![Event::Result {
            session_id: s(&v, "session_id").unwrap_or_default(), is_error: v["is_error"].as_bool().unwrap_or(false),
            cost_usd: v["total_cost_usd"].as_f64(), duration_ms: v["duration_ms"].as_u64(), text: s(&v, "result") }],
        _ => unknown(),
    }
}

fn blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["content"].as_array().into_iter().flatten()
}

/// A user turn for stdin (one line, newline-terminated).
pub fn user_turn(text: &str) -> String {
    json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": text }] } }).to_string() + "\n"
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decision { Allow, Deny }

/// Answer to a PermissionRequest. Timeout and kill switch both answer Deny.
pub fn permission_response(request_id: &str, d: Decision, input: &Value) -> String {
    let inner = match d {
        Decision::Allow => json!({ "behavior": "allow", "updatedInput": input }),
        Decision::Deny => json!({ "behavior": "deny", "message": "Denied in Lilith." }),
    };
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": inner } }).to_string() + "\n"
}

/// "Allow for this session" never covers Bash (plan section 4: Bash is never auto-approved).
pub fn may_remember(tool_name: &str) -> bool { tool_name != "Bash" }

/// Structured state Lilith's narration is allowed to use: tool, file basename, pass/fail, cost. Nothing else.
pub fn narration_fact(e: &Event) -> Option<String> {
    match e {
        Event::ToolUse { name, input, .. } => {
            let file = ["file_path", "notebook_path", "path"].iter().find_map(|k| input.get(*k).and_then(Value::as_str))
                .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_owned());
            Some(match file { Some(f) => format!("tool={name} file={f}"), None => format!("tool={name}") })
        }
        Event::ToolResult { is_error, .. } => Some(format!("tool_result={}", if *is_error { "fail" } else { "ok" })),
        Event::Result { is_error, cost_usd, .. } => Some(format!("finished={} cost_usd={}", if *is_error { "fail" } else { "ok" }, cost_usd.map_or("unknown".into(), |c| format!("{c:.4}")))),
        _ => None,
    }
}

/// One Drive turn as structured state for her narration (plan section 4): tools with only a file basename or a
/// short command, failures, cost and time. Claude's own words stay out of it (they go to the Claude panel).
#[derive(Default, Debug, Clone)]
pub struct TurnLog { pub tools: Vec<(String, String)>, pub errors: u32 }

impl TurnLog {
    pub fn tool(&mut self, name: &str, input: &Value) {
        let what = if let Some(p) = ["file_path", "notebook_path", "path"].iter().find_map(|k| input.get(*k).and_then(Value::as_str)) {
            p.rsplit(['/', '\\']).next().unwrap_or(p).to_owned()
        } else if let Some(c) = input.get("command").and_then(Value::as_str) {
            c.split_whitespace().next().unwrap_or("").chars().take(24).collect()
        } else { String::new() };
        self.tools.push((name.to_owned(), what));
    }
    /// The facts for the narration prompt.
    pub fn summary(&self, is_error: bool, cost_usd: Option<f64>, secs: f64) -> String {
        let mut t: Vec<String> = self.tools.iter().map(|(n, w)| if w.is_empty() { n.clone() } else { format!("{n} {w}") }).collect();
        t.dedup();
        if t.len() > 12 { let n = t.len() - 12; t.truncate(12); t.push(format!("and {n} more")); }
        format!("Claude Code finished a turn. Result: {}. Tools used: {}. Failed tool calls: {}. Time: {:.0} s.{}",
            if is_error { "error" } else { "success" }, if t.is_empty() { "none".into() } else { t.join(", ") }, self.errors, secs,
            cost_usd.map_or(String::new(), |c| format!(" Cost: ${c:.2}.")))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn turn_summary_has_only_facts() {
        let mut t = super::TurnLog::default();
        t.tool("Edit", &serde_json::json!({"file_path": "C:\\code\\app\\main.rs", "old_string": "secret"}));
        t.tool("Bash", &serde_json::json!({"command": "cargo test --workspace"}));
        t.errors = 1;
        let s = t.summary(false, Some(0.0412), 12.4);
        assert!(s.contains("Edit main.rs") && s.contains("Bash cargo") && s.contains("Failed tool calls: 1") && s.contains("$0.04"));
        assert!(!s.contains("secret") && !s.contains("code\\app"));
    }

    use super::*;

    #[test]
    fn args() {
        let a = drive_args(&DriveOpts { mcp_config: Some("C:/u/lilith-mcp.json".into()), system_prompt_file: "C:/u/lilith-cc.md".into(), resume: Some("abc".into()) });
        assert_eq!(a[..2], ["-p", "--input-format"]);
        assert!(a.windows(2).any(|w| w == ["--permission-prompts", "host"]));
        assert!(a.windows(2).any(|w| w == ["--permission-prompt-tool", "stdio"]), "else claude denies without asking");
        assert!(a.windows(2).any(|w| w == ["--permission-mode", "manual"]), "2.1.341 has no 'default' mode");
        assert_eq!(a[a.len() - 2..], ["--resume", "abc"]);
    }

    // Synthetic lines in the documented shape; replaced by recorded fixtures in tests/replay.rs.
    #[test]
    fn parses_documented_shapes() {
        assert_eq!(parse_line(r#"{"type":"system","subtype":"init","session_id":"s1","model":"m","cwd":"C:/p"}"#),
            [Event::SystemInit { session_id: "s1".into(), model: Some("m".into()), cwd: Some("C:/p".into()) }]);
        assert_eq!(parse_line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#),
            [Event::AssistantDelta { text: "Hi".into() }]);
        let ev = parse_line(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"},{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"C:\\p\\main.rs"}}]}}"#);
        assert_eq!(ev.len(), 2);
        assert_eq!(narration_fact(&ev[1]).unwrap(), "tool=Edit file=main.rs");
        assert_eq!(parse_line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"boom"}]}}"#),
            [Event::ToolResult { tool_use_id: "t1".into(), is_error: true }]);
        assert!(matches!(&parse_line(r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#)[0],
            Event::PermissionRequest { tool_name, .. } if tool_name == "Bash"));
        assert_eq!(parse_line(r#"{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.0123,"duration_ms":4200,"session_id":"s1","result":"done"}"#),
            [Event::Result { session_id: "s1".into(), is_error: false, cost_usd: Some(0.0123), duration_ms: Some(4200), text: Some("done".into()) }]);
        assert!(matches!(&parse_line(r#"{"type":"brand_new"}"#)[0], Event::Unknown(_)));
        assert!(parse_line("not json").is_empty());
    }

    #[test]
    fn stdin_lines() {
        let t: Value = serde_json::from_str(user_turn("hi\nthere").trim_end()).unwrap();
        assert_eq!(t["message"]["content"][0]["text"], "hi\nthere");
        assert!(!user_turn("a\nb").trim_end().contains('\n'), "one line");
        let r: Value = serde_json::from_str(&permission_response("r1", Decision::Deny, &Value::Null)).unwrap();
        assert_eq!(r["response"]["response"]["behavior"], "deny");
        assert!(!may_remember("Bash") && may_remember("Edit"));
    }
}
