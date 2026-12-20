//! The desktop around her, natively (replaces windows-watch.ps1 and its PowerShell process): visible top-level
//! windows front to back for perching on title bars, and the app in front (name, title, fullscreen).
use lilith_core::settings::WinRect;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::*;

fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
const SHELL: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

struct Snap { me: HWND, out: Vec<WinRect> }

extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
    let s = unsafe { &mut *(l.0 as *mut Snap) };
    unsafe {
        if h == s.me || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() { return true.into(); }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 { return true.into(); }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4).is_ok() && cloaked != 0 { return true.into(); }
        if SHELL.contains(&class(h).as_str()) { return true.into(); }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16).is_err() { return true.into(); }
        if r.right - r.left < 200 || r.bottom - r.top < 120 { return true.into(); }
        s.out.push(WinRect { id: h.0 as usize as u64, x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64, max: IsZoomed(h).as_bool() });
    }
    true.into()
}

/// Visible windows she could stand on, front to back, physical pixels (extended frame bounds).
pub fn windows(me: HWND) -> Vec<WinRect> {
    let mut s = Snap { me, out: Vec::with_capacity(32) };
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Snap as isize)); }
    s.out
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fg { pub exe: String, pub title: String, pub full: bool }

/// Fullscreen: covers its whole monitor exactly (a maximised window overhangs and stops at the taskbar).
fn full(h: HWND) -> bool {
    if SHELL.contains(&class(h).as_str()) { return false; }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(h, &mut r) }.is_err() { return false; }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) }.as_bool() { return false; }
    let m = mi.rcMonitor;
    (r.left - m.left).abs() <= 1 && (r.top - m.top).abs() <= 1 && (r.right - m.right).abs() <= 1 && (r.bottom - m.bottom).abs() <= 1
}

/// The app you're using; None for nothing or her own window.
pub fn foreground(me: HWND) -> Option<Fg> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() || h == me { return None; }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let exe = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(|p| {
        let mut b = [0u16; 512];
        let mut n = b.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n) }.is_ok();
        unsafe { let _ = windows::Win32::Foundation::CloseHandle(p); }
        if ok { let path = String::from_utf16_lossy(&b[..n as usize]); path.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").trim_end_matches(".EXE").to_owned() } else { String::new() }
    }).unwrap_or_default();
    let mut t = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut t) } as usize;
    Some(Fg { exe, title: String::from_utf16_lossy(&t[..n]), full: full(h) })
}

/// Latest desktop snapshot: windows (refreshed every 150 ms) and the app in front (every second).
pub type Watch = std::sync::Arc<std::sync::Mutex<(Vec<WinRect>, Option<Fg>)>>;

/// Polls on its own thread so a slow or hung window (WM_GETTEXT, DWM calls) can never stall a frame.
pub fn watch(me: HWND) -> Watch {
    let w: Watch = Default::default();
    let (out, me) = (w.clone(), me.0 as isize);
    std::thread::spawn(move || {
        let me = HWND(me as _);
        let mut n = 0u32;
        loop {
            let wins = windows(me);
            let fg = if n.is_multiple_of(7) { Some(foreground(me)) } else { None };
            if let Ok(mut g) = out.lock() { g.0 = wins; if let Some(f) = fg { g.1 = f; } }
            n = n.wrapping_add(1);
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    });
    w
}

fn image_path(pid: u32) -> Option<String> {
    let p = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut b = [0u16; 512];
    let mut n = b.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n) }.is_ok();
    unsafe { let _ = windows::Win32::Foundation::CloseHandle(p); }
    ok.then(|| String::from_utf16_lossy(&b[..n as usize]))
}

/// claude-presence.js: the Claude desktop app with a visible window, or Claude Code's native claude.exe
/// (~/.local/bin or ~/.local/share/claude/versions). Only a yes/no leaves here; no command line is read.
pub fn claude_open() -> bool {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut pids = vec![0u32; 4096];
    let mut got = 0u32;
    if unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut got) }.is_err() { return false; }
    let shown: std::collections::HashSet<u32> = {
        extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            let s = unsafe { &mut *(l.0 as *mut std::collections::HashSet<u32>) };
            unsafe { if IsWindowVisible(h).as_bool() { let mut pid = 0u32; GetWindowThreadProcessId(h, Some(&mut pid)); s.insert(pid); } }
            true.into()
        }
        let mut s = std::collections::HashSet::new();
        unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut _ as isize)); }
        s
    };
    pids[..got as usize / 4].iter().any(|&pid| image_path(pid).is_some_and(|p| claude_exe(&p, shown.contains(&pid))))
}

fn claude_exe(path: &str, has_window: bool) -> bool {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    if !p.ends_with("\\claude.exe") { return false; }
    p.contains("\\.local\\bin\\claude.exe") || p.contains("\\.local\\share\\claude\\versions\\") || has_window
}

#[cfg(test)]
mod tests {
    #[test]
    fn claude_paths() {
        assert!(super::claude_exe(r"C:\Users\a\.local\bin\claude.exe", false));
        assert!(super::claude_exe(r"C:\Users\a\.local\share\claude\versions\2.1.341\claude.exe", false));
        assert!(super::claude_exe(r"C:\Users\a\AppData\Local\AnthropicClaude\app-1.0\Claude.exe", true));
        assert!(!super::claude_exe(r"C:\Users\a\AppData\Local\AnthropicClaude\app-1.0\Claude.exe", false));   // tray only
        assert!(!super::claude_exe(r"C:\x\notclaude.exe", true));
    }
}
