//! Linux and macOS shell (win.rs's counterpart). Two threads, as on Windows:
//! - main thread: the winit event loop (macOS needs it there), clicks / keys / wheel, the tray menu and hotkeys.
//! - render thread (render.rs): her behaviour, Spine update + draw + present (vsync), moving the window.
//! What Windows shows in small windows of their own (the right-click bar, the wheel's pill, the chat box, cards) is
//! drawn inside her window here (ui.rs), so the platform part stays small. The Claude panel is a text file that
//! opens in your editor.
mod gpu;
mod render;
mod setup;
mod tray;
mod ui;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;

use crate::pet;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{Window, WindowId, WindowLevel};

pub use os::locale;

/// A rectangle in px (see os: physical px on X11, main-screen-scaled points on macOS).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
#[derive(Clone, Debug)]
pub struct Monitor { pub rect: R, pub work: R, pub scale: f64, pub primary: bool }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fg { pub exe: String, pub title: String, pub full: bool }

pub enum UserEv { Quit }

/// Main thread -> render thread: what happened on her window.
#[derive(Debug)]
pub enum Ev { Down(i32, i32), Up, Right, Move, Wheel(i32, bool), Text(String), Key(Key) }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key { Enter, Esc, Back, Tab, Up, Down }

/// State shared between the main and render threads (px).
pub struct Shared {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: Mutex<Option<wgpu::Surface<'static>>>,
    proxy: EventLoopProxy<UserEv>,
    size_req: AtomicBool,
    win_x: AtomicI32,
    win_y: AtomicI32,
    dragging: AtomicBool,
    grab_x: AtomicI32,
    grab_y: AtomicI32,
    input: Mutex<Vec<pet::Input>>,
    ev: Mutex<Vec<Ev>>,
    quit: AtomicBool,
    tucked: AtomicBool,
    pajamas: AtomicBool,
    reload: AtomicBool,
    chat_in: Mutex<Vec<String>>,
    chat_open: Mutex<Option<String>>,   // open the chat box with this text (menu Talk, hotkeys)
    files: Mutex<(Vec<(String, bool)>, String)>,
    say: Mutex<Vec<(String, Option<String>)>>,
    driving: AtomicBool,
    stop_drive: AtomicBool,
    hooks: Mutex<std::sync::mpsc::Receiver<serde_json::Value>>,
    error: Mutex<Option<String>>,
    music: crate::music::Now,
    mons: Mutex<Vec<Monitor>>,
    xid: AtomicU64,
}

static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
fn shared() -> &'static Arc<Shared> { SHARED.get().unwrap() }
pub(crate) fn monitors_cached() -> Vec<Monitor> { SHARED.get().map(|s| s.mons.lock().unwrap().clone()).unwrap_or_default() }

pub fn home() -> std::path::PathBuf { std::env::var_os("HOME").map(Into::into).unwrap_or_else(|| "/".into()) }
pub fn data_dir() -> std::path::PathBuf { os::data_dir() }
pub fn user_name() -> String { std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default() }
pub fn rip_dir() -> std::path::PathBuf { std::env::var_os("LILITH_RIP").map(Into::into).unwrap_or_else(|| home().join("LilithRip")) }

pub fn log_line(line: &str) {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut log = lilith_core::stability::Logger::new(dir.join("lilith.log"), 1 << 20, 60000, || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64));
    log.log(line);
    if std::env::var_os("LILITH_STDERR").is_some() { eprintln!("{line}"); }
}
fn log(line: &str) { log_line(line) }

pub fn fatal(msg: &str) { log(&format!("fatal: {msg}")); os::message("Lilith", msg, true); }

pub fn open_path(p: &str) { if !os::open(p) { log(&format!("open {p}: no opener")); } }

/// Claude Code's native CLI or the Claude desktop app (claude-presence.js), from an executable path or name.
pub(crate) fn claude_exe(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    (name == "claude" && (p.contains("/.local/bin/") || p.contains("/.local/share/claude/versions/") || !p.contains('/'))) || p.contains("/claude.app/contents/macos/")
}

