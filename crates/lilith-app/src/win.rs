//! Win32 shell. Two threads so dragging never waits for vsync:
//! - UI thread: owns the window, pumps messages, forwards button presses and menu picks.
//! - Render thread: pet behaviour, Spine update + draw + Present(vsync); moves the window while dragged (once per
//!   frame, right before drawing), runs the fall, and tells the UI thread when the cursor enters/leaves her pixels.
use crate::{gfx::Gfx, motion, pet, rig};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_APP_HOVER: u32 = WM_APP + 1;
const WM_APP_FATAL: u32 = WM_APP + 2;
const WM_APP_CARD: u32 = WM_APP + 5;
const WM_APP_PANEL: u32 = WM_APP + 6;
const WM_APP_FOLLOW: u32 = WM_APP + 7;   // render thread -> UI: she is scaling, move the bar / pill with her head
const HOTKEY_TUCK: i32 = 1;
const HOTKEY_TALK: i32 = 2;
const HOTKEY_CLAUDE: i32 = 3;
const TUCK_FADE: f64 = 0.25;   // s: fade out, move the window at TUCK_MOVE, fade back in
const TUCK_MOVE: f64 = 0.42;

/// State shared between the UI and render threads (physical pixels).
struct Shared {
    size_req: AtomicBool,   // a new size in the settings: the render thread animates to it
    hwnd: AtomicU32,   // HWND fits 32 bits on Win64 (handles are 32-bit significant)
    win_x: AtomicI32,
    win_y: AtomicI32,
    dragging: AtomicBool,
    grab_x: AtomicI32,      // cursor offset inside the window while dragging
    grab_y: AtomicI32,
    input: Mutex<Vec<pet::Input>>,   // UI thread -> render thread: presses, releases, menu picks
    quit: AtomicBool,
    hover: AtomicBool,
    tucked: AtomicBool,
    pajamas: AtomicBool,
    reload: AtomicBool,
    chat_in: Mutex<Vec<String>>,
    card: Mutex<Option<pet::opening::CardReq>>,
    /// Files Claude worked on (newest first, edited?) and its last working folder (main.js noteFile / lastCwd).
    files: Mutex<(Vec<(String, bool)>, String)>,
    say: Mutex<Vec<(String, Option<String>)>>,   // her UI lines, with a bubble click action
    driving: AtomicBool,     // a Drive-mode Claude process is running
    stop_drive: AtomicBool,  // kill switch from the menu   // lines typed in the chat box
    hooks: Mutex<std::sync::mpsc::Receiver<serde_json::Value>>,   // Claude Code hook events from the receiver thread   // size / screen / quality changed: the render thread starts over at the new window size
    work_area: Mutex<RECT>,
    error: Mutex<Option<String>>,
    music: crate::music::Now,   // Spotify's now playing, from its watcher thread
    /// Drive transcript for the Claude panel: (everything, not yet shown).
    panel: Mutex<(String, String)>,
    head_y: AtomicI32,   // top of her hair, window px (the right-click bar sits above it)
}

static QUALITY: AtomicI32 = AtomicI32::new(0);
static BUBBLE_HOVER: AtomicBool = AtomicBool::new(false);   // cursor over a bubble whose chip list scrolls
static BUBBLE_TOP: AtomicI32 = AtomicI32::new(i32::MAX);   // screen y of her speech bubble's top, physical px (MAX = none)
static BUBBLE_WHEEL: AtomicI32 = AtomicI32::new(0);   // wheel notches for that list, taken by the render thread
static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
fn shared() -> &'static Arc<Shared> { SHARED.get().unwrap() }

thread_local! {
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WHEEL: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };   // wheel delta not yet a whole notch (touchpads)
}

pub fn fatal(msg: &str) {
    let text: Vec<u16> = format!("{msg}\0").encode_utf16().collect();
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Lilith"), MB_ICONERROR) };
}

pub fn log_line(line: &str) { log(line) }

fn log(line: &str) {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("LilithRust")) {
        let _ = std::fs::create_dir_all(&dir);
        let mut log = lilith_core::stability::Logger::new(dir.join("lilith.log"), 1 << 20, 60000, || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64));
        log.log(line);
    }
}

struct Monitor { rect: RECT, work: RECT, scale: f64, primary: bool }

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let v = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(h, &mut mi) }.as_bool() {
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
            v.push(Monitor { rect: mi.rcMonitor, work: mi.rcWork, scale: dx as f64 / 96.0, primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0 });
        }
        TRUE
    }
    let mut v: Vec<Monitor> = vec![];
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Monitors as lilith-core Displays (DIP rects; id = index into the monitor list).
fn displays() -> (Vec<Monitor>, Vec<lilith_core::settings::Display>) {
    use lilith_core::settings::{Display, Rect};
    let mons = monitors();
    let dip = |r: RECT, s: f64| Rect { x: r.left as f64 / s, y: r.top as f64 / s, width: (r.right - r.left) as f64 / s, height: (r.bottom - r.top) as f64 / s };
    let displays = mons.iter().enumerate().map(|(i, m)| Display { id: i.to_string(), bounds: dip(m.rect, m.scale), work_area: dip(m.work, m.scale),
        scale_factor: m.scale, size: ((m.rect.right - m.rect.left) as f64 / m.scale, (m.rect.bottom - m.rect.top) as f64 / m.scale) }).collect();
    (mons, displays)
}

fn monitor_at(mons: &[Monitor], x: i32, y: i32) -> usize {
    let d = |r: &RECT| { let dx = (r.left - x).max(x - r.right + 1).max(0); let dy = (r.top - y).max(y - r.bottom + 1).max(0); dx as i64 * dx as i64 + dy as i64 * dy as i64 };
    (0..mons.len()).min_by_key(|&i| d(&mons[i].rect)).unwrap_or(0)
}

/// Tucked window (physical px) for her h px tall window centred at cx: most of her past the free screen edge.
/// Returns (rect, on the right edge).
fn tuck_rect(cx: i32, cy: i32, h: i32) -> (RECT, bool) {
    let (mons, ds) = displays();
    let i = monitor_at(&mons, cx, cy);
    let (m, d) = (&mons[i], &ds[i]);
    let cx_dip = d.work_area.x + (cx - m.work.left) as f64 / m.scale;
    let r = lilith_core::settings::tuck_bounds(&ds, d, h as f64 / m.scale, cx_dip);
    let left = m.work.left + ((r.x - d.work_area.x) * m.scale).round() as i32;
    let rect = RECT { left, top: m.work.bottom - h, right: left + (r.width * m.scale).round() as i32, bottom: m.work.bottom };
    (rect, r.x + r.width / 2.0 > d.work_area.x + d.work_area.width / 2.0)
}

/// Back from the edge to where she stood, kept on that screen's work area.
fn untuck_rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    let (mons, _) = displays();
    let wa = mons[monitor_at(&mons, x + w / 2, y + h / 2)].work;
    let x = x.clamp(wa.left, (wa.right - w).max(wa.left));
    let y = y.clamp(wa.top, (wa.bottom - h).max(wa.top));
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Initial bounds via lilith-core layout (DIP), converted to the chosen monitor's physical pixels.
fn initial_bounds(settings: &lilith_core::settings::Settings) -> (RECT, RECT, f64) {
    use lilith_core::settings::layout;
    let (mons, displays) = displays();
    let primary = mons.iter().position(|m| m.primary).unwrap_or(0).to_string();
    let (d, b) = layout(&displays, &primary, settings);
    let m = &mons[d.id.parse::<usize>().unwrap()];
    let px = |v: f64, o: f64, p: i32| p + ((v - o) * m.scale).round() as i32;
    let r = RECT { left: px(b.x, d.work_area.x, m.work.left), top: px(b.y, d.work_area.y, m.work.top), right: 0, bottom: 0 };
    // even width at every size: her centre (window centre) sits on the same pixel before and after a resize
    let r = RECT { right: r.left + 2 * (b.width * m.scale / 2.0).round() as i32, bottom: r.top + (b.height * m.scale).round() as i32, ..r };
    (r, m.work, m.scale)
}

fn quality_of(s: &lilith_core::settings::Settings) -> i32 {
    match crate::menu::str_of(s, "quality").as_str() { "high" => 1, "low" => -1, _ => 0 }
}

fn menu_at(hwnd: HWND) {
    use crate::menu::Pick;
    let s = shared();
    let (mons, ds) = displays();
    let primary = mons.iter().position(|m| m.primary).unwrap_or(0).to_string();
    let screens: Vec<String> = ds.iter().enumerate().map(|(i, d)| lilith_core::settings::display_label(d, i, &primary)).collect();
    let files = s.files.lock().unwrap().0.clone();
    match crate::menu::show(hwnd, s.tucked.load(SeqCst), s.pajamas.load(SeqCst), s.driving.load(SeqCst), &screens, &files) {
        Pick::Launch(what) => launch(what),
        Pick::File(i) => if let Some((p, _)) = files.get(i) { show_file(p) },
        Pick::CopyLog => copy_log(),
        Pick::Update => {   // installer/update.ps1 next to the exe (installed builds only)
            use std::os::windows::process::CommandExt;
            let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_owned())).unwrap_or_default();
            let ps1 = dir.join("update.ps1");
            if !ps1.is_file() { log("update: update.ps1 not found next to the exe (not an installed build)"); return; }
            let ps = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
            let r = std::process::Command::new(ps).args(["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"]).arg(&ps1)
                .args(["-InstalledVersion", env!("CARGO_PKG_VERSION"), "-InstallFolder"]).arg(&dir).creation_flags(0x0800_0000).spawn();
            if let Err(e) = r { log(&format!("update: {e}")); }
        }
        Pick::Panel => { let all = s.panel.lock().unwrap().0.clone(); s.panel.lock().unwrap().1.clear(); crate::panel::open(&all, unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0); }
        Pick::CcDir(d) => { crate::menu::set_value("ccDir", d.into()); s.stop_drive.store(true, SeqCst); }
        Pick::CcPick => if let Some(d) = crate::setup::pick_folder("Folder for Claude to work in") { crate::menu::set_value("ccDir", d.to_string_lossy().into_owned().into()); s.stop_drive.store(true, SeqCst); },
        Pick::CcNew => { crate::menu::forget_session(&cc_dir(&crate::menu::get()).to_string_lossy()); s.stop_drive.store(true, SeqCst); }
        Pick::Hook(on) => {
            let home = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
            let hook = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("lilith-hook.exe"))).unwrap_or_default();
            let port = std::env::var("LILITH_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47824);
            let r = if on { if hook.is_file() { lilith_core::claude_hooks::install(&hook, &home, port) } else { Err(lilith_core::claude_hooks::HookError::BadPath("lilith-hook.exe is missing from this install. Reinstall Lilith.")) } } else { lilith_core::claude_hooks::uninstall(&home) };
            match r { Ok(_) => { crate::menu::set_value("claudeHook", on.into()); log(&format!("claude hook {}", if on { "installed" } else { "removed" })); } Err(e) => fatal(&format!("Claude hook not changed: {e}")) }
        }
        Pick::None => {}
        Pick::Quit => unsafe { let _ = DestroyWindow(hwnd); },
        Pick::Tuck => s.input.lock().unwrap().push(pet::Input::Sys("tuck")),
        Pick::Demo(k) => s.input.lock().unwrap().push(pet::Input::Sys(k)),
        Pick::Resize => s.size_req.store(true, SeqCst),
        Pick::Setup => s.input.lock().unwrap().push(pet::Input::Sys("setup")),
        Pick::Talk => open_chat(hwnd, ""),
        Pick::StopClaude => s.stop_drive.store(true, SeqCst),
        Pick::Outfit(o) => s.input.lock().unwrap().push(pet::Input::Outfit(o)),
        p @ (Pick::Relayout | Pick::Reload) => {
            let force = matches!(p, Pick::Reload);
            // main.js place(): new bounds from the settings; a new size reloads (textures are sized for the window)
            let set = crate::menu::get();
            QUALITY.store(quality_of(&set), SeqCst);
            let (b, work, _) = initial_bounds(&set);
            let mut r = RECT::default();
            unsafe { let _ = GetWindowRect(hwnd, &mut r); }
            *s.work_area.lock().unwrap() = work;
            unsafe { let _ = SetWindowPos(hwnd, None, b.left, b.top, b.right - b.left, b.bottom - b.top, SWP_NOZORDER | SWP_NOACTIVATE); }
            s.win_x.store(b.left, SeqCst);
            s.win_y.store(b.top, SeqCst);
            if (r.right - r.left, r.bottom - r.top) != (b.right - b.left, b.bottom - b.top) || force { s.reload.store(true, SeqCst); }
        }
    }
}

