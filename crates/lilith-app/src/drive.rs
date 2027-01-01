//! Claude Code Drive mode (plan section 4): Lilith owns a `claude -p` stream-json process. You talk to Claude
//! with "/cc ..." in the chat box (or Ctrl+Alt+K); its events drive her animations and bubble, permission prompts
//! ask you (a card; 2 minutes unanswered = deny), and nothing is ever approved on its own. Claude's raw output
//! goes to the Claude panel; lilith-mcp gives Claude her own tools (say, emote, ask, notify).
use lilith_cc::{drive_args, permission_response, user_turn, Decision, DriveOpts, Event};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;

pub enum DriveEv { Cc(Event), Exited }

pub struct Drive { child: Child, stdin: ChildStdin, pub dir: PathBuf }

/// claude.exe, else claude.cmd (npm installs), on PATH (Linux / macOS: claude).
fn find_claude() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let names = ["claude.exe", "claude.cmd"];
    #[cfg(not(windows))]
    let names = ["claude"];
    // an app started from the desktop often has a short PATH: the usual install folders too
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let extra = if cfg!(windows) { vec![] } else { vec![home.join(".local/bin"), home.join(".claude/local"), home.join(".npm-global/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()] };
    names.iter().find_map(|n| std::env::split_paths(&path).chain(extra.iter().cloned()).map(|d| d.join(n)).find(|p| p.is_file()))
}

/// Lilith's notes for Claude (appended to its system prompt).
const SYSTEM: &str = "You are being driven through Lilith, a desktop companion. The user types to you through her chat box \
and sees your replies in her speech bubble, so keep replies short and plain. Permission prompts reach the user as an Allow / Deny card. \
The lilith_* tools let you make her say a line, emote, ask the user a multiple-choice question, or get their attention.";

impl Drive {
    /// port: her hook receiver, which lilith-mcp (this exe with --mcp) reports to.
    pub fn start(dir: &Path, resume: Option<String>, port: u16, tx: Sender<DriveEv>) -> Result<Drive, String> {
        let exe = find_claude().ok_or("Claude Code (claude) is not on PATH")?;
        let prompt = crate::menu::dir().join("lilith-cc.md");
        std::fs::write(&prompt, SYSTEM).map_err(|e| e.to_string())?;
        let mcp = crate::menu::dir().join("lilith-mcp.json");
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let cfg = serde_json::json!({ "mcpServers": { "lilith": { "command": me.display().to_string(), "args": ["--mcp", port.to_string()] } } });
        std::fs::write(&mcp, cfg.to_string()).map_err(|e| e.to_string())?;
        let args = drive_args(&DriveOpts { mcp_config: Some(mcp), system_prompt_file: prompt, resume });
        let mut c = Command::new(&exe);
        c.args(&args).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }   // CREATE_NO_WINDOW
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let (out, err) = (child.stdout.take().ok_or("no stdout")?, child.stderr.take().ok_or("no stderr")?);
        std::thread::Builder::new().name("drive-out".into()).spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                for e in lilith_cc::parse_line(&line) { if tx.send(DriveEv::Cc(e)).is_err() { return; } }
            }
            let _ = tx.send(DriveEv::Exited);
        }).map_err(|e| e.to_string())?;
        std::thread::spawn(move || {   // stderr: logged only (never shown to the model)
            for line in BufReader::new(err).lines().map_while(Result::ok).take(200) { crate::log_line(&format!("claude stderr: {}", line.chars().take(300).collect::<String>())); }
        });
        Ok(Drive { child, stdin, dir: dir.to_owned() })
    }

    pub fn send(&mut self, text: &str) -> std::io::Result<()> { self.stdin.write_all(user_turn(text).as_bytes())?; self.stdin.flush() }

    pub fn answer(&mut self, request_id: &str, d: Decision, input: &serde_json::Value) {
        let _ = self.stdin.write_all(permission_response(request_id, d, input).as_bytes());
        let _ = self.stdin.flush();
    }

    /// Kill switch: the whole process tree (claude.cmd -> node).
    pub fn kill(&mut self) {
        #[cfg(windows)] {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &self.child.id().to_string()]).creation_flags(0x0800_0000).status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Drive { fn drop(&mut self) { self.kill(); } }

/// What the permission box shows: the tool and the exact command or path.
pub fn ask_text(tool: &str, input: &serde_json::Value) -> String {
    format!("Claude wants to use {tool}:\n{}", what(input).chars().take(1500).collect::<String>())
}

/// A tool call's exact command or path (else its whole input).
pub fn what(input: &serde_json::Value) -> String {
    ["command", "file_path", "notebook_path", "path", "url", "pattern"].iter().find_map(|k| input.get(*k).and_then(|v| v.as_str()))
        .map_or_else(|| input.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ask_shows_exact_command() {
        let t = super::ask_text("Bash", &serde_json::json!({"command": "rm -rf build", "description": "clean"}));
        assert!(t.contains("Bash") && t.contains("rm -rf build"));
    }
}