fn monitor_at(mons: &[Monitor], x: i32, y: i32) -> usize {
    let d = |r: &R| { let dx = (r.left - x).max(x - r.right + 1).max(0); let dy = (r.top - y).max(y - r.bottom + 1).max(0); dx as i64 * dx as i64 + dy as i64 * dy as i64 };
    (0..mons.len()).min_by_key(|&i| d(&mons[i].rect)).unwrap_or(0)
}

/// Monitors as lilith-core Displays (DIP rects; id = index into the monitor list).
fn displays(mons: &[Monitor]) -> Vec<lilith_core::settings::Display> {
    use lilith_core::settings::{Display, Rect};
    let dip = |r: R, s: f64| Rect { x: r.left as f64 / s, y: r.top as f64 / s, width: (r.right - r.left) as f64 / s, height: (r.bottom - r.top) as f64 / s };
    mons.iter().enumerate().map(|(i, m)| Display { id: i.to_string(), bounds: dip(m.rect, m.scale), work_area: dip(m.work, m.scale),
        scale_factor: m.scale, size: ((m.rect.right - m.rect.left) as f64 / m.scale, (m.rect.bottom - m.rect.top) as f64 / m.scale) }).collect()
}

/// Initial bounds via lilith-core layout (DIP), in the chosen monitor's px; (rect, work area, scale).
fn initial_bounds(mons: &[Monitor], settings: &lilith_core::settings::Settings) -> (R, R, f64) {
    use lilith_core::settings::layout;
    let ds = displays(mons);
    let primary = mons.iter().position(|m| m.primary).unwrap_or(0).to_string();
    let (d, b) = layout(&ds, &primary, settings);
    let m = &mons[d.id.parse::<usize>().unwrap_or(0).min(mons.len() - 1)];
    let px = |v: f64, o: f64, p: i32| p + ((v - o) * m.scale).round() as i32;
    let (l, t) = (px(b.x, d.work_area.x, m.work.left), px(b.y, d.work_area.y, m.work.top));
    let r = R { left: l, top: t, right: l + 2 * (b.width * m.scale / 2.0).round() as i32, bottom: t + (b.height * m.scale).round() as i32 };
    (r, m.work, m.scale)
}

fn quality_of(s: &lilith_core::settings::Settings) -> i32 {
    match crate::menu::str_of(s, "quality").as_str() { "high" => 1, "low" => -1, _ => 0 }
}

/// One of her UI lines in the bubble (render thread picks it up).
fn say_key(key: &str, vars: &[(&str, &str)]) { say_key_action(key, vars, None) }
fn say_key_action(key: &str, vars: &[(&str, &str)], action: Option<String>) {
    let lang = crate::menu::str_of(&crate::menu::get(), "lang");
    shared().say.lock().unwrap().push((lilith_life::i18n::t(&lang, key, vars), action));
}

