//! macOS: monitors (NSScreen), the cursor and idle time (Quartz events), the windows on screen (CGWindowList) and
//! the app in front (NSWorkspace). Positions are "px": points from the top-left of the main screen times the main
//! screen's backing scale, so the shared code keeps working in pixels as it does on Windows.
//! shortcut: one backing scale for every screen (mixed Retina / non-Retina setups place her slightly off on the
//! other kind of screen); use each screen's own scale with a per-screen offset table if that matters.
use super::{Fg, Monitor, R};
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use lilith_core::settings::WinRect;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use winit::window::Window;

/// Main screen backing scale (f64 bits).
static SCALE: AtomicU64 = AtomicU64::new(0x3FF0_0000_0000_0000);   // 1.0
fn scale() -> f64 { f64::from_bits(SCALE.load(SeqCst)) }

/// Monitors and their visible frames (menu bar and Dock taken off). Main thread only (NSScreen).
pub fn monitors(_: f64) -> Vec<Monitor> {
    use objc2_app_kit::NSScreen;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return vec![] };
    let screens = NSScreen::screens(mtm);
    let Some(first) = screens.iter().next() else { return vec![] };
    let s = first.backingScaleFactor();
    let mh = first.frame().size.height;
    SCALE.store(s.to_bits(), SeqCst);
    let px = |r: objc2_foundation::NSRect| R { left: (r.origin.x * s).round() as i32, top: ((mh - r.origin.y - r.size.height) * s).round() as i32,
        right: ((r.origin.x + r.size.width) * s).round() as i32, bottom: ((mh - r.origin.y) * s).round() as i32 };
    screens.iter().enumerate().map(|(i, sc)| Monitor { rect: px(sc.frame()), work: px(sc.visibleFrame()), scale: s, primary: i == 0 }).collect()
}

