//! lilith-mcp (plan section 4): a tiny MCP server over stdio that Drive-mode Claude talks to, so Claude can make her
//! say something, emote, ask you a question with choices, or notify you. `Lilith2.exe --mcp <port>` runs it; each
//! call goes to the running Lilith through her hook receiver as a "LilithMcp" event. Only Drive sessions get it.
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

pub const EMOTES: [&str; 4] = ["happy", "sad", "confuse", "magic"];   // rig::MOOD_ANIM

fn tools() -> Value {
    json!([
        { "name": "lilith_say", "description": "Lilith says a short line in her speech bubble (max 300 characters).",
          "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] } },
        { "name": "lilith_emote", "description": "Lilith plays an emotion animation.",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string", "enum": EMOTES } }, "required": ["name"] } },
        { "name": "lilith_ask", "description": "Lilith asks the user a question with 2 to 4 choices in her bubble and returns the choice (waits up to 2 minutes).",
          "inputSchema": { "type": "object", "properties": { "question": { "type": "string" }, "choices": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": 4 } }, "required": ["question", "choices"] } },
        { "name": "lilith_notify", "description": "Lilith gets the user's attention with a title and a short message.",
          "inputSchema": { "type": "object", "properties": { "title": { "type": "string" }, "body": { "type": "string" } }, "required": ["title", "body"] } },
    ])
}

fn text(t: &str, err: bool) -> Value { json!({ "content": [{ "type": "text", "text": t }], "isError": err }) }

/// One JSON-RPC request -> its response (None for notifications). `post` hands an event to Lilith; for lilith_ask it
/// returns the user's choice (None: no answer / Lilith not running).
pub fn respond(req: &Value, post: &mut dyn FnMut(Value) -> Result<Option<String>, String>) -> Option<Value> {
    let id = req.get("id")?.clone();
    let p = &req["params"];
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => json!({ "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": { "tools": {} },
            "serverInfo": { "name": "lilith", "version": env!("CARGO_PKG_VERSION") } }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let (name, a) = (p["name"].as_str().unwrap_or(""), &p["arguments"]);
            let s = |k: &str| a[k].as_str().unwrap_or("").chars().take(300).collect::<String>();
            let ev = match name {
                "lilith_say" if !s("text").is_empty() => Ok(json!({ "tool": "say", "text": s("text") })),
                "lilith_emote" if EMOTES.contains(&s("name").as_str()) => Ok(json!({ "tool": "emote", "name": s("name") })),
                "lilith_notify" if !s("title").is_empty() => Ok(json!({ "tool": "notify", "title": s("title"), "body": s("body") })),
                "lilith_ask" => {
                    let c: Vec<String> = a["choices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|c| c.chars().take(60).collect()).collect();
                    if s("question").is_empty() || !(2..=4).contains(&c.len()) { Err("lilith_ask needs a question and 2 to 4 choices".to_owned()) }
                    else { Ok(json!({ "tool": "ask", "question": s("question"), "choices": c })) }
                }
                "lilith_say" | "lilith_emote" | "lilith_notify" => Err(format!("{name}: missing or invalid arguments")),
                _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": format!("unknown tool {name}") } })),
            };
            match ev.and_then(|ev| post(ev)) {
                Ok(Some(choice)) => text(&choice, false),
                Ok(None) if name == "lilith_ask" => text("No answer within 2 minutes.", true),
                Ok(None) => text("ok", false),
                Err(e) => text(&e, true),
            }
        }
        m => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {m}") } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn post_event(port: u16, mut ev: Value) -> Result<Option<String>, String> {
    let ask = ev["tool"] == "ask";
    let listener = if ask { Some(TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?) } else { None };
    if let Some(l) = &listener { ev["reply_port"] = l.local_addr().map_err(|e| e.to_string())?.port().into(); }
    ev["hook_event_name"] = "LilithMcp".into();
    let body = ev.to_string();
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(800)).map_err(|_| "Lilith isn't running.".to_owned())?;
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    write!(s, "POST /event HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|e| e.to_string())?;
    let _ = s.read(&mut [0u8; 64]);
    let Some(l) = listener else { return Ok(None) };
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    let until = std::time::Instant::now() + Duration::from_secs(120);
    while std::time::Instant::now() < until {
        if let Ok((mut c, _)) = l.accept() {
            let _ = c.set_nonblocking(false);
            let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
            let mut a = String::new();
            let _ = c.take(256).read_to_string(&mut a);
            return Ok(Some(a.trim().to_owned()).filter(|a| !a.is_empty()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(None)
}

/// `--mcp <port>`: serve until Claude closes stdin.
pub fn serve(port: u16) {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(r) = respond(&req, &mut |ev| post_event(port, ev)) { let _ = writeln!(out, "{r}"); let _ = out.flush(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_calls_and_rejects() {
        let mut sent = vec![];
        let mut post = |ev: Value| { sent.push(ev.clone()); Ok(if ev["tool"] == "ask" { Some("Yes".to_owned()) } else { None }) };
        let r = respond(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }), &mut post).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(respond(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), &mut post).is_none());
        let r = respond(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), &mut post).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 4);
        let r = respond(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "lilith_ask", "arguments": { "question": "Ship it?", "choices": ["Yes", "No"] } } }), &mut post).unwrap();
        assert_eq!(r["result"]["content"][0]["text"], "Yes");
        let r = respond(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "lilith_emote", "arguments": { "name": "dance" } } }), &mut post).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = respond(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "lilith_say", "arguments": { "text": "hi" } } }), &mut post).unwrap();
        assert_eq!(r["result"]["content"][0]["text"], "ok");
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1], json!({ "tool": "say", "text": "hi" }));
    }
}