/// main.js launch: Claude Code / Codex in a terminal at Claude's last folder, or the web apps.
fn launch(what: &str) {
    match what {
        "claude-web" => { os::open("https://claude.ai/new"); return; }
        "chatgpt-web" => { os::open("https://chatgpt.com/"); return; }
        _ => {}
    }
    let (cmd, name, install, line) = if what == "claude" { ("claude", "Claude Code", "npm install -g @anthropic-ai/claude-code", "cli.claude") } else { ("codex", "Codex (ChatGPT CLI)", "npm install -g @openai/codex", "cli.codex") };
    let on_path = std::process::Command::new("sh").args(["-lc", &format!("command -v {cmd}")]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if !on_path { return say_key_action("cli.missing", &[("name", name), ("cmd", install)], Some(format!("copy:{install}"))); }
    let cwd = Some(shared().files.lock().unwrap().1.clone()).filter(|d| std::path::Path::new(d).is_dir()).unwrap_or_else(|| home().to_string_lossy().into_owned());
    say_key(line, &[]);
    if let Err(e) = os::terminal(&cwd, cmd) { log(&format!("launch {cmd}: {e}")); }
}

/// main.js music: Spotify transport off the UI thread, then what's playing in her bubble.
fn music(action: &'static str) {
    std::thread::spawn(move || {
        let lang = crate::menu::str_of(&crate::menu::get(), "lang");
        let t = |k: &str| lilith_life::i18n::t(&lang, k, &[]);
        let line = match crate::music::control(action) {
            Some(m) => format!("♪ {}{}{}", m.title, if m.artist.is_empty() { String::new() } else { format!(" — {}", m.artist) }, if m.playing { String::new() } else { t("spotify.paused") }),
            None => t("spotify.none"),
        };
        shared().say.lock().unwrap().push((line, None));
    });
}

/// Drive mode's folder: the picked one, else your home folder.
fn cc_dir(set: &lilith_core::settings::Settings) -> std::path::PathBuf {
    set.get("ccDir").and_then(|v| v.as_str()).map(std::path::PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(home)
}

/// The Claude panel: Drive's raw output, appended to a text file (kept under ~1 MB) that the menu opens.
fn panel_file() -> std::path::PathBuf { data_dir().join("claude-panel.txt") }
fn panel_add(t: &str) {
    use std::io::Write;
    let f = panel_file();
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > 1 << 20) {
        let all = std::fs::read_to_string(&f).unwrap_or_default();
        let cut = all.len() - (1 << 19);
        let cut = (cut..all.len()).find(|&i| all.is_char_boundary(i)).unwrap_or(0);
        let _ = std::fs::write(&f, &all[cut..]);
    }
    if let Ok(mut o) = std::fs::OpenOptions::new().create(true).append(true).open(&f) { let _ = o.write_all(t.as_bytes()); }
}

/// main.js 'bubble-click': what a click on her bubble does.
fn bubble_action(a: &str) {
    if let Some(t) = a.strip_prefix("copy:") { if os::clip(t) { say_key("copied", &[]); } }
    else if let Some(u) = a.strip_prefix("open:").filter(|u| u.starts_with("https://")) { os::open(u); }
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
    os::reveal(p);
}

/// Tray -> Copy log: the end of the log plus versions, for a bug report.
fn copy_log() {
    let text = std::fs::read_to_string(data_dir().join("lilith.log")).unwrap_or_default();
    let tail: Vec<&str> = text.lines().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
    let set = crate::menu::get();
    let head = format!("Lilith {} (Rust) | {} | lang {} | quality {}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, crate::menu::str_of(&set, "lang"), crate::menu::str_of(&set, "quality"));
    if os::clip(&(head + &tail.join("\n"))) { say_key("logCopied", &[]); }
}

/// The hook exe next to this one (lilith-hook), for Claude Code's settings.json.
fn hook_exe() -> std::path::PathBuf { std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("lilith-hook"))).unwrap_or_default() }