/// main.js launch: Claude Code / Codex in a terminal at Claude's last folder, or the web apps.
fn launch(what: &str) {
    use std::os::windows::process::CommandExt;
    let open = |url: &str| unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &windows::core::HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); };
    match what {
        "claude-web" => return open("https://claude.ai/new"),
        "chatgpt-web" => return open("https://chatgpt.com/"),
        _ => {}
    }
    let (cmd, name, install, line) = if what == "claude" { ("claude", "Claude Code", "npm install -g @anthropic-ai/claude-code", "cli.claude") } else { ("codex", "Codex (ChatGPT CLI)", "npm install -g @openai/codex", "cli.codex") };
    let on_path = std::process::Command::new("where.exe").arg(cmd).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if !on_path { return say_key_action("cli.missing", &[("name", name), ("cmd", install)], Some(format!("copy:{install}"))); }
    let cwd = Some(shared().files.lock().unwrap().1.clone()).filter(|d| std::path::Path::new(d).is_dir())
        .unwrap_or_else(|| std::env::var("USERPROFILE").unwrap_or_default());
    say_key(line, &[]);
    let wt = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Microsoft").join("WindowsApps").join("wt.exe");
    let r = if wt.exists() { std::process::Command::new(wt).args(["new-tab", "-d", &cwd, "cmd", "/k", cmd]).current_dir(&cwd).spawn() }
        else { std::process::Command::new("cmd.exe").args(["/c", "start", "", "/D", &cwd, "cmd", "/k", cmd]).current_dir(&cwd).creation_flags(0x0800_0000).spawn() };
    if let Err(e) = r { log(&format!("launch {cmd}: {e}")); }
}

/// main.js music: Spotify transport off the UI thread, then what's playing in her bubble.
fn music(action: &'static str) {
    std::thread::spawn(move || {
        let lang = crate::menu::str_of(&crate::menu::get(), "lang");
        let t = |k: &str| lilith_life::i18n::t(&lang, k, &[]);
        let line = match crate::music::control(action) {
            Some(m) if action == "play" && !m.playing => { crate::bar::PLAYING.store(false, SeqCst); t("spotify.stuck") }
            Some(m) => { crate::bar::PLAYING.store(m.playing, SeqCst); format!("♪ {}{}{}", m.title, if m.artist.is_empty() { String::new() } else { format!(" — {}", m.artist) }, if m.playing { String::new() } else { t("spotify.paused") }) }
            None => t("spotify.none"),
        };
        shared().say.lock().unwrap().push((line, None));
    });
}

/// Drive mode's folder: the picked one, else your home folder.
fn cc_dir(set: &lilith_core::settings::Settings) -> std::path::PathBuf {
    set.get("ccDir").and_then(|v| v.as_str()).map(std::path::PathBuf::from).filter(|p| p.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()))
}

/// Render thread -> Claude panel: the raw transcript (kept to its last ~1 MB).
fn panel_add(hwnd: HWND, t: &str) {
    let mut p = shared().panel.lock().unwrap();
    p.0.push_str(t);
    p.1.push_str(t);
    if p.0.len() > 1 << 20 { let cut = p.0.len() - (1 << 19); let cut = (cut..p.0.len()).find(|&i| p.0.is_char_boundary(i)).unwrap_or(0); p.0.drain(..cut); }
    unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_PANEL, WPARAM(0), LPARAM(0)); }
}

/// One of her UI lines in the bubble (render thread picks it up).
fn say_key(key: &str, vars: &[(&str, &str)]) { say_key_action(key, vars, None) }
fn say_key_action(key: &str, vars: &[(&str, &str)], action: Option<String>) {
    let lang = crate::menu::str_of(&crate::menu::get(), "lang");
    shared().say.lock().unwrap().push((lilith_life::i18n::t(&lang, key, vars), action));
}

/// Text to the clipboard (clip.exe takes UTF-16 with a BOM).
fn clip(text: &str) -> bool {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    let mut bytes = vec![0xFF, 0xFE];
    for u in text.encode_utf16() { bytes.extend_from_slice(&u.to_le_bytes()); }
    let Ok(mut c) = std::process::Command::new("clip.exe").creation_flags(0x0800_0000).stdin(std::process::Stdio::piped()).spawn() else { return false };
    if let Some(mut i) = c.stdin.take() { let _ = i.write_all(&bytes); }
    c.wait().is_ok_and(|s| s.success())
}

/// main.js 'bubble-click': what a click on her bubble does.
fn bubble_action(a: &str) {
    if let Some(t) = a.strip_prefix("copy:") { if clip(t) { say_key("copied", &[]); } }
    else if let Some(u) = a.strip_prefix("open:").filter(|u| u.starts_with("https://")) { unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &windows::core::HSTRING::from(u), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); } }
    else if let Some(p) = a.strip_prefix("file:") { show_file(p); }
    else if a == "music" { music("play"); }
    else if let Some((port, choice)) = a.strip_prefix("answer:").and_then(|r| r.split_once(':')) {   // lilith_ask: your choice back to the waiting tool
        use std::io::Write;
        if let Ok(p) = port.parse::<u16>() { if let Ok(mut c) = std::net::TcpStream::connect(("127.0.0.1", p)) { let _ = c.write_all(choice.as_bytes()); } }
    }
}

fn show_file(p: &str) {
    let name = std::path::Path::new(p).file_name().map_or(p.to_owned(), |n| n.to_string_lossy().into_owned());
    if !std::path::Path::new(p).exists() { return say_key("point.gone", &[("f", &name)]); }
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{p}")).spawn();
}

/// Tray -> Copy log: the end of the log plus versions, for a bug report (clip.exe takes UTF-16 with a BOM).
fn copy_log() {
    let log_file = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("LilithRust").join("lilith.log");
    let text = std::fs::read_to_string(log_file).unwrap_or_default();
    let tail: Vec<&str> = text.lines().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
    let set = crate::menu::get();
    let head = format!("Lilith {} (Rust) | Windows | lang {} | quality {}\n", env!("CARGO_PKG_VERSION"), crate::menu::str_of(&set, "lang"), crate::menu::str_of(&set, "quality"));
    let body = head + &tail.join("\n");
    if clip(&body) { say_key("logCopied", &[]); }
}

/// Ctrl+Alt+L / menu Talk: she comes out if tucked, says "Lilith~?", and the box opens under her head.
fn open_chat(hwnd: HWND, initial: &str) {
    s_input("chat-open");
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(hwnd, &mut r); }
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
    crate::chatbox::open((r.left + r.right) / 2, r.top + (r.bottom - r.top) * 2 / 5, dpi, initial, |text| shared().chat_in.lock().unwrap().push(text));
}
fn s_input(ev: &'static str) { shared().input.lock().unwrap().push(pet::Input::Sys(ev)); }

/// Wheel over her (pet.js has none; asked for in 2.0): volume in 5 % steps, or Ctrl: the next / previous size.
fn wheel(hwnd: HWND, notches: i32, ctrl: bool) {
    use lilith_core::settings::SIZES;
    let set = crate::menu::get();
    let lang = crate::menu::str_of(&set, "lang");
    let t = |k: &str| lilith_life::i18n::t(&lang, k, &[]);
    let (label, frac) = if ctrl {
        use lilith_core::settings::{SIZE_MAX, SIZE_MIN};
        let preset = SIZES.iter().find(|(k, _)| *k == crate::menu::str_of(&set, "size")).map_or(0.45, |(_, f)| *f);
        let cur = set.get("sizeFrac").and_then(|v| v.as_f64()).filter(|f| (SIZE_MIN..=SIZE_MAX).contains(f)).unwrap_or(preset);
        let f = (cur * 1.08f64.powi(notches)).clamp(SIZE_MIN, SIZE_MAX);   // 8 % a notch: continuous, same feel at any size
        let f = (f * 1000.0).round() / 1000.0;
        if f != cur {
            crate::menu::set_value("sizeFrac", f.into());
            let near = SIZES.iter().min_by(|a, b| (a.1 - f).abs().total_cmp(&(b.1 - f).abs())).unwrap().0;   // the tray's radio item
            crate::menu::set_value("size", near.into());
            shared().size_req.store(true, SeqCst);
        }
        (format!("{} {}%", t("m.size"), (f * 100.0).round()), ((f - SIZE_MIN) / (SIZE_MAX - SIZE_MIN)) as f32)
    } else {
        let v = (volume_of(&set) as i32 + 5 * notches).clamp(0, 100);
        crate::menu::set_value("volume", v.into());
        (if v == 0 { format!("{}: {}", t("m.voice"), t("v.off")) } else { format!("{} {v}%", t("m.voice")) }, v as f32 / 100.0)
    };
    let (x, y, dpi) = above_head(hwnd);
    crate::level::show(x, pill_y(y, dpi), dpi, &label, frac);
}

/// The volume / size pill's bottom: above her head, the open bar and her speech bubble (it used to sit behind the bubble).
fn pill_y(y: i32, dpi: f64) -> i32 {
    y.min(crate::bar::BAR_TOP.load(SeqCst)).min(BUBBLE_TOP.load(SeqCst).saturating_sub((4.0 * dpi) as i32))
}

/// Where the bar and the pill sit: centred over her, bottom 10 px above her hair (physical px), and the dpi scale.
fn above_head(hwnd: HWND) -> (i32, i32, f64) {
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(hwnd, &mut r); }
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
    let y = (r.top + shared().head_y.load(SeqCst) - (10.0 * dpi) as i32).max(r.top + (40.0 * dpi) as i32);
    ((r.left + r.right) / 2, y, dpi)
}

/// Settings "volume" 0..100 (100 when missing).
fn volume_of(set: &lilith_core::settings::Settings) -> u32 { set.get("volume").and_then(|v| v.as_f64()).unwrap_or(100.0).clamp(0.0, 100.0) as u32 }

