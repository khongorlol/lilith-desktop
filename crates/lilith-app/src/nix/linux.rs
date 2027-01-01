//! Linux (X11, and XWayland on Wayland desktops: a pet that walks and is dragged needs to place its own window,
//! which Wayland never allows): monitors and work areas, the cursor, idle time and the windows on the desktop over
//! one x11rb connection of our own.
use super::{Fg, Monitor, R};
use lilith_core::settings::WinRect;
use std::sync::OnceLock;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, AtomEnum, ConnectionExt as _, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST_STACKING, _NET_ACTIVE_WINDOW, _NET_WM_STATE, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_FULLSCREEN, _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_ABOVE, _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_DIALOG, _NET_FRAME_EXTENTS,
        _NET_WM_NAME, UTF8_STRING, _NET_WM_PID, _NET_WORKAREA, _NET_CURRENT_DESKTOP, _NET_WM_DESKTOP,
    }
}

struct X { c: RustConnection, root: u32, a: Atoms }

fn x() -> Option<&'static X> {
    static X: OnceLock<Option<X>> = OnceLock::new();
    X.get_or_init(|| {
        let (c, screen) = x11rb::connect(None).ok()?;
        let root = c.setup().roots[screen].root;
        let a = Atoms::new(&c).ok()?.reply().ok()?;
        Some(X { c, root, a })
    }).as_ref()
}

fn prop32(x: &X, win: u32, atom: u32, ty: impl Into<u32>) -> Vec<u32> {
    x.c.get_property(false, win, atom, ty, 0, 4096).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default()
}
fn prop_str(x: &X, win: u32, atom: u32, ty: impl Into<u32>) -> String {
    x.c.get_property(false, win, atom, ty, 0, 1024).ok().and_then(|c| c.reply().ok()).map(|r| String::from_utf8_lossy(&r.value).into_owned()).unwrap_or_default()
}

/// The window's X id (winit gives Xlib or XCB handles).
pub fn xid(w: &Window) -> u64 {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xlib(h)) => h.window as u64,
        Ok(RawWindowHandle::Xcb(h)) => h.window.get() as u64,
        _ => 0,
    }
}

/// Monitors (RandR) with their work areas: _NET_WORKAREA spans every monitor, so each gets its own part of it.
/// shortcut: a panel on one monitor of several shrinks the others' work areas too; read docks' struts if that matters.
pub fn monitors(scale: f64) -> Vec<Monitor> {
    let Some(x) = x() else { return vec![] };
    let mut out = vec![];
    if let Ok(r) = x11rb::protocol::randr::get_monitors(&x.c, x.root, true).map_err(|_| ()).and_then(|c| c.reply().map_err(|_| ())) {
        for m in r.monitors {
            let rect = R { left: m.x as i32, top: m.y as i32, right: m.x as i32 + m.width as i32, bottom: m.y as i32 + m.height as i32 };
            out.push(Monitor { rect, work: rect, scale, primary: m.primary });
        }
    }
    if out.is_empty() {   // no RandR: the whole root window
        if let Ok(g) = x.c.get_geometry(x.root).map_err(|_| ()).and_then(|c| c.reply().map_err(|_| ())) {
            let rect = R { left: 0, top: 0, right: g.width as i32, bottom: g.height as i32 };
            out.push(Monitor { rect, work: rect, scale, primary: true });
        }
    }
    let desk = prop32(x, x.root, x.a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL).first().copied().unwrap_or(0) as usize;
    let wa = prop32(x, x.root, x.a._NET_WORKAREA, AtomEnum::CARDINAL);
    if let Some(w) = wa.get(desk * 4..desk * 4 + 4).or_else(|| wa.get(0..4)) {
        let work = R { left: w[0] as i32, top: w[1] as i32, right: (w[0] + w[2]) as i32, bottom: (w[1] + w[3]) as i32 };
        for m in &mut out {
            let r = R { left: m.rect.left.max(work.left), top: m.rect.top.max(work.top), right: m.rect.right.min(work.right), bottom: m.rect.bottom.min(work.bottom) };
            if r.right > r.left && r.bottom > r.top { m.work = r; }
        }
    }
    if !out.iter().any(|m| m.primary) { if let Some(m) = out.first_mut() { m.primary = true; } }
    out
}

pub fn cursor() -> (i32, i32) {
    x().and_then(|x| x.c.query_pointer(x.root).ok()?.reply().ok()).map_or((0, 0), |p| (p.root_x as i32, p.root_y as i32))
}

/// Keyboard / mouse idle time (MIT-SCREEN-SAVER), like Electron powerMonitor.getSystemIdleTime.
pub fn idle_secs() -> f64 {
    x().and_then(|x| x11rb::protocol::screensaver::query_info(&x.c, x.root).ok()?.reply().ok()).map_or(0.0, |i| i.ms_since_user_input as f64 / 1000.0)
}