/// A pick from the tray menu (menu.rs pick(), shared with Windows).
fn on_pick(p: crate::menu::Pick, el: &ActiveEventLoop) {
    use crate::menu::Pick;
    let s = shared();
    match p {
        Pick::Launch(what) => launch(what),
        Pick::File(i) => if let Some((p, _)) = s.files.lock().unwrap().0.get(i).cloned() { show_file(&p) },
        Pick::CopyLog => copy_log(),
        Pick::Update => { os::open("https://github.com/khongorlol/lilith-desktop/releases/latest"); }
        Pick::Panel => open_path(&panel_file().to_string_lossy()),
        Pick::CcDir(d) => { crate::menu::set_value("ccDir", d.into()); s.stop_drive.store(true, SeqCst); }
        Pick::CcPick => if let Some(d) = os::pick_folder("Folder for Claude to work in") { crate::menu::set_value("ccDir", d.to_string_lossy().into_owned().into()); s.stop_drive.store(true, SeqCst); },
        Pick::CcNew => { crate::menu::forget_session(&cc_dir(&crate::menu::get()).to_string_lossy()); s.stop_drive.store(true, SeqCst); }
        Pick::Hook(on) => {
            let port = std::env::var("LILITH_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47824);
            let hook = hook_exe();
            let r = if on { if hook.is_file() { lilith_core::claude_hooks::install(&hook, &home(), port) } else { Err(lilith_core::claude_hooks::HookError::BadPath("lilith-hook is missing next to Lilith. Reinstall Lilith.")) } } else { lilith_core::claude_hooks::uninstall(&home()) };
            match r { Ok(_) => { crate::menu::set_value("claudeHook", on.into()); log(&format!("claude hook {}", if on { "installed" } else { "removed" })); } Err(e) => os::message("Lilith", &format!("Claude hook not changed: {e}"), true) }
        }
        Pick::None => {}
        Pick::Quit => { s.quit.store(true, SeqCst); el.exit(); }
        Pick::Tuck => s.input.lock().unwrap().push(pet::Input::Sys("tuck")),
        Pick::Demo(k) => s.input.lock().unwrap().push(pet::Input::Sys(k)),
        Pick::Resize => s.size_req.store(true, SeqCst),
        Pick::Setup => s.input.lock().unwrap().push(pet::Input::Sys("setup")),
        Pick::Talk => *s.chat_open.lock().unwrap() = Some(String::new()),
        Pick::StopClaude => s.stop_drive.store(true, SeqCst),
        Pick::Outfit(o) => s.input.lock().unwrap().push(pet::Input::Outfit(o)),
        Pick::Relayout | Pick::Reload => {
            // main.js place(): new bounds from the settings; the render thread starts over at the new size
            let set = crate::menu::get();
            render::QUALITY.store(quality_of(&set), SeqCst);
            let mons = s.mons.lock().unwrap().clone();
            let (b, _, _) = initial_bounds(&mons, &set);
            os::place(&s.window, b.left, b.top, Some(((b.right - b.left) as u32, (b.bottom - b.top) as u32)));
            s.win_x.store(b.left, SeqCst);
            s.win_y.store(b.top, SeqCst);
            s.reload.store(true, SeqCst);
        }
    }
}

struct Start { bounds: R, settings_quality: i32 }

struct App {
    start: Start,
    s: Option<Arc<Shared>>,
    render: Option<std::thread::JoinHandle<()>>,
    tray: Option<tray::Tray>,
    hotkeys: Option<(global_hotkey::GlobalHotKeyManager, [u32; 3])>,
    mods: winit::keyboard::ModifiersState,
    mon_t: Instant,
    wheel_px: f64,
    pressed: bool,
}

impl App {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let b = self.start.bounds;
        let (w, h) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
        let mut attrs = Window::default_attributes().with_title("Lilith").with_decorations(false).with_transparent(true).with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop).with_visible(false).with_active(false);
        #[cfg(target_os = "linux")]
        { attrs = attrs.with_inner_size(winit::dpi::PhysicalSize::new(w, h)).with_position(winit::dpi::PhysicalPosition::new(b.left, b.top)); }
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            let sc = self.s.as_ref().map_or(1.0, |_| 1.0) * os_scale();
            attrs = attrs.with_inner_size(winit::dpi::LogicalSize::new(w as f64 / sc, h as f64 / sc)).with_position(winit::dpi::LogicalPosition::new(b.left as f64 / sc, b.top as f64 / sc))
                .with_has_shadow(false).with_accepts_first_mouse(true);
        }
        let window = Arc::new(el.create_window(attrs).map_err(|e| format!("window: {e}"))?);
        os::prepare(&window);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env().with_display_handle(Box::new(window.clone())));
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("GPU surface: {e}"))?;
        let (hook_tx, hook_rx) = std::sync::mpsc::channel();
        let port = lilith_core::receiver::port_from_env();
        match lilith_core::receiver::start(port, hook_tx) { Ok(a) => log(&format!("hooks on {a}")), Err(e) => log(&format!("hook port {port} busy: {e}")) }
        let mons = os::monitors(window.scale_factor());
        let s = Arc::new(Shared {
            window: window.clone(), instance, surface: Mutex::new(Some(surface)), proxy: el_proxy(), size_req: AtomicBool::new(false),
            win_x: AtomicI32::new(b.left), win_y: AtomicI32::new(b.top), dragging: AtomicBool::new(false), grab_x: AtomicI32::new(0), grab_y: AtomicI32::new(0),
            input: Mutex::new(Vec::new()), ev: Mutex::new(Vec::new()), quit: AtomicBool::new(false), tucked: AtomicBool::new(false), pajamas: AtomicBool::new(false),
            reload: AtomicBool::new(false), chat_in: Mutex::new(Vec::new()), chat_open: Mutex::new(None), files: Mutex::new((Vec::new(), String::new())),
            say: Mutex::new(Vec::new()), driving: AtomicBool::new(false), stop_drive: AtomicBool::new(false), hooks: Mutex::new(hook_rx), error: Mutex::new(None),
            music: crate::music::watch(), mons: Mutex::new(mons), xid: AtomicU64::new(os::xid(&window)),
        });
        let _ = SHARED.set(s.clone());
        let arg = |name: &str| std::env::args().skip_while(|a| a != name).nth(1);
        if let Some(t) = arg("--chat") { s.chat_in.lock().unwrap().push(t); }   // test aid: one chat line at start, as if typed
        if let Some(a) = arg("--act") {
            let k: Option<&'static str> = match a.as_str() { "chair" => Some("act-chair"), "sleep" => Some("act-sleep"), "lie" => Some("act-lie"), "sit" => Some("act-sit"), "tour" => Some("demo-tour"), "reel" => Some("demo-reel"), "debug" => Some("demo-debug"), _ => None };
            if let Some(k) = k { s.input.lock().unwrap().push(pet::Input::Sys(k)); }
        }
        let _ = std::fs::write(panel_file(), "");
        self.tray = tray::Tray::start();
        self.hotkeys = hotkeys();
        render::QUALITY.store(self.start.settings_quality, SeqCst);
        let rs = s.clone();
        self.render = Some(std::thread::Builder::new().name("render".into()).spawn(move || if std::env::args().any(|a| a == "--window-test") { render::window_test(rs) } else { render::run(rs) }).map_err(|e| e.to_string())?);
        window.set_visible(true);
        os::place(&window, b.left, b.top, None);
        log(&format!("start {w}x{h} at {},{} ({})", b.left, b.top, std::env::consts::OS));
        self.s = Some(s);
        Ok(())
    }
}

