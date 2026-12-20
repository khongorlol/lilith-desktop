//! The right-click bar above her head (pet.js #bar): Claude, GPT, and Spotify previous / play-pause / next, drawn
//! like 1.0's dark pill (index.html #bar). Music buttons keep it open; anything else, a click elsewhere or Esc closes it. UI thread.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ACTIONS: [&str; 5] = ["claude", "chatgpt", "music-prev", "music-toggle", "music-next"];
/// Screen y of the open bar's top, physical px (i32::MAX = closed): her bubble sits 3 px above it (pet.js layoutUi).
pub static BAR_TOP: AtomicI32 = AtomicI32::new(i32::MAX);
/// Spotify is playing: the middle music button shows pause, else play (set by the watcher and after each command).
pub static PLAYING: AtomicBool = AtomicBool::new(false);
const PLAY_TIMER: usize = 1;

const WM_MOUSELEAVE: u32 = 0x02A3;
pub const BG: COLORREF = COLORREF(0x1f1618);       // rgba(24,22,31,.9): the .9 is the window alpha
const HOVER: COLORREF = COLORREF(0x322a2c);    // #ffffff16 over the background
pub const EDGE: COLORREF = COLORREF(0x45373b);     // #3b3745
pub const DIVIDER: COLORREF = COLORREF(0x4f4349);  // #49434f
pub const INK: COLORREF = COLORREF(0xebe0e4);      // #e4e0eb
const INK_HOT: COLORREF = COLORREF(0xffffff);

struct Ui { buttons: Vec<RECT>, divider: RECT, font: HFONT, dpi: f64 }

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };
    static HOT: Cell<i32> = const { Cell::new(-1) };
    static DRAWN: Cell<bool> = const { Cell::new(false) };   // the PLAYING the toggle icon was last painted with
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static ON: RefCell<Option<Box<dyn Fn(&'static str)>>> = const { RefCell::new(None) };
}

pub fn close() {
    let f = WIN.replace(0);
    BAR_TOP.store(i32::MAX, SeqCst);
    if f != 0 { unsafe { let _ = DestroyWindow(HWND(f as _)); } }
    if let Some(ui) = UI.take() { unsafe { let _ = DeleteObject(ui.font.into()); } }
}
pub fn is_open() -> bool { WIN.get() != 0 }

fn hit(x: i32, y: i32) -> i32 {
    UI.with(|u| u.borrow().as_ref().and_then(|u| u.buttons.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)).map_or(-1, |i| i as i32))
}

/// The 1.0 toolbar's 16-unit SVG icons: (bars as x0..x1, triangles as 3 points).
fn icon(a: &str) -> (&'static [(f64, f64)], &'static [[(f64, f64); 3]]) {
    match a {
        "music-prev" => (&[(2.0, 4.0)], &[[(14.0, 2.0), (14.0, 14.0), (5.0, 8.0)]]),
        "music-toggle" if PLAYING.load(SeqCst) => (&[(3.0, 6.0), (10.0, 13.0)], &[]),
        "music-toggle" => (&[], &[[(3.0, 2.0), (3.0, 14.0), (13.0, 8.0)]]),
        _ => (&[(12.0, 14.0)], &[[(2.0, 2.0), (2.0, 14.0), (11.0, 8.0)]]),
    }
}

unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let brush = |c| CreateSolidBrush(c);
    let bg = brush(BG);
    FillRect(dc, &rc, bg);
    let _ = DeleteObject(bg.into());
    DRAWN.set(PLAYING.load(SeqCst));
    UI.with(|u| {
        let Some(ui) = u.borrow().as_ref().map(|u| (u.buttons.clone(), u.divider, u.font, u.dpi)) else { return };
        let (buttons, divider, font, dpi) = ui;
        let hot = HOT.get();
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        for (i, (r, &a)) in buttons.iter().zip(ACTIONS.iter()).enumerate() {
            let on = i as i32 == hot;
            if on {
                let b = brush(HOVER);
                let ob = SelectObject(dc, b.into());
                let rad = (6.0 * dpi) as i32 * 2;
                let _ = RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
                SelectObject(dc, ob);
                let _ = DeleteObject(b.into());
            }
            let ink = if on { INK_HOT } else { INK };
            if a.starts_with("music-") {
                let s = 11.0 * dpi / 16.0;
                let (ox, oy) = ((r.left + r.right) as f64 / 2.0 - 5.5 * dpi, (r.top + r.bottom) as f64 / 2.0 - 5.5 * dpi);
                let p = |x: f64, y: f64| POINT { x: (ox + x * s).round() as i32, y: (oy + y * s).round() as i32 };
                let b = brush(ink);
                let ob = SelectObject(dc, b.into());
                let (bars, tris) = icon(a);
                for &(x0, x1) in bars { let (a, b2) = (p(x0, 2.0), p(x1, 14.0)); FillRect(dc, &RECT { left: a.x, top: a.y, right: b2.x, bottom: b2.y }, b); }
                for t in tris { let _ = Polygon(dc, &t.map(|(x, y)| p(x, y))); }
                SelectObject(dc, ob);
                let _ = DeleteObject(b.into());
            } else {
                SetTextColor(dc, ink);
                let mut tr = *r;
                let mut text = (if a == "claude" { "Claude" } else { "GPT" }).encode_utf16().collect::<Vec<u16>>();
                DrawTextW(dc, &mut text, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
        }
        let d = brush(DIVIDER);
        FillRect(dc, &divider, d);
        let _ = DeleteObject(d.into());
        SelectObject(dc, old_font);
        SelectObject(dc, old_pen);
    });
    // 1 px edge around the pill
    let rgn = CreateRoundRectRgn(0, 0, rc.right + 1, rc.bottom + 1, rc.bottom, rc.bottom);
    let e = CreateSolidBrush(EDGE);
    let _ = FrameRgn(dc, rgn, e, 1, 1);
    let _ = DeleteObject(e.into());
    let _ = DeleteObject(rgn.into());
    let _ = EndPaint(h, &ps);
}

extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
    let set_hot = |i: i32| if HOT.replace(i) != i { unsafe { let _ = InvalidateRect(Some(h), None, false); } };
    match msg {
        WM_PAINT => { unsafe { paint(h) }; LRESULT(0) }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            unsafe { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); }
            set_hot(hit(x, y));
            LRESULT(0)
        }
        WM_MOUSELEAVE => { set_hot(-1); LRESULT(0) }
        WM_SETCURSOR => { unsafe { SetCursor(LoadCursorW(None, if HOT.get() >= 0 { IDC_HAND } else { IDC_ARROW }).ok()); } LRESULT(1) }
        WM_LBUTTONUP => {
            if let Some(&a) = usize::try_from(hit(x, y)).ok().and_then(|i| ACTIONS.get(i)) {
                if !a.starts_with("music-") { close(); }
                ON.with(|f| if let Some(f) = f.borrow().as_ref() { f(a) });
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == PLAY_TIMER => { if DRAWN.get() != PLAYING.load(SeqCst) { unsafe { let _ = InvalidateRect(Some(h), None, false); } } LRESULT(0) }
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => { close(); LRESULT(0) }
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => { close(); LRESULT(0) }   // a click elsewhere
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// Toggle the bar centred on x with its bottom at y (physical px).
pub fn toggle(x: i32, y: i32, dpi: f64, on: impl Fn(&'static str) + 'static) {
    if is_open() { return close(); }
    ON.with(|f| *f.borrow_mut() = Some(Box::new(on)));
    let px = |v: f64| (v * dpi).round() as i32;
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("LilithBar"), ..Default::default() };
        RegisterClassExW(&wc);
        // index.html #bar: 12px Segoe UI 500, buttons 24 px tall with 5 px side padding, 2 px gaps, pill padding 2 / 5, 1 px border
        let font = CreateFontW(-px(12.0), 0, 0, 0, FW_MEDIUM.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let dc = GetDC(None);
        let of = SelectObject(dc, font.into());
        let text_w = |t: &str| { let mut s = SIZE::default(); let _ = GetTextExtentPoint32W(dc, &t.encode_utf16().collect::<Vec<u16>>(), &mut s); s.cx };
        let widths = [text_w("Claude") + px(10.0), text_w("GPT") + px(10.0), px(22.0), px(22.0), px(22.0)].map(|v| v.max(px(22.0)));
        SelectObject(dc, of);
        ReleaseDC(None, dc);
        let (edge, gap, top, bh) = (px(1.0), px(2.0), px(1.0) + px(2.0), px(24.0));
        let mut left = edge + px(5.0);
        let mut buttons = Vec::new();
        let mut divider = RECT::default();
        for (i, &wd) in widths.iter().enumerate() {
            if i == 2 {   // .media-divider: 1 x 15 px with 2 px margins
                left += px(2.0);
                divider = RECT { left, top: top + (bh - px(15.0)) / 2, right: left + px(1.0).max(1), bottom: top + (bh + px(15.0)) / 2 };
                left += px(1.0).max(1) + px(2.0) + gap;
            }
            buttons.push(RECT { left, top, right: left + wd, bottom: top + bh });
            left += wd + gap;
        }
        let (ww, hh) = (left - gap + px(5.0) + edge, bh + 2 * top);
        let Ok(f) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED, w!("LilithBar"), w!("Lilith"), WS_POPUP, x - ww / 2, y - hh, ww, hh, None, None, Some(hinst.into()), None) else { let _ = DeleteObject(font.into()); return };
        WIN.set(f.0 as isize);
        HOT.set(-1);
        UI.with(|u| *u.borrow_mut() = Some(Ui { buttons, divider, font, dpi }));
        BAR_TOP.store(y - hh, SeqCst);
        let _ = SetLayeredWindowAttributes(f, COLORREF(0), 230, LWA_ALPHA);
        let _ = SetWindowRgn(f, Some(CreateRoundRectRgn(0, 0, ww + 1, hh + 1, hh, hh)), false);
        SetTimer(Some(f), PLAY_TIMER, 250, None);
        if std::env::args().any(|a| a == "--bar-preview") { let _ = ShowWindow(f, SW_SHOWNOACTIVATE); return; }
        let _ = ShowWindow(f, SW_SHOW);
        let _ = SetForegroundWindow(f);   // you right-clicked her: closes when you click elsewhere
    }
}

/// Keep the open bar above her head while she scales (bottom centre at x, y).
pub fn follow(x: i32, y: i32) {
    let h = HWND(WIN.get() as _);
    if WIN.get() == 0 { return; }
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(h, &mut r); }
    let (ww, hh) = (r.right - r.left, r.bottom - r.top);
    unsafe { let _ = SetWindowPos(h, None, x - ww / 2, y - hh, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
    BAR_TOP.store(y - hh, SeqCst);
}
