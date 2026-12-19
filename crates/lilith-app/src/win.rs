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
const ID_QUIT: usize = 1;
const ID_CASUAL: usize = 2;
const ID_PAJAMAS: usize = 3;

/// State shared between the UI and render threads (physical pixels).
struct Shared {
    hwnd: AtomicU32,   // HWND fits 32 bits on Win64 (handles are 32-bit significant)
    win_x: AtomicI32,
    win_y: AtomicI32,
    dragging: AtomicBool,
    grab_x: AtomicI32,      // cursor offset inside the window while dragging
    grab_y: AtomicI32,
    input: Mutex<Vec<pet::Input>>,   // UI thread -> render thread: presses, releases, menu picks
    quit: AtomicBool,
    hover: AtomicBool,
    work_area: Mutex<RECT>,
    error: Mutex<Option<String>>,
}

static QUALITY: AtomicI32 = AtomicI32::new(0);
static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
fn shared() -> &'static Arc<Shared> { SHARED.get().unwrap() }

thread_local! {
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

/// Initial bounds via lilith-core layout (DIP), converted to the chosen monitor's physical pixels.
fn initial_bounds(settings: &lilith_core::settings::Settings) -> (RECT, RECT, f64) {
    use lilith_core::settings::{layout, Display, Rect};
    let mons = monitors();
    let dip = |r: RECT, s: f64| Rect { x: r.left as f64 / s, y: r.top as f64 / s, width: (r.right - r.left) as f64 / s, height: (r.bottom - r.top) as f64 / s };
    let displays: Vec<Display> = mons.iter().enumerate().map(|(i, m)| Display { id: i.to_string(), bounds: dip(m.rect, m.scale), work_area: dip(m.work, m.scale),
        scale_factor: m.scale, size: ((m.rect.right - m.rect.left) as f64 / m.scale, (m.rect.bottom - m.rect.top) as f64 / m.scale) }).collect();
    let primary = mons.iter().position(|m| m.primary).unwrap_or(0).to_string();
    let (d, b) = layout(&displays, &primary, settings);
    let m = &mons[d.id.parse::<usize>().unwrap()];
    let px = |v: f64, o: f64, p: i32| p + ((v - o) * m.scale).round() as i32;
    let r = RECT { left: px(b.x, d.work_area.x, m.work.left), top: px(b.y, d.work_area.y, m.work.top), right: 0, bottom: 0 };
    let r = RECT { right: r.left + (b.width * m.scale).round() as i32, bottom: r.top + (b.height * m.scale).round() as i32, ..r };
    (r, m.work, m.scale)
}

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
        WM_RBUTTONUP => {
            unsafe {
                let menu = CreatePopupMenu().unwrap();
                let _ = AppendMenuW(menu, MF_STRING, ID_CASUAL, w!("Outfit: casual"));
                let _ = AppendMenuW(menu, MF_STRING, ID_PAJAMAS, w!("Outfit: pajamas"));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("Quit Lilith (Rust)"));
                let (x, y) = cursor();
                let _ = SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, None, hwnd, None);
                let _ = DestroyMenu(menu);
                match cmd.0 as usize {
                    ID_QUIT => { let _ = DestroyWindow(hwnd); }
                    ID_CASUAL => s.input.lock().unwrap().push(pet::Input::Outfit("casual")),
                    ID_PAJAMAS => s.input.lock().unwrap().push(pet::Input::Outfit("pajamas")),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_APP_HOVER => { if !PRESSED.get() { set_click_through(hwnd, wp.0 == 0); } LRESULT(0) }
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
        WM_DESTROY => { s.quit.store(true, SeqCst); unsafe { PostQuitMessage(0) }; LRESULT(0) }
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

fn local_hour() -> u32 { unsafe { windows::Win32::System::SystemInformation::GetLocalTime().wHour as u32 } }

fn rip_dir() -> std::path::PathBuf {
    std::env::var_os("LILITH_RIP").map(Into::into).unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("LilithRip"))
}

pub fn run() -> std::result::Result<(), String> {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
    // One Rust Lilith at a time (separate from 1.0.x so both can run side by side for comparison).
    let _mutex = unsafe { CreateMutexW(None, true, w!("Local\\LilithRustSingleInstance")) }.map_err(|e| e.to_string())?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS { return Ok(()); }
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }

    // Spike: defaults, never reads or writes 1.0.x settings. --display <index> / --quality low|auto|high / --x <px> for side-by-side runs.
    let arg = |name: &str| std::env::args().skip_while(|a| a != name).nth(1);
    let mut settings = lilith_core::settings::defaults();
    if let Some(d) = arg("--display") { settings.insert("display".into(), d.into()); }
    let quality = match arg("--quality").as_deref() { Some("high") => 1, Some("low") => -1, _ => 0 };
    QUALITY.store(quality, SeqCst);
    for (i, m) in monitors().iter().enumerate() { log(&format!("monitor {i}: {:?} scale {} primary {}", (m.rect.left, m.rect.top, m.rect.right, m.rect.bottom), m.scale, m.primary)); }
    let (mut bounds, work, scale) = initial_bounds(&settings);
    if let Some(x) = arg("--x").and_then(|v| v.parse::<i32>().ok()) {
        let w = bounds.right - bounds.left;
        bounds.left = x;
        bounds.right = x + w;
    }
    let (w, h) = ((bounds.right - bounds.left) as u32, (bounds.bottom - bounds.top) as u32);
    let s = Arc::new(Shared { hwnd: AtomicU32::new(0), win_x: AtomicI32::new(bounds.left), win_y: AtomicI32::new(bounds.top), dragging: AtomicBool::new(false), grab_x: AtomicI32::new(0), grab_y: AtomicI32::new(0),
        input: Mutex::new(Vec::new()), quit: AtomicBool::new(false), hover: AtomicBool::new(false),
        work_area: Mutex::new(work), error: Mutex::new(None) });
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

    let rs = s.clone();
    let render = std::thread::Builder::new().name("render".into()).spawn(move || {
        // stability.js startup steps: try again, then at low texture quality, then give up with the error
        let mut fails = 0;
        let err = loop {
            let t = Instant::now();
            let Err(e) = render_loop(&rs, w, h) else { break None };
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

fn render_loop(s: &Shared, w: u32, h: u32) -> std::result::Result<(), String> {
    let hwnd = HWND(s.hwnd.load(SeqCst) as usize as _);
    let t0 = Instant::now();
    let scale_tex = rig::texture_scale(h as f64, QUALITY.load(SeqCst));
    let mut rig = rig::Rig::load(&rip_dir(), scale_tex)?;
    let mut gfx = Gfx::new(hwnd, w, h).map_err(|e| format!("Direct3D: {e}"))?;
    let n = upload(&mut gfx, &mut rig)?;
    log(&format!("loaded {n}/{} pages at {}% in {} ms", rig.pages.len(), scale_tex * 100.0, t0.elapsed().as_millis()));

    let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.0;
    let mut last = Instant::now();
    let mut prev_pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
    let mut fall: Option<(motion::Fall, i32)> = None;
    let mut hover = false;
    let mut frames = 0u32;
    let mut stat_t = Instant::now();
    let mut worst = 0f64;
    let seed = t0.elapsed().as_nanos() as u64 ^ std::process::id() as u64;
    let data_dir = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("LilithRust"));
    let talk = crate::talk::Talk::load(&rip_dir(), data_dir.as_deref(), "en", seed);
    log(&format!("dialogue: {} lines", talk.lines.by_id.len()));
    let mut pet = pet::Pet::new(seed, talk);
    pet.check_clock(&mut rig, local_hour());   // at start: just wear the clock's clothes
    pet.check_period(&mut rig, local_hour());
    let o = rig.outfit;
    pet.play(&mut rig, o.greet);
    pet.greet(&mut rig);
    let mut clock_t = Instant::now();
    let mut sys_t = Instant::now();
    while !s.quit.load(SeqCst) {
        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        last = now;
        worst = worst.max(dt);

        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        let (zoom, cx, cy) = rig.camera(w as f64, h as f64);
        let view = pet::View { x: pos.0, y: pos.1, w: w as f64, h: h as f64, zoom, cx, cy, dpi };
        let mut cur = POINT::default();
        unsafe { let _ = GetCursorPos(&mut cur); }

        if sys_t.elapsed().as_secs() >= 15 { sys_t = Instant::now(); pet.sys_idle(&mut rig, idle_secs()); }
        if clock_t.elapsed().as_secs() >= 30 { clock_t = Instant::now(); pet.check_clock(&mut rig, local_hour()); pet.check_period(&mut rig, local_hour()); pet.pillow_expired(&mut rig); }
        let inputs: Vec<pet::Input> = std::mem::take(&mut *s.input.lock().unwrap());
        for ev in inputs {
            let was = pet.dragging;
            pet.input(&mut rig, &view, ev);
            if was && !pet.dragging {
                // released: fall to the work area floor
                s.dragging.store(false, SeqCst);
                let wa = *s.work_area.lock().unwrap();
                let y = s.win_y.load(SeqCst);
                let floor = wa.bottom - h as i32;
                let f = motion::Fall::new(y as f64, floor as f64, (wa.bottom - wa.top) as f64);
                let in_air = (y - floor).abs() > 2;
                pet.fall_start(&mut rig, in_air);
                if in_air { fall = Some((f, s.win_x.load(SeqCst))); } else if y != floor {
                    unsafe { let _ = SetWindowPos(hwnd, None, s.win_x.load(SeqCst), floor, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
                    s.win_y.store(floor, SeqCst);
                }
            }
        }
        if let pet::Act::StartDrag { grab } = pet.tick(&mut rig, &view, (cur.x, cur.y), dt) {
            if fall.take().is_some() { pet.caught(); }   // caught mid-fall
            s.grab_x.store(grab.0, SeqCst);
            s.grab_y.store(grab.1, SeqCst);
            s.dragging.store(true, SeqCst);
        }
        if let Some((f, x)) = fall.as_mut() {
            let landed = f.step(dt);
            let y = f.y.round() as i32;
            unsafe { let _ = SetWindowPos(hwnd, None, *x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
            s.win_y.store(y, SeqCst);
            if landed { fall = None; pet.landed(&mut rig); }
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

        // hair physics: this frame's window motion, no IPC
        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        let (dx, dy) = motion::physics_delta(prev_pos, pos, dpi);
        prev_pos = pos;
        if dx != 0.0 || dy != 0.0 { rig.physics_translate(dx, dy, zoom); }

        rig.update(dt as f32);
        let rs = rig.renderables();

        // click-through outside her opaque pixels
        if !s.dragging.load(SeqCst) {
            let p = cur;
            let (lx, ly) = ((p.x - pos.0) as f64, (p.y - pos.1) as f64);
            let inside = lx >= 0.0 && ly >= 0.0 && lx < w as f64 && ly < h as f64;
            let now_hover = inside && {
                let sx = rig.ctl.skeleton.scale_x() as f64;
                let wx = (cx + (lx - w as f64 / 2.0) * zoom) * sx;
                let wy = cy - (ly - h as f64 / 2.0) * zoom;
                rig::hit(&rs, &rig.pages, wx as f32, wy as f32)
            };
            if now_hover != hover {
                hover = now_hover;
                s.hover.store(hover, SeqCst);
                unsafe { let _ = PostMessageW(Some(hwnd), WM_APP_HOVER, WPARAM(hover as usize), LPARAM(0)); }
            }
        }

        gfx.draw(&rs, (zoom, cx, cy), false).map_err(|e| format!("draw: {e}"))?;
        if let Some((text, opacity)) = pet.talk.bubble() {
            // bottom edge 10 px above the top of her hair (pet.js layoutUi)
            let top = rs.iter().flat_map(|r| r.vertices.iter()).map(|v| v[1]).fold(f32::MIN, f32::max) as f64;
            let bottom = (h as f64 / 2.0 - (top - cy) / zoom - 10.0 * dpi) as f32;
            if let Err(e) = gfx.bubble(&crate::gfx::Bubble { text, bottom, opacity, dpi: dpi as f32 }) { log(&format!("bubble: {e}")); }
        }
        gfx.present().map_err(|e| format!("present: {e}"))?;

        frames += 1;
        if stat_t.elapsed().as_secs() >= 10 {
            log(&format!("fps {:.1} worst frame {:.1} ms private {:.1} MB", frames as f64 / stat_t.elapsed().as_secs_f64(), worst * 1000.0, private_mb()));
            frames = 0;
            worst = 0.0;
            stat_t = Instant::now();
        }
    }
    Ok(())
}