static PROXY: Mutex<Option<EventLoopProxy<UserEv>>> = Mutex::new(None);
fn el_proxy() -> EventLoopProxy<UserEv> { PROXY.lock().unwrap().clone().unwrap() }
#[cfg(target_os = "macos")]
fn os_scale() -> f64 { os::monitors(1.0).first().map_or(1.0, |m| m.scale) }

/// Ctrl+Alt+C tuck, Ctrl+Alt+K Claude Drive, Ctrl+Alt+L talk (as on Windows).
fn hotkeys() -> Option<(global_hotkey::GlobalHotKeyManager, [u32; 3])> {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    let m = global_hotkey::GlobalHotKeyManager::new().map_err(|e| log(&format!("hotkeys: {e}"))).ok()?;
    let keys = [Code::KeyC, Code::KeyK, Code::KeyL].map(|c| HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), c));
    for (k, name) in keys.iter().zip(["Ctrl+Alt+C", "Ctrl+Alt+K", "Ctrl+Alt+L"]) { if m.register(*k).is_err() { log(&format!("{name} is taken by another app")); } }
    Some((m, keys.map(|k| k.id())))
}

impl ApplicationHandler<UserEv> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.s.is_some() { return; }
        if let Err(e) = self.create(el) { fatal(&e); el.exit(); }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEv) { match ev { UserEv::Quit => el.exit() } }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(s) = self.s.clone() else { return };
        let push = |e: Ev| s.ev.lock().unwrap().push(e);
        match event {
            WindowEvent::CloseRequested => { s.quit.store(true, SeqCst); el.exit(); }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => { self.pressed = true; let (x, y) = os::cursor(); push(Ev::Down(x, y)); }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => if std::mem::take(&mut self.pressed) { push(Ev::Up) },
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Right, .. } => push(Ev::Right),
            WindowEvent::CursorMoved { .. } => push(Ev::Move),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::MouseWheel { delta, .. } => {
                // 120 units a notch on Windows; here a line is a notch and ~40 pt of touchpad travel is one.
                // Touchpad deltas come in physical pixels (x2 on Retina) and keep coming while a fling coasts, so a
                // swipe over her while scrolling the window behind took the volume to 0: points, and a notch is 120 pt.
                let scale = self.s.as_ref().map_or(1.0, |s| s.window.scale_factor());
                self.wheel_px += match delta { MouseScrollDelta::LineDelta(_, y) => y as f64 * 40.0, MouseScrollDelta::PixelDelta(p) => p.y / scale / 3.0 };
                let n = (self.wheel_px / 40.0).trunc() as i32;
                self.wheel_px -= n as f64 * 40.0;
                if n != 0 { push(Ev::Wheel(n, self.mods.control_key() || self.mods.super_key())); }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let k = match &event.logical_key {
                    WKey::Named(NamedKey::Enter) => Some(Key::Enter), WKey::Named(NamedKey::Escape) => Some(Key::Esc), WKey::Named(NamedKey::Backspace) => Some(Key::Back),
                    WKey::Named(NamedKey::Tab) => Some(Key::Tab), WKey::Named(NamedKey::ArrowUp) => Some(Key::Up), WKey::Named(NamedKey::ArrowDown) => Some(Key::Down), _ => None,
                };
                match k {
                    Some(k) => push(Ev::Key(k)),
                    None => if let Some(t) = event.text.as_ref().filter(|t| !t.chars().any(char::is_control)) {
                        if !(self.mods.control_key() || self.mods.super_key()) { push(Ev::Text(t.to_string())); }
                    },
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(t)) => push(Ev::Text(t)),
            WindowEvent::Moved(p) => {
                #[cfg(target_os = "linux")]
                { s.win_x.store(p.x, SeqCst); s.win_y.store(p.y, SeqCst); }
                #[cfg(target_os = "macos")]
                let _ = p;
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(s) = self.s.clone() else { return };
        if s.quit.load(SeqCst) { el.exit(); return; }
        while let Ok(e) = tray_icon::menu::MenuEvent::receiver().try_recv() {
            if let Ok(id) = e.id.0.parse::<usize>() { let set = crate::menu::get(); on_pick(crate::menu::pick(id, &set), el); }
        }
        while let Ok(e) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
            let Some((_, ids)) = &self.hotkeys else { continue };
            if e.state != global_hotkey::HotKeyState::Pressed { continue; }
            if e.id == ids[0] { s.input.lock().unwrap().push(pet::Input::Sys("tuck")); }
            else if e.id == ids[1] { *s.chat_open.lock().unwrap() = Some("/cc ".into()); }
            else if e.id == ids[2] { *s.chat_open.lock().unwrap() = Some(String::new()); }
        }
        if let Some(t) = &mut self.tray { t.refresh(); }
        if self.mon_t.elapsed().as_secs() >= 2 {   // screens plugged in / out, a panel moved
            self.mon_t = Instant::now();
            let m = os::monitors(s.window.scale_factor());
            if !m.is_empty() { *s.mons.lock().unwrap() = m; }
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + std::time::Duration::from_millis(40)));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(s) = &self.s { s.quit.store(true, SeqCst); }
        if let Some(r) = self.render.take() { let _ = r.join(); }
    }
}

