//! The scroll-wheel level pill above her head: "Voice 70%" or "Size: Medium" with a bar, drawn like the right-click
//! bar (1.0's dark pill). Never takes focus; hides itself 1.2 s after the last change. UI thread.
use crate::bar::{BG, DIVIDER, EDGE, INK};
use std::cell::{Cell, RefCell};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const HIDE_TIMER: usize = 1;

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };
    static STATE: RefCell<(String, f32, f64)> = const { RefCell::new((String::new(), 0.0, 1.0)) };   // label, fill 0..1, dpi
}

unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let (label, frac, dpi) = STATE.with(|s| s.borrow().clone());
    let px = |v: f64| (v * dpi).round() as i32;
    let fill = |r: &RECT, c: COLORREF| { let b = CreateSolidBrush(c); FillRect(dc, r, b); let _ = DeleteObject(b.into()); };
    fill(&rc, BG);
    let font = CreateFontW(-px(12.0), 0, 0, 0, FW_MEDIUM.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
    let of = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, INK);
    let track_w = px(64.0);
    let mut tr = RECT { left: px(12.0), top: 0, right: rc.right - track_w - px(20.0), bottom: rc.bottom };
    let mut text: Vec<u16> = label.encode_utf16().collect();
    DrawTextW(dc, &mut text, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    SelectObject(dc, of);
    let _ = DeleteObject(font.into());
    // the level: a 4 px rounded track, filled to frac
    let (x0, y0, th) = (rc.right - track_w - px(12.0), rc.bottom / 2 - px(2.0), px(4.0).max(3));
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    for (c, w) in [(DIVIDER, track_w), (INK, (track_w as f32 * frac.clamp(0.0, 1.0)).round() as i32)] {
        if w <= 0 { continue; }
        let b = CreateSolidBrush(c);
        let ob = SelectObject(dc, b.into());
        let _ = RoundRect(dc, x0, y0, x0 + w + 1, y0 + th + 1, th, th);
        SelectObject(dc, ob);
        let _ = DeleteObject(b.into());
    }
    SelectObject(dc, old_pen);
    let rgn = CreateRoundRectRgn(0, 0, rc.right + 1, rc.bottom + 1, rc.bottom, rc.bottom);
    let e = CreateSolidBrush(EDGE);
    let _ = FrameRgn(dc, rgn, e, 1, 1);
    let _ = DeleteObject(e.into());
    let _ = DeleteObject(rgn.into());
    let _ = EndPaint(h, &ps);
}

extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { unsafe { paint(h) }; LRESULT(0) }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(-1),   // HTTRANSPARENT: the wheel and clicks stay with her
        WM_TIMER if wp.0 == HIDE_TIMER => { unsafe { let _ = KillTimer(Some(h), HIDE_TIMER); let _ = ShowWindow(h, SW_HIDE); } LRESULT(0) }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// Show (or update) the pill centred on x with its bottom at y (physical px).
pub fn show(x: i32, y: i32, dpi: f64, label: &str, frac: f32) {
    STATE.with(|s| *s.borrow_mut() = (label.to_owned(), frac, dpi));
    let px = |v: f64| (v * dpi).round() as i32;
    let (ww, hh) = (px(176.0), px(30.0));
    unsafe {
        let mut h = HWND(WIN.get() as _);
        if WIN.get() == 0 {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("LilithLevel"), ..Default::default() };
            RegisterClassExW(&wc);
            let Ok(f) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("LilithLevel"), w!("Lilith"), WS_POPUP,
                0, 0, ww, hh, None, None, Some(hinst.into()), None) else { return };
            let _ = SetLayeredWindowAttributes(f, COLORREF(0), 230, LWA_ALPHA);
            let _ = SetWindowRgn(f, Some(CreateRoundRectRgn(0, 0, ww + 1, hh + 1, hh, hh)), false);
            WIN.set(f.0 as isize);
            h = f;
        }
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x - ww / 2, y - hh, ww, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(h), None, false);
        SetTimer(Some(h), HIDE_TIMER, 1200, None);
    }
}

/// Keep a showing pill above her head while she scales (bottom centre at x, y).
pub fn follow(x: i32, y: i32) {
    let h = HWND(WIN.get() as _);
    if WIN.get() == 0 || !unsafe { IsWindowVisible(h) }.as_bool() { return; }
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(h, &mut r); let _ = SetWindowPos(h, None, x - (r.right - r.left) / 2, y - (r.bottom - r.top), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
}