fn set_click_through(hwnd: HWND, through: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let new = if through { ex | WS_EX_TRANSPARENT.0 } else { ex & !WS_EX_TRANSPARENT.0 };
        if new != ex { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new as isize); }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = shared();
    let cursor = || { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } (p.x, p.y) };
    match msg {
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(hwnd); }
            PRESSED.set(true);
            let (x, y) = cursor();
            s.input.lock().unwrap().push(pet::Input::Down(x, y));
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if PRESSED.replace(false) {
                if msg == WM_CAPTURECHANGED { log("capture lost"); } else { unsafe { let _ = ReleaseCapture(); } }
                s.input.lock().unwrap().push(pet::Input::Up);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {   // pet.js contextmenu: the bar above her head (the tray keeps the full menu)
            if s.tucked.load(SeqCst) { menu_at(hwnd); return LRESULT(0); }
            let mut r = RECT::default();
            unsafe { let _ = GetWindowRect(hwnd, &mut r); }
            let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
            let y = (r.top + s.head_y.load(SeqCst) - (10.0 * dpi) as i32).max(r.top + (40.0 * dpi) as i32);
            crate::bar::toggle((r.left + r.right) / 2, y, dpi, move |a| match a {
                "music-toggle" => music(if crate::bar::PLAYING.load(SeqCst) { "pause" } else { "play" }),   // the icon says which
                m if m.starts_with("music-") => music(&m[6..]),
                a => launch(a),
            });
            LRESULT(0)
        }
        crate::menu::WM_APP_TRAY => {
            let ev = (lp.0 & 0xffff) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP { menu_at(hwnd); }
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_TALK => { open_chat(hwnd, ""); LRESULT(0) }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_CLAUDE => { open_chat(hwnd, "/cc "); LRESULT(0) }
        WM_MOUSEWHEEL => {   // over her: the wheel sets her voice volume, Ctrl + wheel her size; a pill above her head shows it
            let acc = WHEEL.get() + (wp.0 >> 16) as u16 as i16 as i32;
            let notches = acc / 120;
            WHEEL.set(acc % 120);
            if notches != 0 && BUBBLE_HOVER.load(SeqCst) { BUBBLE_WHEEL.fetch_add(notches, SeqCst); }
            else if notches != 0 && !s.tucked.load(SeqCst) { wheel(hwnd, notches, wp.0 & 0x0008 != 0); }
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_TUCK => { s.input.lock().unwrap().push(pet::Input::Sys("tuck")); LRESULT(0) }
        WM_APP_HOVER => { if !PRESSED.get() { set_click_through(hwnd, wp.0 == 0); } LRESULT(0) }
        WM_APP_CARD => {   // the first-run card: show the one the render thread asked for, or close it
            match s.card.lock().unwrap().take() {
                Some(req) => {
                    let mut r = RECT::default();
                    unsafe { let _ = GetWindowRect(hwnd, &mut r); }
                    let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
                    crate::cardbox::open((r.left + r.right) / 2, r.bottom - ((r.bottom - r.top) as f64 * 0.03) as i32, ((r.right - r.left) as f64 * 0.9) as i32, dpi, &req, |a| shared().input.lock().unwrap().push(pet::Input::Card(a)));
                }
                None => crate::cardbox::close(),
            }
            LRESULT(0)
        }
        WM_APP_FOLLOW => {
            let (x, y, dpi) = above_head(hwnd);
            crate::level::follow(x, pill_y(y, dpi));
            crate::bar::follow(x, y);
            LRESULT(0)
        }
        WM_APP_PANEL => { let t = std::mem::take(&mut s.panel.lock().unwrap().1); crate::panel::append(&t); LRESULT(0) }
        WM_APP_FATAL => { unsafe { let _ = DestroyWindow(hwnd); } LRESULT(0) }
        WM_MOVE => {
            let mut r = RECT::default();
            unsafe { let _ = GetWindowRect(hwnd, &mut r); }
            s.win_x.store(r.left, SeqCst);
            s.win_y.store(r.top, SeqCst);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            let mut r = RECT::default();
            unsafe { let _ = GetWindowRect(hwnd, &mut r); }
            let m = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(m, &mut mi) }.as_bool() { *s.work_area.lock().unwrap() = mi.rcWork; }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_WTSSESSION_CHANGE => {
            let ev = match wp.0 as u32 { WTS_SESSION_LOCK => Some("lock"), WTS_SESSION_UNLOCK => Some("unlock"), _ => None };
            if let Some(ev) = ev { s.input.lock().unwrap().push(pet::Input::Sys(ev)); }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let ev = match wp.0 as u32 { PBT_APMSUSPEND => Some("suspend"), PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some("resume"), _ => None };
            if let Some(ev) = ev { s.input.lock().unwrap().push(pet::Input::Sys(ev)); }
            LRESULT(1)
        }
        WM_DESTROY => { crate::menu::remove_tray(hwnd); s.quit.store(true, SeqCst); unsafe { PostQuitMessage(0) }; LRESULT(0) }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn private_mb() -> f64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    let ok = unsafe { GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    if ok.is_ok() { c.PrivateUsage as f64 / 1048576.0 } else { -1.0 }
}

/// System idle time (keyboard/mouse anywhere), like Electron powerMonitor.getSystemIdleTime.
fn idle_secs() -> f64 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !unsafe { GetLastInputInfo(&mut li) }.as_bool() { return 0.0; }
    let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
    now.wrapping_sub(li.dwTime) as f64 / 1000.0
}

/// Work area of the monitor her window is on now.
fn work_area_at(hwnd: HWND) -> RECT {
    let m = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(m, &mut mi); }
    mi.rcWork
}

fn local_hour() -> u32 { unsafe { windows::Win32::System::SystemInformation::GetLocalTime().wHour as u32 } }

/// main.js desk: how many things are on your desktop (yours + Public), for her first comment. Only the count.
fn desk_count() -> Option<usize> {
    let mut seen = std::collections::HashSet::new();
    let dirs = [std::env::var_os("USERPROFILE").map(|h| std::path::PathBuf::from(h).join("Desktop")), std::env::var_os("PUBLIC").map(|h| std::path::PathBuf::from(h).join("Desktop"))];
    let counts: Vec<usize> = dirs.into_iter().flatten().filter(|d| seen.insert(d.to_string_lossy().to_lowercase()))
        .filter_map(|d| std::fs::read_dir(d).ok()).map(|r| r.flatten().filter(|e| { let n = e.file_name().to_string_lossy().to_lowercase(); n != "desktop.ini" && !n.starts_with('.') }).count()).collect();
    (!counts.is_empty()).then(|| counts.iter().sum())
}

/// main.js noteFile: a Read / Edit / Write hook event's file, newest first, ten at most; an edit marks it.
fn note_file(files: &Mutex<(Vec<(String, bool)>, String)>, evt: &serde_json::Value) {
    let mut g = files.lock().unwrap();
    if let Some(c) = evt["cwd"].as_str().filter(|c| !c.is_empty()) { g.1 = c.to_owned(); }
    let tool = evt["tool_name"].as_str().unwrap_or("");
    let Some(p) = evt["tool_input"]["file_path"].as_str().filter(|_| evt["hook_event_name"] == "PreToolUse" && ["Edit", "Write", "Read", "Notebook"].iter().any(|k| tool.contains(k))) else { return };
    let base = if g.1.is_empty() { std::env::var("USERPROFILE").unwrap_or_default() } else { g.1.clone() };
    let full = std::path::Path::new(&base).join(p).to_string_lossy().into_owned();
    let edit = !tool.contains("Read") || g.0.iter().any(|f| f.0 == full && f.1);
    g.0.retain(|f| f.0 != full);
    g.0.insert(0, (full, edit));
    g.0.truncate(10);
}

fn rip_dir() -> std::path::PathBuf {
    std::env::var_os("LILITH_RIP").map(Into::into).unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("LilithRip"))
}

pub fn run() -> std::result::Result<(), String> {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
    if let Some(p) = std::env::args().skip_while(|a| a != "--mcp").nth(1) {   // lilith-mcp for a Drive session: stdio, no window
        crate::mcp::serve(p.parse().unwrap_or(lilith_core::receiver::DEFAULT_PORT));
        return Ok(());
    }
    if std::env::args().any(|a| a == "--unhook") {   // the uninstaller: take out Claude's hook only if it points at this install's lilith-hook.exe
        let home = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let hook = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("lilith-hook.exe"))).unwrap_or_default();
        let text = std::fs::read_to_string(home.join(".claude").join("settings.json")).unwrap_or_default().replace("\\\\", "\\").to_lowercase();
        if !hook.as_os_str().is_empty() && text.contains(&hook.to_string_lossy().to_lowercase()) { let _ = lilith_core::claude_hooks::uninstall(&home); }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--bar-preview") {   // test aid: the bar at (-1000, 300) on screen for 5 s, never focused
        crate::bar::toggle(-1000, 300, 1.0, |_| {});
        let t = Instant::now();
        let mut m = MSG::default();
        while t.elapsed().as_secs() < 5 { unsafe { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); } } std::thread::sleep(std::time::Duration::from_millis(30)); }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--find-game") {   // test aid: the first-run game search, no UI
        let g = lilith_core::firstrun::find_game(std::env::var_os("LILITH_GAME").map(std::path::PathBuf::from).as_deref(), None, &lilith_core::firstrun::steam_roots());
        log(&format!("find-game: {:?}, rip missing {:?}", g, lilith_core::firstrun::rip_missing(&rip_dir())));
        return Ok(());
    }
    // One Rust Lilith at a time (separate from 1.0.x so both can run side by side for comparison).
    let _mutex = unsafe { CreateMutexW(None, true, w!("Local\\LilithRustSingleInstance")) }.map_err(|e| e.to_string())?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS { return Ok(()); }
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }

    // Spike: defaults, never reads or writes 1.0.x settings. --display <index> / --quality low|auto|high / --x <px> for side-by-side runs.
    let arg = |name: &str| std::env::args().skip_while(|a| a != name).nth(1);
    crate::setup::migrate(&crate::menu::dir());   // first 2.0 start: take over 1.0.x settings and your day (copied)
    let mut settings = crate::menu::load();
    if settings.get("since").and_then(|v| v.as_f64()).is_none() {   // her days together count from here (main.js since)
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        crate::menu::set_value("since", now.into());
        settings = crate::menu::get();
    }
    if !crate::setup::prepare_rip(&rip_dir()) { return Ok(()); }   // first run: her files from your game, once
    if let Some(d) = arg("--display") { settings.insert("display".into(), d.into()); }   // this run only, not saved
    let quality = match arg("--quality").as_deref() { Some("high") => 1, Some("low") => -1, Some(_) => 0, None => quality_of(&settings) };
    QUALITY.store(quality, SeqCst);
    for (i, m) in monitors().iter().enumerate() { log(&format!("monitor {i}: {:?} scale {} primary {}", (m.rect.left, m.rect.top, m.rect.right, m.rect.bottom), m.scale, m.primary)); }
    let (mut bounds, work, scale) = initial_bounds(&settings);
    if let Some(x) = arg("--x").and_then(|v| v.parse::<i32>().ok()) {
        let w = bounds.right - bounds.left;
        bounds.left = x;
        bounds.right = x + w;
    }
    let (w, h) = ((bounds.right - bounds.left) as u32, (bounds.bottom - bounds.top) as u32);
    // Claude Code hooks (main.js startHookServer). Port busy (1.0.x running, another app): no reactions, all else works.
    let (hook_tx, hook_rx) = std::sync::mpsc::channel();
    let port = lilith_core::receiver::port_from_env();
    match lilith_core::receiver::start(port, hook_tx) { Ok(a) => log(&format!("hooks on {a}")), Err(e) => log(&format!("hook port {port} busy: {e}")) }
    let s = Arc::new(Shared { size_req: AtomicBool::new(false), hooks: Mutex::new(hook_rx), chat_in: Mutex::new(Vec::new()), card: Mutex::new(None), files: Mutex::new((Vec::new(), String::new())), say: Mutex::new(Vec::new()), driving: AtomicBool::new(false), stop_drive: AtomicBool::new(false), hwnd: AtomicU32::new(0), win_x: AtomicI32::new(bounds.left), win_y: AtomicI32::new(bounds.top), dragging: AtomicBool::new(false), grab_x: AtomicI32::new(0), grab_y: AtomicI32::new(0),
        input: Mutex::new(Vec::new()), quit: AtomicBool::new(false), hover: AtomicBool::new(false), tucked: AtomicBool::new(false), pajamas: AtomicBool::new(false), reload: AtomicBool::new(false),
        work_area: Mutex::new(work), error: Mutex::new(None), head_y: AtomicI32::new(0), panel: Mutex::new((String::new(), String::new())), music: crate::music::watch() });
    let _ = SHARED.set(s.clone());

    let hwnd = unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("LilithRust"), ..Default::default() };
        RegisterClassExW(&wc);
        CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT, w!("LilithRust"), w!("Lilith"), WS_POPUP,
            bounds.left, bounds.top, w as i32, h as i32, None, None, Some(hinst.into()), None).map_err(|e| e.to_string())?
    };
    unsafe { let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA); }
    s.hwnd.store(hwnd.0 as usize as u32, SeqCst);
    unsafe { let _ = windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(hwnd, windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION); }
    log(&format!("start {}x{} at {},{} scale {scale}", w, h, bounds.left, bounds.top));
    crate::menu::add_tray(hwnd);
    if let Some(t) = arg("--chat") { s.chat_in.lock().unwrap().push(t); }   // test aid: one chat line at start, as if typed
    match arg("--act").as_deref() { Some("chair") => s.input.lock().unwrap().push(pet::Input::Sys("act-chair")), Some("sleep") => s.input.lock().unwrap().push(pet::Input::Sys("act-sleep")), Some("lie") => s.input.lock().unwrap().push(pet::Input::Sys("act-lie")), Some("sit") => s.input.lock().unwrap().push(pet::Input::Sys("act-sit")), Some("tour") => s.input.lock().unwrap().push(pet::Input::Sys("demo-tour")), Some("reel") => s.input.lock().unwrap().push(pet::Input::Sys("demo-reel")), Some("debug") => s.input.lock().unwrap().push(pet::Input::Sys("demo-debug")), Some("setup") => s.input.lock().unwrap().push(pet::Input::Sys("setup")),  _ => {} }   // test aid
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT};
        if RegisterHotKey(Some(hwnd), HOTKEY_TUCK, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'C' as u32).is_err() { log("Ctrl+Alt+C is taken by another app"); }
        if RegisterHotKey(Some(hwnd), HOTKEY_CLAUDE, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'K' as u32).is_err() { log("Ctrl+Alt+K is taken by another app"); }
        if RegisterHotKey(Some(hwnd), HOTKEY_TALK, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'L' as u32).is_err() { log("Ctrl+Alt+L is taken by another app"); }
    }

    let rs = s.clone();
    let render = std::thread::Builder::new().name("render".into()).spawn(move || {
        // stability.js startup steps: try again, then at low texture quality, then give up with the error
        let mut fails = 0;
        let err = loop {
            let t = Instant::now();
            let e = match render_loop(&rs) { Ok(true) => { fails = 0; continue; } Ok(false) => break None, Err(e) => e };
            log(&format!("render: {e}"));
            if t.elapsed().as_secs() > 60 { fails = 0; }   // ran fine for a while (GPU reset, driver update): a fresh start
            fails += 1;
            if rs.quit.load(SeqCst) { break None; }
            match lilith_core::stability::startup_step(fails) {
                lilith_core::stability::StartupStep::Reload => {}
                lilith_core::stability::StartupStep::Low => { QUALITY.store(-1, SeqCst); }
                lilith_core::stability::StartupStep::Fatal => break Some(e),
            }
            std::thread::sleep(std::time::Duration::from_millis(1500));
        };
        if let Some(e) = err {
            *rs.error.lock().unwrap() = Some(e);
            unsafe { let _ = PostMessageW(Some(HWND(rs.hwnd.load(SeqCst) as usize as _)), WM_APP_FATAL, WPARAM(0), LPARAM(0)); }
        }
    }).map_err(|e| e.to_string())?;

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    s.quit.store(true, SeqCst);
    let _ = render.join();
    let err = s.error.lock().unwrap().take();
    match err { Some(e) => Err(e), None => Ok(()) }
}