pub fn run() -> Result<(), String> {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
    if let Some(p) = std::env::args().skip_while(|a| a != "--mcp").nth(1) {   // lilith-mcp for a Drive session: stdio, no window
        crate::mcp::serve(p.parse().unwrap_or(lilith_core::receiver::DEFAULT_PORT));
        return Ok(());
    }
    if std::env::args().any(|a| a == "--unhook") {   // uninstall: take out Claude's hook only if it points at this install's lilith-hook
        let hook = hook_exe();
        let text = std::fs::read_to_string(home().join(".claude").join("settings.json")).unwrap_or_default();
        if !hook.as_os_str().is_empty() && text.contains(&*hook.to_string_lossy()) { let _ = lilith_core::claude_hooks::uninstall(&home()); }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--find-game") {   // test aid: the first-run game search, no UI
        let g = lilith_core::firstrun::find_game(std::env::var_os("LILITH_GAME").map(std::path::PathBuf::from).as_deref(), None, &lilith_core::firstrun::steam_roots());
        log(&format!("find-game: {:?}, rip missing {:?}", g, lilith_core::firstrun::rip_missing(&rip_dir())));
        return Ok(());
    }
    if std::env::args().any(|a| a == "--headless-test") { return render::headless_test(); }
    // one Lilith at a time: a lock the OS drops when she exits (or crashes)
    let _ = std::fs::create_dir_all(data_dir());
    let lock = std::fs::File::create(data_dir().join("instance.lock")).map_err(|e| e.to_string())?;
    if lock.try_lock().is_err() { log("already running"); return Ok(()); }

    let event_loop = os::event_loop()?;
    *PROXY.lock().unwrap() = Some(event_loop.create_proxy());
    let arg = |name: &str| std::env::args().skip_while(|a| a != name).nth(1);
    let mut settings = crate::menu::load();
    if settings.get("since").and_then(|v| v.as_f64()).is_none() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        crate::menu::set_value("since", now.into());
        settings = crate::menu::get();
    }
    if !std::env::args().any(|a| a == "--window-test") && !setup::prepare_rip(&rip_dir()) { return Ok(()); }   // first run: her files from your game, once
    if let Some(d) = arg("--display") { settings.insert("display".into(), d.into()); }
    let quality = match arg("--quality").as_deref() { Some("high") => 1, Some("low") => -1, Some(_) => 0, None => quality_of(&settings) };
    let mons = os::monitors(1.0);
    if mons.is_empty() { return Err("no screen found".into()); }
    for (i, m) in mons.iter().enumerate() { log(&format!("monitor {i}: {:?} work {:?} scale {} primary {}", m.rect, m.work, m.scale, m.primary)); }
    let (mut bounds, _, _) = initial_bounds(&mons, &settings);
    if let Some(x) = arg("--x").and_then(|v| v.parse::<i32>().ok()) { let w = bounds.right - bounds.left; bounds.left = x; bounds.right = x + w; }
    let mut app = App { start: Start { bounds, settings_quality: quality }, s: None, render: None, tray: None, hotkeys: None, mods: Default::default(), mon_t: Instant::now(), wheel_px: 0.0, pressed: false };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    if let Some(s) = app.s { if let Some(e) = s.error.lock().unwrap().take() { return Err(e); } }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn claude_paths() {
        assert!(super::claude_exe("/home/a/.local/bin/claude"));
        assert!(super::claude_exe("/home/a/.local/share/claude/versions/2.1.341/claude"));
        assert!(super::claude_exe("claude"));
        assert!(super::claude_exe("/Applications/Claude.app/Contents/MacOS/Claude"));
        assert!(!super::claude_exe("/usr/bin/notclaude"));
        assert!(!super::claude_exe("/opt/other/claude-helper"));
    }
}
