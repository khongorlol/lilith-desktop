//! Chat with Ollama (ollama.js + main.js speak/buildPersona): model pick and streaming /api/chat over plain
//! HTTP/1.1 on std (no HTTP crate for one localhost call). The reply streams back to the render thread.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const RECOMMENDED_MODEL: &str = "llama3.2:latest";

/// Error: her line, and what a click on the bubble does (main.js notice action), if anything.
pub enum ChatEv { Start, Token(String), End(String), Error(String, Option<String>) }

/// LILITH_OLLAMA (http://host:port), else 127.0.0.1:11434.
fn base() -> (String, u16) {
    let b = std::env::var("LILITH_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let hp = b.trim_start_matches("http://").trim_end_matches('/');
    match hp.rsplit_once(':') { Some((h, p)) => (h.to_owned(), p.parse().unwrap_or(11434)), None => (hp.to_owned(), 80) }
}

/// Decodes `Transfer-Encoding: chunked`.
struct Chunked<R> { r: R, left: usize, done: bool }
impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done { return Ok(0); }
        if self.left == 0 {
            let mut line = String::new();
            self.r.read_line(&mut line)?;
            if line.trim().is_empty() { line.clear(); self.r.read_line(&mut line)?; }   // CRLF after the previous chunk
            self.left = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).map_err(|_| std::io::Error::other("bad chunk"))?;
            if self.left == 0 { self.done = true; return Ok(0); }
        }
        let k = buf.len().min(self.left);
        let n = self.r.read(&mut buf[..k])?;
        self.left -= n;
        Ok(n)
    }
}

/// One request; the body reader is chunk-decoded when the server streams.
fn request(method: &str, path: &str, body: Option<&str>, timeout: Duration) -> Result<(u16, Box<dyn BufRead>), String> {
    let (host, port) = base();
    let addr = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)).map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(120))).ok();
    let body = body.unwrap_or("");
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("bad response")?;
    let mut chunked = false;
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 || line.trim().is_empty() { break; }
        let l = line.to_ascii_lowercase();
        if l.starts_with("transfer-encoding:") && l.contains("chunked") { chunked = true; }
    }
    Ok((status, if chunked { Box::new(BufReader::new(Chunked { r, left: 0, done: false })) } else { Box::new(r) }))
}

pub fn ping() -> bool { request("GET", "/api/tags", None, Duration::from_millis(1500)).is_ok_and(|(s, _)| s == 200) }

/// ollama.js pickModel: LILITH_MODEL, else one named lilith, else llama3.2, else the first chat model.
pub fn pick_model() -> Result<String, String> {
    let (status, mut r) = request("GET", "/api/tags", None, Duration::from_secs(3))?;
    if status != 200 { return Err(format!("Ollama /api/tags {status}")); }
    let mut s = String::new();
    r.read_to_string(&mut s).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    let names: Vec<String> = v["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect();
    if let Ok(want) = std::env::var("LILITH_MODEL") {
        let full = if want.contains(':') { want.clone() } else { format!("{want}:latest") };
        return if names.iter().any(|n| *n == want || *n == full) { Ok(want) } else { Err(format!("Configured model not found: {want}")) };
    }
    let chat: Vec<&String> = names.iter().filter(|n| !n.to_lowercase().contains("embed")).collect();
    if chat.is_empty() { return Err(format!("Ollama has no models for chat. Run: ollama pull {RECOMMENDED_MODEL}")); }
    Ok(chat.iter().find(|n| n.to_lowercase().contains("lilith")).or_else(|| chat.iter().find(|n| **n == RECOMMENDED_MODEL)).unwrap_or(&chat[0]).to_string())
}

/// Streams /api/chat (NDJSON); on_token per piece; returns the whole reply.
pub fn chat(model: &str, messages: &[Value], mut on_token: impl FnMut(&str)) -> Result<String, String> {
    let body = json!({ "model": model, "messages": messages, "stream": true, "keep_alive": "30m", "options": { "temperature": 0.8, "num_predict": 200 } }).to_string();
    let (status, r) = request("POST", "/api/chat", Some(&body), Duration::from_secs(3))?;
    if status != 200 { let mut e = String::new(); let mut r = r; let _ = r.read_to_string(&mut e); return Err(format!("Ollama /api/chat {status}: {e}")); }
    let mut full = String::new();
    for line in r.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() { continue; }
        let j: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(e) = j["error"].as_str() { return Err(e.to_owned()); }
        if let Some(t) = j["message"]["content"].as_str().filter(|t| !t.is_empty()) { full.push_str(t); on_token(t); }
    }
    Ok(full)
}

/// Start `ollama serve` in the background (ollama.js launch). Err: not installed.
pub fn launch() -> std::io::Result<()> {
    let local = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Programs").join("Ollama").join("ollama.exe")).filter(|p| p.exists());
    let mut c = std::process::Command::new(local.map_or_else(|| std::path::PathBuf::from("ollama"), |p| p));
    c.arg("serve").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }   // CREATE_NO_WINDOW
    c.spawn().map(|_| ())
}