/// Outer frame of a client window (its title bar's top), root coordinates.
fn frame(x: &X, w: u32) -> Option<(i32, i32, i32, i32)> {
    let g = x.c.get_geometry(w).ok()?.reply().ok()?;
    let t = x.c.translate_coordinates(w, x.root, 0, 0).ok()?.reply().ok()?;
    let e = prop32(x, w, x.a._NET_FRAME_EXTENTS, AtomEnum::CARDINAL);
    let (l, r, top, b) = if e.len() == 4 { (e[0] as i32, e[1] as i32, e[2] as i32, e[3] as i32) } else { (0, 0, 0, 0) };
    Some((t.dst_x as i32 - l, t.dst_y as i32 - top, g.width as i32 + l + r, g.height as i32 + top + b))
}

/// Visible ordinary windows she could stand on, front to back.
pub fn windows(me: u64) -> Vec<WinRect> {
    let Some(x) = x() else { return vec![] };
    let desk = prop32(x, x.root, x.a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL).first().copied();
    let mut out = vec![];
    for w in prop32(x, x.root, x.a._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW).into_iter().rev() {
        if w as u64 == me { continue; }
        let types = prop32(x, w, x.a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        if !types.is_empty() && !types.iter().any(|t| *t == x.a._NET_WM_WINDOW_TYPE_NORMAL || *t == x.a._NET_WM_WINDOW_TYPE_DIALOG) { continue; }
        let st = prop32(x, w, x.a._NET_WM_STATE, AtomEnum::ATOM);
        if st.contains(&x.a._NET_WM_STATE_HIDDEN) { continue; }
        let on = prop32(x, w, x.a._NET_WM_DESKTOP, AtomEnum::CARDINAL).first().copied();
        if let (Some(d), Some(o)) = (desk, on) { if o != d && o != 0xFFFF_FFFF { continue; } }
        let Some((fx, fy, fw, fh)) = frame(x, w) else { continue };
        if fw < 50 || fh < 30 { continue; }
        let max = (st.contains(&x.a._NET_WM_STATE_MAXIMIZED_VERT) && st.contains(&x.a._NET_WM_STATE_MAXIMIZED_HORZ)) || st.contains(&x.a._NET_WM_STATE_FULLSCREEN);
        out.push(WinRect { id: w as u64, x: fx as f64, y: fy as f64, w: fw as f64, h: fh as f64, max });
    }
    out
}

/// The app you're using (process name, title, fullscreen); None for nothing or her own window.
pub fn foreground(me: u64) -> Option<Fg> {
    let x = x()?;
    let w = *prop32(x, x.root, x.a._NET_ACTIVE_WINDOW, AtomEnum::WINDOW).first()?;
    if w == 0 || w as u64 == me { return None; }
    let pid = prop32(x, w, x.a._NET_WM_PID, AtomEnum::CARDINAL).first().copied();
    let exe = pid.and_then(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).ok()).map(|s| s.trim().to_owned())
        .unwrap_or_else(|| prop_str(x, w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING).split('\0').nth(1).unwrap_or("").to_owned());
    let mut title = prop_str(x, w, x.a._NET_WM_NAME, x.a.UTF8_STRING);
    if title.is_empty() { title = prop_str(x, w, AtomEnum::WM_NAME.into(), AtomEnum::STRING); }
    let full = prop32(x, w, x.a._NET_WM_STATE, AtomEnum::ATOM).contains(&x.a._NET_WM_STATE_FULLSCREEN);
    Some(Fg { exe, title, full })
}

/// claude-presence.js: Claude Code's native CLI (~/.local/bin/claude, ~/.local/share/claude/versions) or the
/// Claude desktop app is running. Only a yes/no leaves here.
pub fn claude_open() -> bool {
    let Ok(d) = std::fs::read_dir("/proc") else { return false };
    d.flatten().filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
        .any(|p| super::claude_exe(&p.to_string_lossy()))
}

fn wm_hints(x: &X, w: u32, input: bool) {
    // flags InputHint | StateHint, input, initial_state NormalState, then unused fields
    let hints = [1u32 | 2, input as u32, 1, 0, 0, 0, 0, 0, 0];
    let _ = x.c.change_property32(PropMode::REPLACE, w, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, &hints);
}

/// Before she shows: no taskbar / pager entry, above other windows, and no keyboard focus from a click on her
/// (the app you're in keeps it, as WS_EX_NOACTIVATE does on Windows).
pub fn prepare(win: &Window) {
    let (Some(x), id) = (x(), xid(win) as u32) else { return };
    let _ = x.c.change_property32(PropMode::REPLACE, id, x.a._NET_WM_STATE, AtomEnum::ATOM, &[x.a._NET_WM_STATE_SKIP_TASKBAR, x.a._NET_WM_STATE_SKIP_PAGER, x.a._NET_WM_STATE_ABOVE]);
    wm_hints(x, id, false);
    let _ = x.c.flush();
}