pub fn cursor() -> (i32, i32) {
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    let Some(p) = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok().and_then(|s| CGEvent::new(s).ok()).map(|e| e.location()) else { return (0, 0) };
    ((p.x * scale()).round() as i32, (p.y * scale()).round() as i32)   // Quartz event space: top-left origin, points
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" { fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64; }

pub fn idle_secs() -> f64 { unsafe { CGEventSourceSecondsSinceLastEventType(0 /* combined session */, u32::MAX /* any input */) } }

/// On-screen windows (CGWindowList, front to back) as (id, owner pid, owner, title, layer, bounds in px).
fn list() -> Vec<(u64, i64, String, String, i64, [f64; 4])> {
    use core_graphics::window::*;
    let Some(arr) = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID) else { return vec![] };
    let key = |k: CFStringRef| unsafe { CFString::wrap_under_get_rule(k) };
    let s = scale();
    arr.iter().filter_map(|item| {
        let d: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
        let num = |k: CFStringRef| d.find(key(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
        let text = |k: CFStringRef| d.find(key(k)).and_then(|v| v.downcast::<CFString>()).map(|v| v.to_string()).unwrap_or_default();
        let b: CFDictionary<CFString, CFType> = d.find(key(unsafe { kCGWindowBounds })).and_then(|v| v.downcast::<CFDictionary>())
            .map(|v| unsafe { CFDictionary::wrap_under_get_rule(v.as_concrete_TypeRef()) })?;
        let f = |k: &str| b.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(0.0);
        let r = [f("X") * s, f("Y") * s, f("Width") * s, f("Height") * s];
        Some((num(unsafe { kCGWindowNumber })? as u64, num(unsafe { kCGWindowOwnerPID }).unwrap_or(0), text(unsafe { kCGWindowOwnerName }), text(unsafe { kCGWindowName }), num(unsafe { kCGWindowLayer }).unwrap_or(0), r))
    }).collect()
}

pub fn windows(_me: u64) -> Vec<WinRect> {
    let me = std::process::id() as i64;
    let mons = super::monitors_cached();
    list().into_iter().filter(|w| w.4 == 0 && w.1 != me && w.5[2] >= 50.0 && w.5[3] >= 30.0).map(|(id, _, _, _, _, r)| {
        let max = mons.iter().any(|m| (r[0] - m.work.left as f64).abs() <= 2.0 && (r[2] - (m.work.right - m.work.left) as f64).abs() <= 2.0 && r[3] >= (m.work.bottom - m.work.top) as f64 - 2.0);
        WinRect { id, x: r[0], y: r[1], w: r[2], h: r[3], max }
    }).collect()
}

/// The app in front; its window title only when macOS lets us read it (Screen Recording permission), else empty.
pub fn foreground(_me: u64) -> Option<Fg> {
    let app = objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = app.processIdentifier() as i64;
    if pid == std::process::id() as i64 { return None; }
    let exe = app.executableURL().and_then(|u| u.lastPathComponent()).map(|s| s.to_string()).or_else(|| app.localizedName().map(|s| s.to_string())).unwrap_or_default();
    let front = list().into_iter().find(|w| w.1 == pid && w.4 == 0);
    let mons = super::monitors_cached();
    let full = front.as_ref().is_some_and(|w| mons.iter().any(|m| (w.5[0] - m.rect.left as f64).abs() <= 2.0 && (w.5[1] - m.rect.top as f64).abs() <= 2.0
        && (w.5[2] - (m.rect.right - m.rect.left) as f64).abs() <= 2.0 && (w.5[3] - (m.rect.bottom - m.rect.top) as f64).abs() <= 2.0));
    Some(Fg { exe, title: front.map(|w| w.3).unwrap_or_default(), full })
}

/// Claude Code's native CLI or the Claude desktop app is running (`ps` lists executables; only a yes/no leaves here).
pub fn claude_open() -> bool {
    let Ok(o) = std::process::Command::new("ps").args(["-axo", "comm="]).output() else { return false };
    String::from_utf8_lossy(&o.stdout).lines().any(|l| super::claude_exe(l.trim()))
}

fn ns_window(win: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(h) = win.window_handle().ok()?.as_raw() else { return None };
    let view: &objc2_app_kit::NSView = unsafe { h.ns_view.cast().as_ref() };
    view.window()
}

pub fn xid(_: &Window) -> u64 { 0 }

/// On every Space and over full-screen apps' Spaces too, out of Cmd+Tab and Mission Control. Main thread.
pub fn prepare(win: &Window) {
    use objc2_app_kit::NSWindowCollectionBehavior as B;
    if let Some(w) = ns_window(win) {
        w.setCollectionBehavior(B::CanJoinAllSpaces | B::Stationary | B::FullScreenAuxiliary | B::IgnoresCycle);
        unconstrain(&w);
    }
}

/// AppKit keeps a window's top below the menu bar (constrainFrameRect:toScreen:), even a borderless one. Her window
/// often has to reach above the screen: sitting or standing on a window high up, its bottom is her seat / toe line and
/// the window grows upwards, so AppKit pushed it down and she sank into the window she sat on (Windows has no such
/// rule). Her window's class (winit's NSWindow subclass) gets a constrainFrameRect:toScreen: that keeps the frame.
fn unconstrain(w: &objc2_app_kit::NSWindow) {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2_foundation::NSRect;
    extern "C-unwind" fn keep(_this: *mut AnyObject, _cmd: Sel, frame: NSRect, _screen: *mut AnyObject) -> NSRect { frame }
    let enc = c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{CGRect={CGPoint=dd}{CGSize=dd}}@";
    unsafe {
        let cls = objc2::ffi::object_getClass((w as *const objc2_app_kit::NSWindow).cast::<AnyObject>()) as *mut AnyClass;
        let imp: Imp = std::mem::transmute(keep as extern "C-unwind" fn(*mut AnyObject, Sel, NSRect, *mut AnyObject) -> NSRect);
        let sel = objc2::sel!(constrainFrameRect:toScreen:);
        let added = objc2::ffi::class_addMethod(cls, sel, imp, enc.as_ptr()).as_bool();
        if !added { objc2::ffi::class_replaceMethod(cls, sel, imp, enc.as_ptr()); }
        let probe = w.constrainFrameRect_toScreen(NSRect::new(objc2_foundation::NSPoint::new(0.0, 1.0e5), objc2_foundation::NSSize::new(10.0, 10.0)), None);
        super::log(&format!("window frame unconstrained ({}): {}", if added { "added" } else { "replaced" }, if probe.origin.y == 1.0e5 { "ok" } else { "still constrained" }));
    }
}

pub fn focusable(win: &Window, on: bool) { if on { win.focus_window(); } }

/// px -> points for winit (logical), with the main screen's scale.
pub fn place(win: &Window, x: i32, y: i32, size: Option<(u32, u32)>) {
    let s = scale();
    if let Some((w, h)) = size { let _ = win.request_inner_size(winit::dpi::LogicalSize::new(w as f64 / s, h as f64 / s)); }
    win.set_outer_position(winit::dpi::LogicalPosition::new(x as f64 / s, y as f64 / s));
}

pub fn private_mb() -> f64 { -1.0 }

pub fn locale() -> String {
    std::process::Command::new("defaults").args(["read", "-g", "AppleLocale"]).output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LANG").ok()).unwrap_or_default()
}

pub fn data_dir() -> std::path::PathBuf { super::home().join("Library").join("Application Support").join("LilithRust") }

pub fn event_loop() -> Result<winit::event_loop::EventLoop<super::UserEv>, String> {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
    winit::event_loop::EventLoop::with_user_event().with_activation_policy(ActivationPolicy::Accessory).build().map_err(|e| e.to_string())
}

fn osascript(script: &str) -> Option<(bool, String)> {
    std::process::Command::new("osascript").args(["-e", script]).output().ok().map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_owned()))
}
fn quote(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }

pub fn message(title: &str, text: &str, error: bool) {
    let icon = if error { " as critical" } else { "" };
    if osascript(&format!("display alert {} message {}{icon}", quote(title), quote(text))).is_none() { eprintln!("{title}: {text}"); }
}

pub fn ask(title: &str, text: &str) -> Option<bool> {
    osascript(&format!("button returned of (display dialog {} with title {} buttons {{\"No\", \"Yes\"}} default button \"Yes\")", quote(text), quote(title))).map(|r| r.0 && r.1 == "Yes")
}

pub fn pick_folder(title: &str) -> Option<std::path::PathBuf> {
    osascript(&format!("POSIX path of (choose folder with prompt {})", quote(title))).filter(|r| r.0 && !r.1.is_empty()).map(|r| r.1.trim_end_matches('/').into())
}

pub fn open(target: &str) -> bool { std::process::Command::new("open").arg(target).spawn().is_ok() }
pub fn reveal(path: &str) -> bool { std::process::Command::new("open").args(["-R", path]).spawn().is_ok() }

pub fn clip(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut c) = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn() else { return false };
    if let Some(mut i) = c.stdin.take() { let _ = i.write_all(text.as_bytes()); }
    c.wait().is_ok_and(|s| s.success())
}

/// Terminal.app running `cmd` in `cwd`.
pub fn terminal(cwd: &str, cmd: &str) -> std::io::Result<std::process::Child> {
    let line = format!("cd {} && {cmd}", quote(cwd).replace('\\', "\\\\").replace('"', "\\\""));
    std::process::Command::new("osascript").args(["-e", &format!("tell application \"Terminal\" to do script \"{line}\""), "-e", "tell application \"Terminal\" to activate"]).spawn()
}