/// main.js buildPersona: who she is, her language, the profile, and 30 of her own lines as style examples.
pub fn persona(user: &str, lang_name: &str, profile_lines: &str, lines: &[String]) -> String {
    let ok = |l: &&String| { let n = l.chars().count(); n > 15 && n < 110 && !l.replace("{player_name}", "").replace("{player}", "").contains('{') };
    let mut ex: Vec<&String> = lines.iter().filter(ok).collect();
    let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    for i in (1..ex.len()).rev() { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; ex.swap(i, (seed % (i as u64 + 1)) as usize); }
    let ex: Vec<String> = ex.into_iter().take(30).map(|l| format!("- {}", l.replace("{player_name}", user).replace("{player}", user))).collect();
    let visitor = if user.to_lowercase() != "visitor" { " Do not replace it with \"Visitor\" or invent another name." } else { "" };
    format!("You are Lilith from \"The NOexistenceN of you AND me\", living on {user}'s desktop as a small companion next to their work.
When addressing the person by name, use their saved preferred name: {}.{visitor}
Speak exactly like her: playful, teasing, warm, a little lonely; often calls herself \"Lilith\" in third person; may end lines with \"~\".
Always reply in {lang_name}, never mix languages. Reply in 1-3 short sentences. No emojis, no *actions*, no lists, never mention being an AI or a model.
The game dialogue examples below are style references, not evidence of current events or things you have observed.
{profile_lines}
Lines Lilith has said (match this voice):
{}", serde_json::to_string(user).unwrap_or_default(), ex.join("\n"))
}

struct TurnTx(u64, Sender<(u64, ChatEv)>);
impl TurnTx { fn send(&self, e: ChatEv) -> Result<(), std::sync::mpsc::SendError<(u64, ChatEv)>> { self.1.send((self.0, e)) } }

/// main.js MODEL_SETUP_URL, as a bubble action.
const MODEL_SETUP_URL: &str = "open:https://github.com/khongorlol/lilith-desktop#give-lilith-a-chat-model";

/// One reply on a worker thread: wake Ollama if needed, pick the model once, stream into tx.
pub fn spawn(turn: u64, messages: Vec<Value>, model: std::sync::Arc<std::sync::Mutex<Option<String>>>, lang: String, tx: Sender<(u64, ChatEv)>) {
    std::thread::spawn(move || {
        let tx = TurnTx(turn, tx);
        let tr = |k: &str, v: &[(&str, &str)]| lilith_life::i18n::t(&lang, k, v);
        if !ping() {
            let _ = tx.send(ChatEv::Error(tr("ollama.waking", &[]), None));
            if launch().is_err() { let _ = tx.send(ChatEv::Error(tr("ollama.missing", &[]), Some("open:https://ollama.com/download".into()))); return; }
            if !(0..20).any(|_| { std::thread::sleep(Duration::from_millis(500)); ping() }) { let _ = tx.send(ChatEv::Error(tr("ollama.noWake", &[]), Some("dismiss".into()))); return; }
        }
        let m = model.lock().unwrap().clone();
        let m = match m.map_or_else(pick_model, Ok) {
            Ok(m) => { *model.lock().unwrap() = Some(m.clone()); m }
            Err(e) if e.contains("no models") => { let _ = tx.send(ChatEv::Error(tr("ollama.noModel", &[("cmd", &format!("ollama pull {RECOMMENDED_MODEL}"))]), Some(format!("copy:ollama pull {RECOMMENDED_MODEL}")))); return; }
            Err(e) => { crate::log_line(&format!("ollama {e}")); let _ = tx.send(ChatEv::Error(tr("ollama.modelSetup", &[]), Some(MODEL_SETUP_URL.into()))); return; }
        };
        let _ = tx.send(ChatEv::Start);
        match chat(&m, &messages, |t| { let _ = tx.send(ChatEv::Token(t.to_owned())); }) {
            Ok(full) => { let _ = tx.send(ChatEv::End(full)); }
            Err(e) => {
                crate::log_line(&format!("ollama {e}"));
                if e.contains("not found") { *model.lock().unwrap() = None; let _ = tx.send(ChatEv::Error(tr("ollama.modelGone", &[("m", &m)]), None)); }
                else { let _ = tx.send(ChatEv::Error(tr("ollama.lost", &[("e", &e)]), None)); }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn chunked_decodes_ndjson() {
        let line = "{\"message\":{\"content\":\"Hi\"}}\n";
        let raw = format!("{:x}\r\n{line}\r\n0\r\n\r\n", line.len());
        let mut s = String::new();
        Chunked { r: BufReader::new(Cursor::new(raw.as_bytes())), left: 0, done: false }.read_to_string(&mut s).unwrap();
        assert_eq!(s, "{\"message\":{\"content\":\"Hi\"}}\n");
    }

    #[test]
    fn persona_names_and_examples() {
        let lines = vec!["Hello {player_name}, Lilith missed you~".to_string(), "tiny".into(), "Has a {years} placeholder in it".into()];
        let p = persona("Mira", "English", "", &lines);
        assert!(p.contains("preferred name: \"Mira\"."));
        assert!(p.contains("- Hello Mira, Lilith missed you~"));
        assert!(!p.contains("tiny") && !p.contains("{years}"));
    }
}