/// Upload decoded pages; the CPU pixels are dropped right after (only the coarse hit-test mask stays).
fn upload(gfx: &mut Gfx, rig: &mut rig::Rig) -> std::result::Result<usize, String> {
    let mut n = 0;
    for (i, p) in rig.pages.iter_mut().enumerate() {
        let Some(p) = p else { continue };
        if let Some(bc) = p.bc3.take() { gfx.set_texture_bc3(i, &bc).map_err(|e| format!("texture: {e}"))?; }
        else if let Some(mut px) = p.rgba.take() { gfx.set_texture(i, p.w, p.h, &mut px).map_err(|e| format!("texture: {e}"))?; }
        n += 1;
    }
    Ok(n)
}

/// Ok(true): start over at the window's new size (menu: size / screen / quality).
const POOF_HIDE: f64 = 0.15;
const SIT_HEADROOM: f64 = 0.2;   // main.js: extra headroom while sitting, as a fraction of her height
const POOF_FADE: f64 = 0.25;

/// main.js demo-frame: rig.frame set -> a window that keeps her scale, right edge kept, bottom on the work area's floor;
/// None -> back to the standing window.
fn reframe(hwnd: HWND, s: &Shared, rig: &rig::Rig, gfx: &mut Gfx, (w, h): (&mut u32, &mut u32), normal: &mut Option<RECT>, (nw, nh): (u32, u32)) -> std::result::Result<(), String> {
    let r = match rig.frame {
        Some(f) => {
            let cur = RECT { left: s.win_x.load(SeqCst), top: s.win_y.load(SeqCst), right: s.win_x.load(SeqCst) + *w as i32, bottom: s.win_y.load(SeqCst) + *h as i32 };
            let n = *normal.get_or_insert(cur);
            let u = rig.units_per_px(nw as f64, nh as f64);
            let wa = work_area_at(hwnd);
            let fw = ((f[2] as f64 / u).round() as i32).min(wa.right - wa.left);
            let fh = ((f[3] as f64 * rig::HEAD / u).round() as i32).min(wa.bottom - wa.top);
            let x = (n.right - fw).max(wa.left).min(wa.right - fw);
            RECT { left: x, top: wa.bottom - fh, right: x + fw, bottom: wa.bottom }
        }
        None => match normal.take() { Some(n) => n, None => return Ok(()) },
    };
    log(&format!("frame {} -> {},{} {}x{}", if rig.frame.is_some() { "wide" } else { "standing" }, r.left, r.top, r.right - r.left, r.bottom - r.top));
    unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
    s.win_x.store(r.left, SeqCst);
    s.win_y.store(r.top, SeqCst);
    (*w, *h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
    gfx.resize(*w, *h).map_err(|e| format!("resize: {e}"))
}

fn render_loop(s: &Shared) -> std::result::Result<bool, String> {
    let hwnd = HWND(s.hwnd.load(SeqCst) as usize as _);
    s.reload.store(false, SeqCst);
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(hwnd, &mut r); }
    let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
    let (mut w, mut normal_w) = (w, w);
    let (mut h, mut normal_h) = (h, h);
    let mut normal_rect: Option<RECT> = None;   // the standing window while a wide pose (sofa, bed) is framed
    let mut act_tuck_at = std::env::args().collect::<Vec<_>>().windows(2).any(|a| a[0] == "--act" && a[1] == "tuck").then(Instant::now);
    let mut desk_check = Some(Instant::now());   // setup.js: 15 s in, did your desktop change a lot?
    crate::menu::FPS.store(crate::menu::fps_of(&crate::menu::get()), SeqCst);
    let mut next_frame = std::time::Instant::now();   // frame-rate cap: when the next frame may start
    let mut bubble_hit: Option<crate::gfx::BubbleHit> = None;   // last frame's bubble and chips, window px
    let (mut chip_scroll, mut chip_key) = (0.0f32, String::new());   // the chip list's scroll, and the chips it is for
    let mut skip_up = false;   // a press on the bubble: its release isn't hers either
    let (mut unseen_since, mut unseen_logged): (Option<Instant>, bool) = (None, false);
    let mut poof = 9.0f64;   // seconds since the window jumped for a new frame
    // pet.js poof sparkles: a burst over her when she vanishes for a jump (frames, sitting, tuck)
    let (mut sparks, mut spark_t, mut burst_req): (Vec<crate::motion::Sparkle>, f64, bool) = (vec![], 9.0, false);
    let mut spark_rng = lilith_life::Rng(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64) | 1);
    let (mut sit_px, mut sit_up) = (0i32, 0i32);   // sitting / lying on an edge: window px below the ledge, px of headroom added on top
    let t0 = Instant::now();
    let mut scale_tex = rig::texture_scale(h as f64, QUALITY.load(SeqCst));
    let mut rig = rig::Rig::load(&rip_dir(), scale_tex)?;
    let mut gfx = Gfx::new(hwnd, w, h).map_err(|e| format!("Direct3D: {e}"))?;
    { let wa = work_area_at(hwnd); gfx.reserve((wa.right - wa.left) as u32, (wa.bottom - wa.top) as u32).map_err(|e| format!("Direct3D: {e}"))?; }   // resizes then never reallocate
    let n = upload(&mut gfx, &mut rig)?;
    log(&format!("loaded {n}/{} pages at {}% in {} ms", rig.pages.len(), scale_tex * 100.0, t0.elapsed().as_millis()));

    let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
    let mut last = Instant::now();
    let mut prev_pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
    let mut fall: Option<(motion::Fall, i32, Option<u64>)> = None;
    // resize (wheel / tray size): (visual height px, its velocity, target w, h). The window grows once at the start and
    // shrinks once at the end; in between she scales on the GPU (rig.vis) with her feet on the window's bottom centre.
    let mut grow: Option<(f64, f64, u32, u32)> = None;
    let mut move_at_present: Option<(i32, i32, i32, i32)> = None;
    let mut size_from: Option<u32> = None;
    let mut drop_at: Option<Instant> = None;   // the demo's drop: when she lets go   // her height when a resize began: Grow / Shrink at the end   // a resize's SetWindowPos, made right before its frame shows
    let mut size_want = false;
    let mut follow_n = 0u8;
    // test aid --snap <dir>: her setup pose written as PNG 3 s after start and after each resize settles (sharpness checks)
    let snap_dir = std::env::args().collect::<Vec<_>>().windows(2).find(|a| a[0] == "--snap").map(|a| std::path::PathBuf::from(&a[1]));
    let (mut snap_at, mut snap_settled, mut snap_pose, mut snap_n) = (Some(Instant::now()), false, false, 0u32);
    let mut grow_stats: Option<((f64, f64), f64, f64, u32)> = None;   // feet at the start (screen px), worst drift, worst frame, frames   // frames left to keep the bar / pill on her head after a resize settles (head_y lags a frame)
    let mut tex_rx: Option<std::sync::mpsc::Receiver<(u32, usize, rig::Page)>> = None;   // sharper / lighter pages, decoded off-thread
    let mut perch: Option<(u64, i32)> = None;   // window id she stands on, her x offset from its left edge
    let mut wins: Vec<lilith_core::settings::WinRect> = vec![];
    let mut drop_now = false;
    let desk = crate::desk::watch(hwnd);
    let (mut desk_t, mut fg_t) = (Instant::now(), Instant::now());
    let mut last_fg: Option<crate::desk::Fg> = None;
    let (mut fg_kind, mut fg_private, mut fg_told, mut fg_since) = (None::<&'static str>, false, false, Instant::now());
    let mut fg_said: std::collections::HashMap<&'static str, Instant> = std::collections::HashMap::new();
    let mut hover = false;
    let mut frames = 0u32;
    let mut stat_t = Instant::now();
    let mut worst = 0f64;
    let seed = t0.elapsed().as_nanos() as u64 ^ std::process::id() as u64;
    let data_dir = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("LilithRust"));
    let mut set = crate::menu::get();
    let mut lang = crate::menu::str_of(&set, "lang");
    let talk = crate::talk::Talk::load(&rip_dir(), data_dir.as_deref(), &lang, seed);
    log(&format!("dialogue: {} lines ({lang})", talk.lines.by_id.len()));
    let mut pet = pet::Pet::new(seed, talk);
    let mut gen = crate::menu::GEN.load(SeqCst);
    // chat (main.js speak): persona, last 20 turns, mode from recent Claude activity
    let persona_of = |talk: &crate::talk::Talk, set: &lilith_core::settings::Settings| {
        let lang = crate::menu::str_of(set, "lang");
        let lname = lilith_core::settings::LANGS.iter().find(|l| l.0 == lang).map_or("English", |l| l.1);
        let profile = set.get("profile").and_then(lilith_core::profile::clean);
        let user = profile.as_ref().map_or_else(|| std::env::var("USERNAME").unwrap_or_else(|_| "you".into()), |p| p.name.clone());
        let lines: Vec<String> = talk.lines.by_id.values().map(|l| l.text.clone()).collect();
        crate::chat::persona(&user, lname, &lilith_core::profile::persona_lines(profile.as_ref()), &lines)
    };
    let mut persona = persona_of(&pet.talk, &set);
    // main.js availableLangs: English plus every language the game has lines for
    pet.langs = lilith_core::settings::LANGS.iter().filter(|l| l.0 == "en" || rip_dir().join("dialogue").join(format!("lines_{}.json", l.0)).exists()).map(|l| (l.0.to_owned(), l.1.to_owned())).collect();
    let mut history: Vec<serde_json::Value> = vec![];
    let (mut chat_turn, mut chat_mode, mut chat_user) = (0u64, None::<bool>, String::new());
    let (chat_tx, chat_rx) = std::sync::mpsc::channel::<(u64, crate::chat::ChatEv)>();
    let model = Arc::new(Mutex::new(None::<String>));
    let mut last_hook: Option<Instant> = None;
    let mut day = lilith_core::day::Day::new(data_dir.as_ref().map(|d| d.join("day.json")),
        || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64));
    let mut day_save_t = Instant::now();
    // Drive mode
    let mut drive: Option<crate::drive::Drive> = None;
    let (drive_tx, drive_rx) = std::sync::mpsc::channel::<crate::drive::DriveEv>();
    let mut asks: std::collections::VecDeque<(String, String, serde_json::Value)> = Default::default();   // permission asks waiting for the card
    let mut asking: Option<(String, String, serde_json::Value, Instant)> = None;
    let mut session_ok: std::collections::HashSet<String> = Default::default();
    let (mut turn_log, mut drive_text, mut narrate_turn) = (lilith_cc::TurnLog::default(), String::new(), 0u64);   // the Drive turn so far, for her narration
    let mut last_song: Option<pet::Song> = None;
    let apply = |pet: &mut pet::Pet, set: &lilith_core::settings::Settings| {
        use crate::menu::{flag, str_of};
        pet.day_cycle = flag(set, "dayCycle");
        pet.clock_clothes = flag(set, "clockClothes");
        pet.listen = flag(set, "listen");
        pet.talk.voice = lilith_core::settings::effective_voice(set).to_owned();
        pet.talk.audio.volume = volume_of(set) as f32 / 100.0;
        pet.talk.chatter = str_of(set, "chatter");
        let profile = set.get("profile").and_then(lilith_core::profile::clean);   // her name for you; minors never get the teasing
        pet.talk.name = profile.as_ref().map(|p| p.name.clone());
        pet.adult = profile.as_ref().is_none_or(|p| p.age.is_none_or(|a| a >= 18));
        pet.talk.adult = pet.adult;
        pet.birthday = profile.as_ref().and_then(|p| p.birthday.clone());
        pet.since_ms = set.get("since").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
        let top = if flag(set, "alwaysOnTop") { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe { let _ = SetWindowPos(hwnd, Some(top), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    };
    apply(&mut pet, &set);
    pet.check_clock(&mut rig, local_hour());   // at start: just wear the clock's clothes
    pet.check_period(&mut rig, local_hour());
    let o = rig.outfit;
    let start_setup = |pet: &mut pet::Pet, rig: &mut rig::Rig, set: &lilith_core::settings::Settings| {
        let user = std::env::var("USERNAME").unwrap_or_default();
        pet.start_setup(rig, &rip_dir(), desk_count(), &user, set.get("profile").filter(|p| !p.is_null()));
    };
    if set.get("profile").and_then(lilith_core::profile::clean).is_none() { start_setup(&mut pet, &mut rig, &set); }   // first launch: the opening instead of hello
    else { pet.play(&mut rig, o.greet); pet.greet(&mut rig); }
    let mut clock_t = Instant::now();
    let mut sys_t = Instant::now();
    // tuck (main.js setTucked): fade out, move/resize the window, new pose, fade in
    struct TuckAnim { on: bool, t: f64, to: RECT, right: bool, moved: bool }
    let mut tuck_anim: Option<TuckAnim> = None;
    let mut want_tuck: Option<(bool, bool)> = None;   // (tucked, automatic)
    let mut pending_tuck: Option<bool> = None;
    let mut tuck_return: Option<(i32, i32)> = None;
    let (mut auto_tucked, mut full_dismissed, mut fg_full) = (false, false, false);
    let mut alpha = 1f32;
    while !s.quit.load(SeqCst) {
        if s.reload.load(SeqCst) { day.save(); return Ok(true); }
        let g = crate::menu::GEN.load(SeqCst);
        if g != gen {
            gen = g;
            set = crate::menu::get();
            let l = crate::menu::str_of(&set, "lang");
            if l != lang {   // her lines in the new language (the game's own text for that language)
                lang = l;
                pet.talk = crate::talk::Talk::load(&rip_dir(), data_dir.as_deref(), &lang, seed ^ g as u64);
                log(&format!("dialogue: {} lines ({lang})", pet.talk.lines.by_id.len()));
                history.clear();
            }
            persona = persona_of(&pet.talk, &set);
            apply(&mut pet, &set);
            if !crate::menu::flag(&set, "hideFullscreen") && auto_tucked { auto_tucked = false; want_tuck = Some((false, true)); }
            if !crate::menu::flag(&set, "appAware") { fg_kind = None; if fg_private { fg_private = false; pet.on_private(&mut rig, false); } }
        }
        s.pajamas.store(rig.outfit.name == "pajamas", SeqCst);
        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        last = now;
        worst = worst.max(dt);

        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        let (zoom, cx, cy) = rig.camera(w as f64, h as f64);
        let view = pet::View { x: pos.0, y: pos.1, w: w as f64, h: h as f64, zoom, cx, cy, dpi };
        let mut cur = POINT::default();
        unsafe { let _ = GetCursorPos(&mut cur); }

        if sys_t.elapsed().as_secs() >= 15 {
            sys_t = Instant::now();
            let idle = idle_secs();
            pet.sys_idle(&mut rig, idle);
            // your day (day.js): app names and minutes only, never titles
            let app = last_fg.as_ref().map(|f| f.exe.clone()).filter(|e| !e.is_empty());
            for e in day.tick(lilith_core::day::Tick { app: app.as_deref(), kind: fg_kind, idle }) { if crate::menu::flag(&set, "appAware") { pet.day_event(e); } }
            if day_save_t.elapsed().as_secs() >= 60 { day_save_t = Instant::now(); day.save(); }
        }
        if clock_t.elapsed().as_secs() >= 30 { clock_t = Instant::now(); pet.check_clock(&mut rig, local_hour()); pet.check_period(&mut rig, local_hour()); pet.pillow_expired(&mut rig); }
        let inputs: Vec<pet::Input> = std::mem::take(&mut *s.input.lock().unwrap());
        for ev in inputs {
            if let (pet::Input::Card(a), Some((id, tool, input, _))) = (&ev, &asking) {   // the permission card answered
                let d = if a == "allow" || a == "session" { lilith_cc::Decision::Allow } else { lilith_cc::Decision::Deny };
                if a == "session" { session_ok.insert(tool.clone()); }
                log(&format!("drive: permission {} ({a})", if d == lilith_cc::Decision::Allow { "allowed" } else { "denied" }));
                panel_add(hwnd, &format!("[{tool} {}]\n", if a == "session" { "allowed for this session" } else if d == lilith_cc::Decision::Allow { "allowed" } else { "denied" }));
                if let Some(dr) = drive.as_mut() { dr.answer(id, d, input); }
                asking = None;
                pet.talk.dismiss();
                continue;
            }
            // pet.js bubble click: a chip, or the bubble's action; either way not a poke
            if let (pet::Input::Down(x, y), Some(b)) = (&ev, &bubble_hit) {
                let (lx, ly) = ((x - s.win_x.load(SeqCst)) as f32, (y - s.win_y.load(SeqCst)) as f32);
                let inside = |r: &[f32; 4]| lx >= r[0] && lx < r[2] && ly >= r[1] && ly < r[3];
                if inside(&b.rect) {
                    let chip = b.chips.iter().position(inside);
                    if let Some(a) = pet.bubble_click(&mut rig, chip) { bubble_action(&a); }
                    skip_up = true;
                    continue;
                }
            }
            if matches!(ev, pet::Input::Up) && std::mem::take(&mut skip_up) { continue; }
            if matches!(ev, pet::Input::Sys("tuck")) { want_tuck = Some((!pet.tucked, false)); continue; }
            if let pet::Input::Sys(k) = ev { if let Some(kind) = k.strip_prefix("demo-") { if kind == "stop" { pet.demo_stop(&mut rig) } else { pet.demo_start(&mut rig, kind) } continue; } }
            if pet.demo_on() && matches!(ev, pet::Input::Down(..)) { pet.demo_stop(&mut rig); continue; }   // a click on her ends the demo
            if matches!(ev, pet::Input::Sys("setup")) { if pet.tucked { want_tuck = Some((false, false)); } else { start_setup(&mut pet, &mut rig, &set); } continue; }
            if matches!(ev, pet::Input::Sys("chat-open")) { if pet.tucked { want_tuck = Some((false, false)); } else { pet.call_lilith(&mut rig); } continue; }
            if pet.tucked || tuck_anim.is_some() {
                // tucked: a click brings her back; nothing else reaches her
                if matches!(ev, pet::Input::Down(..)) && tuck_anim.is_none() { want_tuck = Some((false, false)); }
                if matches!(ev, pet::Input::Down(..) | pet::Input::Up) { continue; }
            }
            let was = pet.dragging;
            pet.input(&mut rig, &view, ev);
            if was && !pet.dragging {
                s.dragging.store(false, SeqCst);
                drop_now = true;
            }
        }
        // demo.js "Drop her": up 35 % of the work area, a 350 ms hover, then the ordinary fall (main.js demo-drop)
        if std::mem::take(&mut pet.drop_req) && !pet.tucked && tuck_anim.is_none() && rig.frame.is_none() && fall.is_none() && !s.dragging.load(SeqCst) {
            let wa = work_area_at(hwnd);
            let y = (s.win_y.load(SeqCst) - (wa.bottom - wa.top) * 35 / 100).max(wa.top);
            unsafe { let _ = SetWindowPos(hwnd, None, s.win_x.load(SeqCst), y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
            s.win_y.store(y, SeqCst);
            perch = None;
            if rig.has(rig.outfit.falling) { rig.ctl.animation_state.set_empty_animation(rig::T_FACE, 0.1); let _ = rig.ctl.animation_state.set_animation_by_name(rig::T_BODY, rig.outfit.falling, true); }
            drop_at = Some(Instant::now() + std::time::Duration::from_millis(350));
        }
        if drop_at.is_some_and(|t| Instant::now() >= t) { drop_at = None; drop_now = true; }
        if drop_now && matches!(pet.activity, Some(pet::Activity::Sit | pet::Activity::Lie | pet::Activity::Standing)) { pet.end_activity(&mut rig); pet.idle(&mut rig); }   // her ledge went away
        // sitting / lying on an edge (main.js 'sit'): the window hangs below the ledge, taller by the headroom her
        // standing pose needs while she sits down; the camera keeps the ledge under her
        if let Some(units) = pet.sit_req.take() {
            let wa = work_area_at(hwnd);
            let lying = pet.activity == Some(pet::Activity::Lie);
            let ledge = perch.and_then(|(id, _)| wins.iter().find(|r| r.id == id)).map(|r| r.y as i32)
                .or_else(|| (lying && fall.is_none() && !s.dragging.load(SeqCst)).then_some(wa.bottom));
            let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
            let px = (units as f64 / zoom).round() as i32;
            let ok = px > 0 && ledge.is_some();
            let (npx, nup) = if ok { (px, if perch.is_some() { px + (normal_h as f64 * SIT_HEADROOM) as i32 } else { 0 }) } else { (0, 0) };
            if (npx, nup) != (sit_px, sit_up) {
                let top = ledge.map_or(y + sit_up - sit_px, |l| l - normal_h as i32) + npx - nup;   // standing top + drop - headroom
                h = normal_h + nup as u32;
                unsafe { let _ = SetWindowPos(hwnd, None, x, top, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE); }
                s.win_y.store(top, SeqCst);
                prev_pos = (x, top);
                gfx.resize(w, h).map_err(|e| format!("resize: {e}"))?;
                (sit_px, sit_up) = (npx, nup);
                if s.dragging.load(SeqCst) { s.grab_x.store(s.grab_x.load(SeqCst).min(w as i32 / 2), SeqCst); s.grab_y.store(h as i32 / 3, SeqCst); } else { poof = 0.0; burst_req = true; }
                log(&format!("seat {npx} px below the ledge, headroom {nup} px"));
            }
            rig.seat_shift = if ok { units } else { 0.0 };
            rig.head_up = sit_up as f64;
            if units > 0.0 { pet.sit_moved(&mut rig, ok); }
        }
        // released or perch lost: fall onto the nearest title bar under her feet, else the floor of the screen she's on
        if drop_now {
            drop_now = false;
            perch = None;
            let wa = work_area_at(hwnd);
            let x = lilith_core::settings::clamp_x(s.win_x.load(SeqCst) as f64, w as f64, &lilith_core::settings::Rect { x: wa.left as f64, y: wa.top as f64, width: (wa.right - wa.left) as f64, height: (wa.bottom - wa.top) as f64 }) as i32;
            let y = s.win_y.load(SeqCst);
            let (top, id) = lilith_core::settings::landing(&wins, x as f64 + w as f64 / 2.0, (y + h as i32) as f64, wa.bottom as f64);
            let floor = top as i32 - h as i32;
            let in_air = y < floor - 2;
            pet.fall_start(&mut rig, in_air, !in_air && id.is_some());
            if in_air { fall = Some((motion::Fall::new(y as f64, floor as f64, (wa.bottom - wa.top) as f64), x, id)); }
            else {
                if (x, y) != (s.win_x.load(SeqCst), floor) {
                    unsafe { let _ = SetWindowPos(hwnd, None, x, floor, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
                    s.win_x.store(x, SeqCst);
                    s.win_y.store(floor, SeqCst);
                }
                perch = id.and_then(|id| wins.iter().find(|r| r.id == id)).map(|r| (r.id, x - r.x as i32));
            }
        }
        for (t, a) in std::mem::take(&mut *s.say.lock().unwrap()) { match a { Some(a) => pet.talk.show_action(&t, 0.0, &a), None => pet.talk.show_default(&t) } }
        let now_song = s.music.lock().unwrap().clone();
        if now_song != last_song { crate::bar::PLAYING.store(now_song.as_ref().is_some_and(|m| m.playing), SeqCst); log(&format!("spotify {}", now_song.as_ref().map_or("none", |m| if m.playing { "playing" } else { "paused" }))); last_song = now_song; if tuck_anim.is_none() { pet.on_music(&mut rig, last_song.as_ref()); } }
        let typed: Vec<String> = std::mem::take(&mut *s.chat_in.lock().unwrap());
        if s.stop_drive.swap(false, SeqCst) { if let Some(mut d) = drive.take() { d.kill(); log("drive: stopped from the menu"); pet.chat_error(&mut rig, "Claude stopped."); } }
        for text in typed {
            pet.chat_sent(&mut rig);
            // main.js musicWord: a message that is only "next", "skip", "pause"... goes to Spotify instead of her chat
            let w = text.trim().trim_end_matches(['.', '!']).to_lowercase();
            let w = w.strip_suffix(" song").or_else(|| w.strip_suffix(" track")).unwrap_or(&w);
            if let Some(a) = match w { "next" | "skip" => Some("next"), "previous" | "prev" | "back" => Some("prev"), "pause" | "play" | "resume" => Some("toggle"), _ => None } { music(a); continue; }
            // Drive mode: explicit only ("/cc ..." or "/claude ..."); everything else is her own chat
            if let Some(cc) = text.strip_prefix("/cc ").or_else(|| text.strip_prefix("/claude ")).map(str::trim).filter(|t| !t.is_empty()) {
                if drive.is_none() {
                    let dir = cc_dir(&set);
                    let resume = set.get("ccSessions").and_then(|m| m.get(dir.to_string_lossy().as_ref())).and_then(|v| v.as_str()).map(str::to_owned);
                    match crate::drive::Drive::start(&dir, resume, lilith_core::receiver::port_from_env(), drive_tx.clone()) {
                        Ok(d) => { log(&format!("drive: claude started in {}", dir.display())); panel_add(hwnd, &format!("\n=== Claude in {} ===\n", dir.display())); session_ok.clear(); drive = Some(d); }
                        Err(e) => { log(&format!("drive: {e}")); pet.chat_error(&mut rig, &e); }
                    }
                }
                if let Some(d) = drive.as_mut() { panel_add(hwnd, &format!("\n> {cc}\n")); if let Err(e) = d.send(cc) { log(&format!("drive send: {e}")); } }
                continue;
            }
            // Claude is open: its desktop app or native CLI is running (claude-presence.js), Drive is on, or a hook spoke
            // in the last 30 min (an npm-installed CLI runs as node.exe, which only its command line would tell apart)
            let open = drive.is_some() || last_hook.is_some_and(|t| t.elapsed().as_secs() < 1800) || crate::desk::claude_open();
            if chat_mode != Some(open) { history.clear(); chat_mode = Some(open); }
            let mode = if open { lilith_core::prompts::CLAUDE_OPEN } else { lilith_core::prompts::CLAUDE_CLOSED };
            let mut msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{mode}") })];
            msgs.extend(history.iter().cloned());
            msgs.push(serde_json::json!({ "role": "user", "content": text }));
            chat_turn += 1;
            chat_user = text;
            crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
        }
        while let Ok((turn, ev)) = chat_rx.try_recv() {
            if turn != chat_turn { continue; }   // a newer message replaced this reply
            match ev {
                crate::chat::ChatEv::Start => pet.chat_start(&mut rig),
                crate::chat::ChatEv::Token(t) => pet.chat_token(&t),
                crate::chat::ChatEv::End(_) if turn == narrate_turn => {   // narration: not part of her chat history; a click shows Claude's reply
                    pet.chat_end(&mut rig);
                    log(&format!("claude: narrated ({} chars)", pet.talk.shown_text().map_or(0, |b| b.chars().count())));
                    if let Some(t) = pet.talk.shown_text().map(str::to_owned) { let more = lilith_life::i18n::t(&lang, "claude.clickReply", &[]); pet.talk.show_action(&format!("{t}\n{more}"), 15_000.0, "reply"); }
                }   // narration: not part of her chat history
                crate::chat::ChatEv::Error(ref e, _) if turn == narrate_turn => { log(&format!("claude: narration failed: {e}")); let t = lilith_life::i18n::t(&lang, "claude.finished", &[]); pet.talk.show_action(&t, 15_000.0, "reply"); }
                crate::chat::ChatEv::End(full) => {
                    pet.chat_end(&mut rig);
                    history.push(serde_json::json!({ "role": "user", "content": std::mem::take(&mut chat_user) }));
                    history.push(serde_json::json!({ "role": "assistant", "content": full }));
                    let n = history.len(); if n > 20 { history.drain(..n - 20); }
                }
                crate::chat::ChatEv::Error(m, a) => { pet.chat_error(&mut rig, &m); if let Some(a) = a { pet.talk.show_action(&m, 0.0, &a); } }
            }
        }
        while let Ok(ev) = drive_rx.try_recv() {
            use lilith_cc::Event as E;
            match ev {
                crate::drive::DriveEv::Cc(E::SystemInit { session_id, model, .. }) => {
                    log(&format!("drive: session {session_id} {}", model.unwrap_or_default()));
                    if let Some(d) = &drive { crate::menu::remember_session(&d.dir.to_string_lossy(), &session_id); }
                }
                crate::drive::DriveEv::Cc(E::AssistantDelta { text }) => { panel_add(hwnd, &text); drive_text.push_str(&text); }   // Claude's words: the panel; she narrates at the end
                crate::drive::DriveEv::Cc(E::ToolUse { name, input, .. }) => {
                    panel_add(hwnd, &format!("\n[{name}] {}\n", crate::drive::what(&input)));
                    turn_log.tool(&name, &input);
                    last_hook = Some(Instant::now());
                    pet.on_claude(&mut rig, &serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": name, "tool_input": input }));
                }
                crate::drive::DriveEv::Cc(E::ToolResult { is_error: true, .. }) => { panel_add(hwnd, "[tool error]\n"); turn_log.errors += 1; pet.claude_worried(&mut rig) }
                crate::drive::DriveEv::Cc(E::PermissionRequest { request_id, tool_name, input }) => {
                    log(&format!("drive: permission asked for {tool_name}"));
                    panel_add(hwnd, &format!("\n[permission?] {tool_name}: {}\n", crate::drive::what(&input)));
                    // "Allow for this session" covers that tool until Claude restarts; Bash is always asked
                    if tool_name.starts_with("mcp__lilith__") || (tool_name != "Bash" && session_ok.contains(&tool_name)) {   // her own tools are always fine
                        if let Some(d) = drive.as_mut() { d.answer(&request_id, lilith_cc::Decision::Allow, &input); }
                        panel_add(hwnd, "[allowed for this session]\n");
                    } else { asks.push_back((request_id, tool_name, input)); }
                }
                crate::drive::DriveEv::Cc(E::Result { is_error, cost_usd, duration_ms, .. }) => {
                    panel_add(hwnd, &format!("\n--- {} ${} {:.1} s ---\n", if is_error { "error" } else { "done" }, cost_usd.map_or("?".into(), |c| format!("{c:.4}")), duration_ms.unwrap_or(0) as f64 / 1000.0));
                    log(&format!("drive: result error={is_error} cost_usd={} ms={}", cost_usd.map_or("?".into(), |c| format!("{c:.4}")), duration_ms.unwrap_or(0)));
                    // her own words about the turn, from facts only; Claude's reply waits behind a click on her bubble
                    pet.claude_reply = std::mem::take(&mut drive_text);
                    let facts = std::mem::take(&mut turn_log).summary(is_error, cost_usd, duration_ms.unwrap_or(0) as f64 / 1000.0);
                    chat_turn += 1;
                    narrate_turn = chat_turn;
                    let msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{}", lilith_core::prompts::CLAUDE_NARRATE) }), serde_json::json!({ "role": "user", "content": facts })];
                    crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
                }
                crate::drive::DriveEv::Cc(_) => {}
                crate::drive::DriveEv::Exited => { log("drive: claude exited"); panel_add(hwnd, "\n=== Claude exited ===\n"); drive = None; turn_log = Default::default(); drive_text.clear(); }
            }
        }
        // permission card: one ask at a time; 2 minutes unanswered (or Claude gone) = deny
        if let Some((id, tool, input, t)) = &asking {
            let gone = drive.is_none();
            if gone || t.elapsed().as_secs() >= 120 {
                log(&format!("drive: permission {}", if gone { "dropped (Claude exited)" } else { "denied (timed out)" }));
                if let Some(d) = drive.as_mut() { d.answer(id, lilith_cc::Decision::Deny, input); panel_add(hwnd, &format!("[{tool} denied: no answer in 2 min]\n")); }
                asking = None;
                pet.talk.dismiss();
                *s.card.lock().unwrap() = None;
                unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_CARD, WPARAM(0), LPARAM(0)); }
            }
        }
        if drive.is_none() { asks.clear(); }
        if asking.is_none() { if let Some((id, tool, input)) = asks.pop_front() {
            if pet.tucked { want_tuck = Some((false, false)); }
            pet.talk.show(&crate::drive::ask_text(&tool, &input), 120_000.0);
            let mut b = vec![("Allow".to_owned(), "allow".to_owned()), ("Deny".to_owned(), "deny".to_owned())];
            if tool != "Bash" { b.push(("Allow for this session".to_owned(), "session".to_owned())); }
            *s.card.lock().unwrap() = Some(pet::opening::CardReq { card: pet::opening::Card::Buttons(b), error: format!("Claude wants to use {tool}"), ok: String::new(), skip: String::new() });
            unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_CARD, WPARAM(0), LPARAM(0)); }
            asking = Some((id, tool, input, Instant::now()));
        } }
        s.driving.store(drive.is_some(), SeqCst);
        while let Ok(evt) = s.hooks.lock().unwrap().try_recv() {
            if evt["hook_event_name"] == "LilithMcp" { log(&format!("mcp {}", evt["tool"].as_str().unwrap_or(""))); if tuck_anim.is_none() { pet.on_mcp(&mut rig, &evt); } continue; }
            last_hook = Some(Instant::now());
            log(&format!("claude {} {}{}", evt["hook_event_name"].as_str().unwrap_or(""), evt["tool_name"].as_str().unwrap_or(""), if pet.tucked { " (tucked, ignored)" } else { "" }));
            note_file(&s.files, &evt);
            if tuck_anim.is_none() { pet.on_claude(&mut rig, &evt); }
            // main.js: a finished task becomes one line in her voice (Ollama); a click on the bubble shows Claude's reply
            let reply = evt["last_assistant_message"].as_str().unwrap_or("").trim();
            if evt["hook_event_name"] == "Stop" && !reply.is_empty() && !pet.tucked && !pet.demo_on() {
                pet.claude_reply = reply.to_owned();
                let profile = set.get("profile").and_then(lilith_core::profile::clean);
                let user = profile.map_or_else(|| std::env::var("USERNAME").unwrap_or_else(|_| "you".into()), |p| p.name);
                let ask = format!("Claude just finished a task and said this:\n\"\"\"{}\"\"\"\nTell {user} in one short sentence, in your voice, what Claude did.", reply.chars().take(2500).collect::<String>());
                chat_turn += 1;
                narrate_turn = chat_turn;
                let msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{}", lilith_core::prompts::CLAUDE_OPEN) }), serde_json::json!({ "role": "user", "content": ask })];
                crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
            }
        }
        pet.bar_open = crate::bar::BAR_TOP.load(SeqCst) != i32::MAX;
        if let pet::Act::StartDrag { grab } = pet.tick(&mut rig, &view, (cur.x, cur.y), dt) {
            if fall.take().is_some() { pet.caught(); }   // caught mid-fall
            s.grab_x.store(grab.0, SeqCst);
            s.grab_y.store(grab.1, SeqCst);
            s.dragging.store(true, SeqCst);
        }
        if let Some(c) = pet.card.take() { *s.card.lock().unwrap() = Some(c); pet.card_close = false; unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_CARD, WPARAM(0), LPARAM(0)); } }
        if std::mem::take(&mut pet.card_close) { *s.card.lock().unwrap() = None; unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_CARD, WPARAM(0), LPARAM(0)); } }
        if desk_check.is_some_and(|t| t.elapsed().as_secs() >= 15) && !pet.setup_on() { desk_check = None; if set.get("profile").is_some_and(|p| !p.is_null()) { if let Some(n) = desk_count() { pet.desk_changed(&rip_dir(), n); } } }
        if let Some(l) = pet.lang_out.take() { crate::menu::set_value("lang", l.into()); }   // setup's language step: lines reload on the settings change
        if let Some(p) = pet.profile_out.take() { crate::menu::set_value("profile", p); log("profile saved"); }
        // resize: stand up first (sofa, bed, sitting on an edge change the window themselves), wait out drags, falls, tucks
        if s.size_req.swap(false, SeqCst) { size_want = true; }
        if size_want && !pet.tucked && tuck_anim.is_none() && !s.dragging.load(SeqCst) && fall.is_none() {
            let seated = matches!(pet.activity, Some(pet::Activity::Chair | pet::Activity::Sleep | pet::Activity::Waking | pet::Activity::Sit | pet::Activity::Lie));
            if rig.frame.is_some() || sit_px != 0 || sit_up != 0 || seated { pet.end_activity(&mut rig); }
            else if !pet.frame_dirty && pet.sit_req.is_none() {
                size_want = false;
                let (b, _, _) = initial_bounds(&set);
                let (tw, th) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
                let (hv, v) = grow.map_or((h as f64, 0.0), |g| (g.0, g.1));
                let (ww, wh) = (w.max(tw), h.max(th));
                if (ww, wh) != (w, h) {   // bigger window first, invisibly: she keeps her drawn size (vis) in it
                    let (x, y) = (s.win_x.load(SeqCst) + w as i32 / 2 - ww as i32 / 2, s.win_y.load(SeqCst) + h as i32 - wh as i32);
                    move_at_present = Some((x, y, ww as i32, wh as i32));
                    s.win_x.store(x, SeqCst);
                    s.win_y.store(y, SeqCst);
                    prev_pos = (x, y);
                    (w, h) = (ww, wh);
                    gfx.resize(w, h).map_err(|e| format!("resize: {e}"))?;
                }
                grow = Some((hv, v, tw, th));
                size_from.get_or_insert(h);
                let feet = (s.win_x.load(SeqCst) as f64 + w as f64 / 2.0, (s.win_y.load(SeqCst) + h as i32) as f64);
                grow_stats = Some(grow_stats.unwrap_or((feet, 0.0, 0.0, 0)));
                rig.vis = hv / h as f64;
                let want_tex = rig::texture_scale(th as f64, QUALITY.load(SeqCst));
                if want_tex != scale_tex {   // new texture detail decodes while she scales; old pages show until each arrives
                    scale_tex = want_tex;
                    let (k, job) = rig.page_job(want_tex);
                    let (tx, rx) = std::sync::mpsc::channel();
                    tex_rx = Some(rx);
                    std::thread::spawn(move || for (i, path) in job {
                        let Ok(mut p) = rig::decode_scaled(&path, k) else { continue };
                        if let Some(px) = p.rgba.take() { p.bc3 = Some(rig::to_bc3(&px, p.w, p.h)); }
                        if tx.send((k, i, p)).is_err() { return; }
                    });
                }
                log(&format!("size -> {tw}x{th} (window {w}x{h}, textures {}%)", scale_tex * 100.0));
            }
        }
        if let Some(rx) = &tex_rx {   // a few pages a frame: one upload never takes a whole frame
            let mut done = false;
            for _ in 0..3 { match rx.try_recv() { Ok((k, i, p)) => rig.swap_page(k, i, p), Err(std::sync::mpsc::TryRecvError::Empty) => break, Err(_) => { done = true; break; } } }
            upload(&mut gfx, &mut rig)?;
            if done { tex_rx = None; }
        }
        if grow.is_some() && (rig.frame.is_some() || sit_px != 0 || sit_up != 0 || tuck_anim.is_some() || s.dragging.load(SeqCst) || fall.is_some()) {
            // something else took the window over mid-resize: she shows at its size now, and the resize runs again afterwards
            (grow, rig.vis, size_want) = (None, 1.0, true);
        }
        if let Some((hv, v, tw, th)) = grow.as_mut() {
            // critically damped spring (no overshoot, ~0.35 s): x'' = w^2 (target - x) - 2 w x'
            let (om, dts) = (16.0, dt.min(1.0 / 30.0));
            *v += (om * om * (*th as f64 - *hv) - 2.0 * om * *v) * dts;
            *hv += *v * dts;
            rig.vis = *hv / h as f64;
            follow_n = 3;
            if let Some((f0, drift, worst_dt, n)) = grow_stats.as_mut() {   // where her feet are drawn: window bottom centre (camera)
                let f = (s.win_x.load(SeqCst) as f64 + w as f64 / 2.0, (s.win_y.load(SeqCst) + h as i32) as f64);
                *drift = drift.max((f.0 - f0.0).abs().max((f.1 - f0.1).abs()));
                *worst_dt = worst_dt.max(dt);
                *n += 1;
            }
            if (*th as f64 - *hv).abs() < 0.5 && v.abs() < 2.0 {   // settled: the window shrinks to her once, feet kept
                let (tw, th) = (*tw, *th);
                let (x, y) = (s.win_x.load(SeqCst) + w as i32 / 2 - tw as i32 / 2, s.win_y.load(SeqCst) + h as i32 - th as i32);
                move_at_present = Some((x, y, tw as i32, th as i32));
                s.win_x.store(x, SeqCst);
                s.win_y.store(y, SeqCst);
                prev_pos = (x, y);
                (w, h, normal_w, normal_h) = (tw, th, tw, th);
                gfx.resize(w, h).map_err(|e| format!("resize: {e}"))?;
                rig.vis = 1.0;
                grow = None;
                snap_settled = true;
                let f = (x as f64 + tw as f64 / 2.0, (y + th as i32) as f64);
                let (f0, drift, worst_dt, n) = grow_stats.take().unwrap_or(((f.0, f.1), 0.0, 0.0, 0));
                let drift = drift.max((f.0 - f0.0).abs().max((f.1 - f0.1).abs()));
                log(&format!("size settled {tw}x{th} at {x},{y}: {n} frames, worst frame {:.1} ms, feet drift {drift:.1} px", worst_dt * 1000.0));
                // the game's Grow / Shrink / MaxSize lines (1.0.3 fired them after its reload), once per resize
                if let Some(from) = size_from.take().filter(|&f| f != th) {
                    let frac = set.get("sizeFrac").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                    let max = frac >= lilith_core::settings::SIZE_MAX - 1e-3 || (frac == 0.0 && crate::menu::str_of(&set, "size") == "large");
                    pet.size_said(&mut rig, if th < from { "Shrink" } else if max { "MaxSize" } else { "Grow" });
                }
            }
        }
        // sofa / bed: a window sized to the pose, feet still on the floor; she vanishes for the jump (pet.js poof)
        if follow_n > 0 { follow_n -= 1; unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_FOLLOW, WPARAM(0), LPARAM(0)); } }
        if std::mem::take(&mut pet.frame_dirty) && tuck_anim.is_none() {
            reframe(hwnd, s, &rig, &mut gfx, (&mut w, &mut h), &mut normal_rect, (normal_w, normal_h))?;
            perch = None;
            prev_pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
            if s.dragging.load(SeqCst) { s.grab_x.store(w as i32 / 2, SeqCst); s.grab_y.store(h as i32 / 3, SeqCst); }   // picked up off the sofa / out of bed: held by her middle
            else { poof = 0.0; burst_req = true; }
        }
        poof += dt;
        if tuck_anim.is_none() { alpha = ((poof - POOF_HIDE) / POOF_FADE).clamp(0.0, 1.0) as f32; }
        // walk: root motion moves the window; she stops at the screen edge (main.js walk-step)
        let step = std::mem::take(&mut pet.walk_step);
        if step != 0 {
            if perch.is_some() || fall.is_some() || s.dragging.load(SeqCst) || tuck_anim.is_some() { pet.stop_walk(&mut rig); }
            else {
                let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
                let wa = work_area_at(hwnd);
                let nx = (x + step).clamp(wa.left, (wa.right - w as i32).max(wa.left));
                if nx != x {
                    unsafe { let _ = SetWindowPos(hwnd, None, nx, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
                    s.win_x.store(nx, SeqCst);
                    prev_pos.0 = nx;   // her own steps, not a shove: no hair swing
                }
                if nx == wa.left || nx == wa.right - w as i32 { pet.stop_walk(&mut rig); }
            }
        }
        pet.perched = perch.is_some();
        if let Some((f, x, id)) = fall.as_mut() {
            let landed = f.step(dt);
            let y = f.y.round() as i32;
            unsafe { let _ = SetWindowPos(hwnd, None, *x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
            s.win_x.store(*x, SeqCst);
            s.win_y.store(y, SeqCst);
            if landed {
                let (x, id) = (*x, *id);
                fall = None;
                perch = id.and_then(|id| wins.iter().find(|r| r.id == id)).map(|r| (r.id, x - r.x as i32));
                pet.landed(&mut rig, perch.is_some());
            }
        }

        if let Some(on) = pet.tuck_req.take() { want_tuck = Some((on, false)); }
        if act_tuck_at.is_some_and(|t: Instant| t.elapsed().as_secs() >= 4) { act_tuck_at = None; want_tuck = Some((!pet.tucked, false)); }   // test aid: --act tuck, 4 s in
        if let Some((on, auto)) = want_tuck.take() {
            if !auto && !on && auto_tucked { auto_tucked = false; full_dismissed = true; }   // you woke her during a fullscreen: stays out until it ends
            if auto && on && pet.setup_on() { /* the opening runs to its end; she hides once it's done */ }
            else if tuck_anim.is_some() { pending_tuck = Some(on); }
            else if on != pet.tucked && !s.dragging.load(SeqCst) && fall.is_none() {
                let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
                let (to, right) = if on {
                    tuck_return = Some((x, y));
                    tuck_rect(x + w as i32 / 2, y + h as i32 / 2, normal_h as i32)
                } else {
                    let (rx, ry) = tuck_return.unwrap_or((x, y));
                    (untuck_rect(rx, ry, normal_w as i32, normal_h as i32), false)
                };
                if on && auto { auto_tucked = true; }
                perch = None;
                pet.tuck_start(&mut rig, on);
                if std::mem::take(&mut pet.frame_dirty) { rig.frame = None; normal_rect = None; }   // the tuck move sets the size itself
                if pet.sit_req.take().is_some() { rig.seat_shift = 0.0; rig.head_up = 0.0; (sit_px, sit_up) = (0, 0); }
                s.tucked.store(on, SeqCst);
                tuck_anim = Some(TuckAnim { on, t: 0.0, to, right, moved: false });
                burst_req = true;
            }
        }
        if let Some(a) = tuck_anim.as_mut() {
            a.t += dt;
            if !a.moved && a.t >= TUCK_MOVE {
                a.moved = true;
                let r = a.to;
                unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
                s.win_x.store(r.left, SeqCst);
                s.win_y.store(r.top, SeqCst);
                prev_pos = (r.left, r.top);   // a teleport, not motion: no hair swing
                w = (r.right - r.left) as u32;
                h = (r.bottom - r.top) as u32;
                gfx.resize(w, h).map_err(|e| format!("resize: {e}"))?;
                pet.tuck_done(&mut rig, a.on, a.right);
                sparks.clear();   // the old ones were in the old spot
                burst_req = true;
            }
            alpha = if a.moved { ((a.t - TUCK_MOVE) / TUCK_FADE).min(1.0) as f32 } else { (1.0 - a.t / TUCK_FADE).max(0.0) as f32 };
            if a.moved && a.t >= TUCK_MOVE + TUCK_FADE {
                tuck_anim = None;
                alpha = 1.0;
                if let Some(p) = pending_tuck.take() { want_tuck = Some((p, true)); }
            }
        }

        // the desktop: windows to stand on (every 150 ms), the app in front (every second)
        if desk_t.elapsed().as_millis() >= 150 {
            desk_t = Instant::now();
            wins = desk.lock().map(|g| g.0.clone()).unwrap_or_default();
            if let Some((id, dx)) = perch {
                if s.dragging.load(SeqCst) || fall.is_some() { perch = None; }
                else {
                    match wins.iter().find(|r| r.id == id) {
                        Some(r) if !r.max => {
                            let (nx, ny) = (r.x as i32 + dx, r.y as i32 + sit_px - h as i32);
                            if (nx, ny) != (s.win_x.load(SeqCst), s.win_y.load(SeqCst)) {
                                unsafe { let _ = SetWindowPos(hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
                                s.win_x.store(nx, SeqCst);
                                s.win_y.store(ny, SeqCst);
                            }
                        }
                        _ => { perch = None; drop_now = true; }   // closed, minimised or maximised
                    }
                }
            }
        }
        if fg_t.elapsed().as_millis() >= 1000 {
            fg_t = Instant::now();
            let fg = desk.lock().ok().and_then(|g| g.1.clone());
            if fg != last_fg {
                // titles never leave this block: only the kind / private flag go on
                let (exe, title) = fg.as_ref().map_or(("", ""), |f| (f.exe.as_str(), f.title.as_str()));
                let snipping = ["SnippingTool", "ScreenClippingHost", "ScreenSketch", "ScreenCaptureHost"].iter().any(|n| n.eq_ignore_ascii_case(exe));
                if !snipping {
                    let aware = crate::menu::flag(&set, "appAware");
                    let private = aware && lilith_core::apps::is_private(exe, title);
                    if private != fg_private { fg_private = private; pet.on_private(&mut rig, private); }
                    let kind = if aware { lilith_core::apps::app_kind(exe, title) } else { None };
                    if kind != fg_kind { fg_kind = kind; fg_since = Instant::now(); fg_told = false; }
                    // fullscreen (a game, a film, F11): she hides at the edge by herself and comes back when it ends
                    if let Some(f) = &fg {
                        if f.full != fg_full {
                            fg_full = f.full;
                            if f.full { if !pet.tucked && !full_dismissed && crate::menu::flag(&set, "hideFullscreen") { want_tuck = Some((true, true)); } }
                            else { full_dismissed = false; if auto_tucked { auto_tucked = false; want_tuck = Some((false, true)); } }
                        }
                    }
                    last_fg = fg;
                }
            }
            if let Some(k) = fg_kind {
                if !fg_told && fg_since.elapsed().as_secs() >= 8 {
                    fg_told = true;
                    if fg_said.get(k).is_none_or(|t: &Instant| t.elapsed().as_secs() >= 1800) { fg_said.insert(k, Instant::now()); pet.on_app(&mut rig, k); }
                }
            }
        }

        // drag: follow the cursor once per frame, right before this frame is drawn, so window and pixels move together
        if s.dragging.load(SeqCst) {
            let mut p = POINT::default();
            unsafe { let _ = GetCursorPos(&mut p); }
            let (x, y) = motion::drag_pos((p.x, p.y), (s.grab_x.load(SeqCst), s.grab_y.load(SeqCst)));
            if (x, y) != (s.win_x.load(SeqCst), s.win_y.load(SeqCst)) {
                unsafe { let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
                s.win_x.store(x, SeqCst);
                s.win_y.store(y, SeqCst);
            }
        }

        let (zoom, cx, cy) = rig.camera(w as f64, h as f64);   // again: a resize this frame changed w, h or rig.vis
        // hair physics: this frame's window motion, no IPC
        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        let (dx, dy) = motion::physics_delta(prev_pos, pos, dpi);
        prev_pos = pos;
        if dx != 0.0 || dy != 0.0 { rig.physics_translate(dx, dy, zoom); }

        if snap_dir.is_some() && (snap_at.is_some_and(|t: Instant| t.elapsed().as_secs() >= 3) || snap_settled) && !pet.tucked {
            (snap_at, snap_settled, snap_pose) = (None, false, true);
            rig.ctl.animation_state.clear_tracks();
            rig.ctl.skeleton.set_to_setup_pose();
            rig.update(0.0);
            rig.ctl.skeleton.update_world_transform(rusty_spine::Physics::Reset);   // hair at rest: snaps compare her size, not her sway
        } else { rig.update(dt as f32); }
        let rs = rig.renderables();

        // click-through outside her opaque pixels
        if !s.dragging.load(SeqCst) {
            let p = cur;
            let (lx, ly) = ((p.x - pos.0) as f64, (p.y - pos.1) as f64);
            let inside = lx >= 0.0 && ly >= 0.0 && lx < w as f64 && ly < h as f64;
            let on_bubble = bubble_hit.as_ref().is_some_and(|b| { let (x, y) = (lx as f32, ly as f32); x >= b.rect[0] && x < b.rect[2] && y >= b.rect[1] && y < b.rect[3] });
            BUBBLE_HOVER.store(inside && on_bubble && bubble_hit.as_ref().is_some_and(|b| b.max_scroll > 0.0), SeqCst);
            let now_hover = inside && (on_bubble || {
                let wx = cx + (lx - w as f64 / 2.0) * zoom;   // world x; a mirrored skeleton's vertices are already mirrored
                let wy = cy - (ly - h as f64 / 2.0) * zoom;
                rig::hit(&rs, &rig.pages, wx as f32, wy as f32)
            });
            if now_hover != hover {
                hover = now_hover;
                s.hover.store(hover, SeqCst);
                unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_HOVER, WPARAM(hover as usize), LPARAM(0)); }
            }
        }

        gfx.draw(&rs, (zoom, cx, cy), false, alpha).map_err(|e| format!("draw: {e}"))?;
        // watchdog: she "vanished but kept talking" (2026-12-20). Log what the frame looked like when nothing of her is on screen.
        {
            let sx = |vx: f32| (vx as f64 - cx) / zoom + w as f64 / 2.0;
            let sy = |vy: f32| h as f64 / 2.0 - (vy as f64 - cy) / zoom;
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for v in rs.iter().flat_map(|r| r.vertices.iter()) { let (x, y) = (sx(v[0]), sy(v[1])); x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); }
            let on_screen = !unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) }.is_invalid();
            let on = on_screen && alpha > 0.01 && x1 > 0.0 && y1 > 0.0 && x0 < w as f64 && y0 < h as f64;
            match (on, unseen_since) {
                (false, None) => unseen_since = Some(Instant::now()),
                (false, Some(t)) if !unseen_logged && t.elapsed().as_secs_f64() > 1.5 => {
                    unseen_logged = true;
                    log(&format!("UNSEEN on_screen {on_screen} alpha {alpha:.2} poof {poof:.2} tuck {} tucked {} bbox {x0:.0},{y0:.0}..{x1:.0},{y1:.0} in {w}x{h} at {},{} cam {zoom:.3},{cx:.1},{cy:.1} seat {:.1} head_up {:.1} vis {:.3} frame {:?} anim {:?} parts {}",
                        tuck_anim.is_some(), pet.tucked, s.win_x.load(SeqCst), s.win_y.load(SeqCst), rig.seat_shift, rig.head_up, rig.vis, rig.frame, rig.current(rig::T_BODY).map(|c| c.1), rs.len()));
                }
                (true, Some(_)) => { if unseen_logged { log("seen again"); } (unseen_since, unseen_logged) = (None, false); }
                _ => {}
            }
        }
        if let Some(dir) = snap_dir.as_ref().filter(|_| snap_pose) {   // test aid: her setup pose, no bubble, as rendered
            snap_pose = false;
            let f = dir.join(format!("{w}x{h}-{}.png", if snap_n == 0 { "start" } else { "resized" }));
            snap_n += 1;
            match gfx.snapshot(&f) { Ok(()) => log(&format!("snap {}", f.display())), Err(e) => log(&format!("snap failed: {e}")) }
            rig.idle();
        }
        if std::mem::take(&mut burst_req) {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for v in rs.iter().flat_map(|r| r.vertices.iter()) { x0 = x0.min(v[0]); x1 = x1.max(v[0]); y0 = y0.min(v[1]); y1 = y1.max(v[1]); }
            if x0 <= x1 {
                let px = |x: f32, y: f32| (w as f64 / 2.0 + (x as f64 - cx) / zoom, h as f64 / 2.0 - (y as f64 - cy) / zoom);
                let (a, b) = (px(x0, y1), px(x1, y0));
                let (a, b) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));   // a mirrored skeleton flips x
                sparks.extend(crate::motion::burst(&mut || spark_rng.f(), (a.0, a.1, b.0, b.1), dpi));
                spark_t = 0.0;
            }
        }
        if !sparks.is_empty() {
            spark_t += dt.min(0.05);   // the first frame's dt can hold the whole load
            if spark_t > crate::motion::SPARK_LIFE { sparks.clear(); }
            let list: Vec<crate::gfx::Spark> = sparks.iter().filter_map(|k| k.at(spark_t)).map(|(x, y, size, rot, opacity)| crate::gfx::Spark { x: x as f32, y: y as f32, size: size as f32, rot: rot as f32, opacity: opacity as f32, dot: false }).collect();
            let dots: Vec<bool> = sparks.iter().filter(|k| k.at(spark_t).is_some()).map(|k| k.dot).collect();
            let list: Vec<crate::gfx::Spark> = list.into_iter().zip(dots).map(|(k, dot)| crate::gfx::Spark { dot, ..k }).collect();
            if let Err(e) = gfx.sparks(&list) { log(&format!("sparks: {e}")); sparks.clear(); }
        }
        let top = rs.iter().flat_map(|r| r.vertices.iter()).map(|v| v[1]).fold(f32::MIN, f32::max) as f64;
        s.head_y.store((h as f64 / 2.0 - (top - cy) / zoom) as i32, SeqCst);
        let wheel_n = BUBBLE_WHEEL.swap(0, SeqCst);
        if let Some(b) = &bubble_hit { chip_scroll = (chip_scroll - wheel_n as f32 * b.row).clamp(0.0, b.max_scroll); }
        bubble_hit = None;
        BUBBLE_TOP.store(i32::MAX, SeqCst);
        if let Some((text, opacity)) = pet.talk.bubble() {
            // bottom edge 10 px above the top of her hair (pet.js layoutUi)
            let bar = crate::bar::BAR_TOP.load(SeqCst);
            let under = if bar == i32::MAX { f64::MAX } else { (bar - s.win_y.load(SeqCst)) as f64 - 3.0 * dpi };   // above the open bar
            let bottom = (h as f64 / 2.0 - (top - cy) / zoom - 10.0 * dpi).min(under) as f32;
            let chips = pet.talk.chips();
            let key = chips.join("\n");
            if key != chip_key { chip_key = key; chip_scroll = 0.0; }   // a new menu starts at its top
            let action = pet.talk.action().is_some();
            match gfx.bubble(&crate::gfx::Bubble { text, bottom, opacity, dpi: dpi as f32, chips: &chips, action, scroll: chip_scroll }) { Ok(hit) => { BUBBLE_TOP.store(s.win_y.load(SeqCst) + hit.rect[1] as i32, SeqCst); bubble_hit = Some(hit) } Err(e) => log(&format!("bubble: {e}")) }
        }
        gfx.present().map_err(|e| format!("present: {e}"))?;
        if let Some((x, y, ww, wh)) = move_at_present.take() {
            // the window and the frame drawn for it must reach the same composition. With one frame queued, Present
            // returns once the last frame is on screen, so this frame shows at the next refresh, as does a move made now.
            // Moved before the frame, DWM showed the old frame in the new rect (she vanished for 2 refreshes at 144 fps).
            unsafe { let _ = SetWindowPos(hwnd, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE); }
        }
        // frame-rate cap (tray Settings > Frame rate): absolute deadlines keep the average exact; Present's vsync
        // wait lands each frame on the next refresh. 2 ms early so that wait, not the sleep, decides the refresh.
        let period = std::time::Duration::from_secs_f64(1.0 / crate::menu::FPS.load(SeqCst).max(1) as f64);
        let now = std::time::Instant::now();
        next_frame = if now > next_frame + period { now } else { next_frame + period };   // fell behind: no catch-up burst
        if let Some(wait) = next_frame.checked_duration_since(now).and_then(|d| d.checked_sub(std::time::Duration::from_millis(2))) { std::thread::sleep(wait); }

        frames += 1;
        if stat_t.elapsed().as_secs() >= 10 {
            log(&format!("fps {:.1} worst frame {:.1} ms private {:.1} MB", frames as f64 / stat_t.elapsed().as_secs_f64(), worst * 1000.0, private_mb()));
            frames = 0;
            worst = 0.0;
            stat_t = Instant::now();
        }
    }
    day.save();
    Ok(false)
}