/// Typing in her chat box or a card: take the keyboard (and give it back after).
pub fn focusable(win: &Window, on: bool) {
    let (Some(x), id) = (x(), xid(win) as u32) else { return };
    wm_hints(x, id, on);
    if on { let _ = x.c.set_input_focus(xproto::InputFocus::PARENT, id, x11rb::CURRENT_TIME); }
    let _ = x.c.flush();
}

/// Physical px everywhere on X11.
pub fn place(win: &Window, x: i32, y: i32, size: Option<(u32, u32)>) {
    if let Some((w, h)) = size { let _ = win.request_inner_size(winit::dpi::PhysicalSize::new(w, h)); }
    win.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
}

pub fn private_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("RssAnon:"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())).map_or(-1.0, |kb| kb / 1024.0)
}

pub fn locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty() && v != "C" && v != "POSIX").unwrap_or_default()
}

pub fn data_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| super::home().join(".local").join("share")).join("LilithRust")
}

pub fn event_loop() -> Result<winit::event_loop::EventLoop<super::UserEv>, String> {
    use winit::platform::x11::EventLoopBuilderExtX11;
    winit::event_loop::EventLoop::with_user_event().with_x11().build().map_err(|e| format!("X11 display: {e} (on Wayland, XWayland must be available)"))
}

/// Run a dialog tool (zenity, kdialog) and its answer.
fn dialog(args_zenity: &[&str], args_kdialog: &[&str]) -> Option<(bool, String)> {
    for (cmd, args) in [("zenity", args_zenity), ("kdialog", args_kdialog)] {
        if let Ok(o) = std::process::Command::new(cmd).args(args).output() { return Some((o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_owned())); }
    }
    None
}

pub fn message(title: &str, text: &str, error: bool) {
    if dialog(&[if error { "--error" } else { "--info" }, "--title", title, "--text", text, "--no-markup"], &["--title", title, if error { "--error" } else { "--msgbox" }, text]).is_none() {
        eprintln!("{title}: {text}");
    }
}

/// Yes / no question; None when no dialog tool is installed.
pub fn ask(title: &str, text: &str) -> Option<bool> {
    dialog(&["--question", "--title", title, "--text", text, "--no-markup"], &["--title", title, "--yesno", text]).map(|r| r.0)
}

pub fn pick_folder(title: &str) -> Option<std::path::PathBuf> {
    dialog(&["--file-selection", "--directory", "--title", title], &["--title", title, "--getexistingdirectory", &super::home().to_string_lossy()])
        .filter(|r| r.0 && !r.1.is_empty()).map(|r| r.1.into())
}

pub fn open(target: &str) -> bool { std::process::Command::new("xdg-open").arg(target).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok() }

/// The folder with the file in it (file managers can't all select a file from the command line).
pub fn reveal(path: &str) -> bool {
    let p = std::path::Path::new(path);
    open(&p.parent().unwrap_or(p).to_string_lossy())
}

/// Clipboard via wl-copy, xclip or xsel (whichever is installed).
pub fn clip(text: &str) -> bool {
    use std::io::Write;
    for (cmd, args) in [("wl-copy", &[][..]), ("xclip", &["-selection", "clipboard"][..]), ("xsel", &["--clipboard", "--input"][..])] {
        let Ok(mut c) = std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() else { continue };
        if let Some(mut i) = c.stdin.take() { let _ = i.write_all(text.as_bytes()); }
        return c.wait().is_ok_and(|s| s.success());
    }
    false
}

/// A terminal running `cmd` in `cwd`: the desktop's own terminal when one is known.
pub fn terminal(cwd: &str, cmd: &str) -> std::io::Result<std::process::Child> {
    use std::process::Command;
    let shell = format!("{cmd}; exec ${{SHELL:-sh}}");
    let tries: [(&str, Vec<&str>); 6] = [
        ("x-terminal-emulator", vec!["-e", "sh", "-c", &shell]), ("gnome-terminal", vec!["--", "sh", "-c", &shell]), ("konsole", vec!["-e", "sh", "-c", &shell]),
        ("xfce4-terminal", vec!["-x", "sh", "-c", &shell]), ("kitty", vec!["sh", "-c", &shell]), ("xterm", vec!["-e", "sh", "-c", &shell]),
    ];
    let mut last = std::io::Error::other("no terminal found");
    for (t, args) in tries { match Command::new(t).args(&args).current_dir(cwd).spawn() { Ok(c) => return Ok(c), Err(e) => last = e } }
    Err(last)
}
