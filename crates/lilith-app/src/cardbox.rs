//! The first-run card under her (setup.js #setup): a name / age field, a birthday picker, or choice buttons.
//! Lives on the UI thread; answers go to the render thread as Input::Card. Enter = the first button / OK.
//! Styled like 1.0.3's #setup: a dark four-tone panel with a white 2 px edge and a coral corner square; buttons are
//! owner-drawn pills (white edge, coral when primary or hovered), sized to their text and centred in wrapping rows.
use crate::pet::opening::{Card, CardReq};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_MOUSELEAVE: u32 = 0x02A3;
const ID_OK: usize = 10;
const ID_SKIP: usize = 11;
const ID_EDIT: usize = 12;
const ID_MONTH: usize = 13;
const ID_DAY: usize = 14;
const ID_CHOICE: usize = 100;

thread_local! {
    static WIN: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static ANSWERS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static SEND: std::cell::RefCell<Option<Box<dyn Fn(String)>>> = const { std::cell::RefCell::new(None) };
    static HOT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };     // the button under the cursor
    static PRIMARY: std::cell::Cell<isize> = const { std::cell::Cell::new(0) }; // the coral one (first choice / OK)
    static FONTS: std::cell::Cell<(isize, isize)> = const { std::cell::Cell::new((0, 0)) };   // text, buttons (semibold)
}

// index.html: --accent #e94358, panel quadrants #202023 / #141416, error #ffb3c1 (COLORREF is 0x00BBGGRR)
const ACCENT: COLORREF = COLORREF(0x005843e9);
const WHITE: COLORREF = COLORREF(0x00ffffff);
const BTN: COLORREF = COLORREF(0x00303033);   // rgba(255,255,255,.08) over the panel
const ERR: COLORREF = COLORREF(0x00c1b3ff);
const Q1: COLORREF = COLORREF(0x00232020);
const Q2: COLORREF = COLORREF(0x00161414);

fn fill(dc: HDC, r: &RECT, c: COLORREF) { unsafe { let b = CreateSolidBrush(c); FillRect(dc, r, b); let _ = DeleteObject(b.into()); } }

/// The panel: four quadrants (conic-gradient at 100 % size), a 2 px white edge, the coral corner square.
fn paint_panel(h: HWND, dc: HDC) {
    let mut r = RECT::default();
    unsafe { let _ = GetClientRect(h, &mut r); }
    let (mx, my) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    fill(dc, &RECT { left: r.left, top: r.top, right: mx, bottom: my }, Q1);
    fill(dc, &RECT { left: mx, top: r.top, right: r.right, bottom: my }, Q2);
    fill(dc, &RECT { left: mx, top: my, right: r.right, bottom: r.bottom }, Q1);
    fill(dc, &RECT { left: r.left, top: my, right: mx, bottom: r.bottom }, Q2);
    for i in 0..2 { unsafe { let b = CreateSolidBrush(WHITE); FrameRect(dc, &RECT { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i }, b); let _ = DeleteObject(b.into()); } }
    fill(dc, &RECT { left: 0, top: 0, right: 9, bottom: 9 }, WHITE);
    fill(dc, &RECT { left: 2, top: 2, right: 7, bottom: 7 }, ACCENT);
}

/// One pill button (BS_OWNERDRAW): panel behind it, a rounded white edge, coral when primary or hovered.
fn paint_button(d: &DRAWITEMSTRUCT) {
    unsafe {
        let parent = GetParent(d.hwndItem).unwrap_or_default();
        let mut pr = RECT::default();
        let _ = GetWindowRect(d.hwndItem, &mut pr);
        let mut pt = POINT { x: pr.left, y: pr.top };
        let _ = ScreenToClient(parent, &mut pt);
        let mut cr = RECT::default();
        let _ = GetClientRect(parent, &mut cr);
        // the quadrant colour behind the button's centre
        let (cx, cy) = (pt.x + (d.rcItem.right - d.rcItem.left) / 2, pt.y + (d.rcItem.bottom - d.rcItem.top) / 2);
        let back = if (cx < cr.right / 2) == (cy < cr.bottom / 2) { Q1 } else { Q2 };
        fill(d.hDC, &d.rcItem, back);
        let on = d.hwndItem.0 as isize == HOT.get() || d.hwndItem.0 as isize == PRIMARY.get() || (d.itemState.0 & ODS_SELECTED.0) != 0;
        let brush = CreateSolidBrush(if on { ACCENT } else { BTN });
        let pen = CreatePen(PS_SOLID, 1, WHITE);
        let (ob, op) = (SelectObject(d.hDC, brush.into()), SelectObject(d.hDC, pen.into()));
        let rr = (d.rcItem.bottom - d.rcItem.top) / 4;
        let _ = RoundRect(d.hDC, d.rcItem.left, d.rcItem.top, d.rcItem.right, d.rcItem.bottom, rr, rr);
        SelectObject(d.hDC, ob); SelectObject(d.hDC, op);
        let _ = DeleteObject(brush.into()); let _ = DeleteObject(pen.into());
        let mut t = [0u16; 256];
        let n = GetWindowTextW(d.hwndItem, &mut t) as usize;
        SetBkMode(d.hDC, TRANSPARENT);
        SetTextColor(d.hDC, WHITE);
        let of = SelectObject(d.hDC, HGDIOBJ(FONTS.get().1 as _));
        let mut r = d.rcItem;
        DrawTextW(d.hDC, &mut t[..n], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        SelectObject(d.hDC, of);
        if (d.itemState.0 & ODS_FOCUS.0) != 0 && (d.itemState.0 & ODS_NOFOCUSRECT.0) == 0 {   // keyboard focus: :focus-visible
            let mut f = d.rcItem; f.left += 3; f.top += 3; f.right -= 3; f.bottom -= 3;
            let _ = DrawFocusRect(d.hDC, &f);
        }
    }
}

pub fn close() { let f = WIN.replace(0); if f != 0 { unsafe { let _ = DestroyWindow(HWND(f as _)); } } }

fn send(a: String) { close(); SEND.with(|s| if let Some(f) = s.borrow().as_ref() { f(a) }); }

fn text_of(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

fn ok(h: HWND) {
    unsafe {
        if let Ok(e) = GetDlgItem(Some(h), ID_EDIT as i32) { return send(text_of(e)); }
        if let (Ok(m), Ok(d)) = (GetDlgItem(Some(h), ID_MONTH as i32), GetDlgItem(Some(h), ID_DAY as i32)) {
            let sel = |c: HWND| SendMessageW(c, CB_GETCURSEL, None, None).0 + 1;
            return send(format!("{:02}-{:02}", sel(m), sel(d)));
        }
    }
    if let Some(a) = ANSWERS.with(|a| a.borrow().first().cloned()) { send(a) }
}

extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wp.0 & 0xffff;
            match id {
                ID_OK => ok(h),
                ID_SKIP => send("skip".into()),
                i if i >= ID_CHOICE => { if let Some(a) = ANSWERS.with(|a| a.borrow().get(i - ID_CHOICE).cloned()) { send(a); } }
                _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => unsafe {   // the error line (#setup .err): pink on the panel
            SetTextColor(HDC(wp.0 as _), ERR);
            SetBkMode(HDC(wp.0 as _), TRANSPARENT);
            LRESULT(GetStockObject(NULL_BRUSH).0 as isize)
        },
        WM_ERASEBKGND => { paint_panel(h, HDC(wp.0 as _)); LRESULT(1) }
        WM_DRAWITEM => { paint_button(unsafe { &*(lp.0 as *const DRAWITEMSTRUCT) }); LRESULT(1) }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// Enter / Esc in any control: OK / cancel (a re-run).
extern "system" fn keys(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_CHAR && (wp.0 as u16 == VK_RETURN.0 || wp.0 as u16 == VK_ESCAPE.0) { return LRESULT(0); }
    if msg == WM_KEYDOWN && wp.0 as u16 == VK_RETURN.0 { if let Ok(p) = unsafe { GetParent(h) } { ok(p); } return LRESULT(0); }
    if msg == WM_KEYDOWN && wp.0 as u16 == VK_ESCAPE.0 { send("cancel".into()); return LRESULT(0); }
    if msg == WM_MOUSEMOVE && HOT.get() != h.0 as isize {   // :hover
        let old = HOT.replace(h.0 as isize);
        unsafe {
            if old != 0 { let _ = InvalidateRect(Some(HWND(old as _)), None, false); }
            let _ = InvalidateRect(Some(h), None, false);
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
        }
    }
    if msg == WM_MOUSELEAVE && HOT.get() == h.0 as isize { HOT.set(0); unsafe { let _ = InvalidateRect(Some(h), None, false); } }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

/// Lay out pill buttons sized to their text, wrapping and centred (#setup .row: gap 5, padding 6 x 11). Returns the
/// rects (client px) and the height used.
fn pills(labels: &[&str], inner: i32, pad: i32, dpi: f64) -> (Vec<RECT>, i32) {
    let px = |v: f64| (v * dpi).round() as i32;
    let (gap, h) = (px(5.0), px(28.0));
    let widths: Vec<i32> = unsafe {
        let dc = GetDC(None);
        let of = SelectObject(dc, HGDIOBJ(FONTS.get().1 as _));
        let w = labels.iter().map(|l| { let t: Vec<u16> = l.encode_utf16().collect(); let mut sz = SIZE::default(); let _ = GetTextExtentPoint32W(dc, &t, &mut sz); (sz.cx + px(22.0) + 2).min(inner) }).collect();
        SelectObject(dc, of);
        ReleaseDC(None, dc);
        w
    };
    let mut rows: Vec<Vec<usize>> = vec![vec![]];
    let mut x = 0;
    for (i, w) in widths.iter().enumerate() {
        if x > 0 && x + w > inner { rows.push(vec![]); x = 0; }
        rows.last_mut().unwrap().push(i);
        x += w + gap;
    }
    let mut out = vec![RECT::default(); labels.len()];
    for (k, row) in rows.iter().enumerate() {
        let total: i32 = row.iter().map(|&i| widths[i]).sum::<i32>() + gap * (row.len() as i32 - 1);
        let mut x = pad + (inner - total) / 2;
        let y = k as i32 * (h + gap);
        for &i in row { out[i] = RECT { left: x, top: y, right: x + widths[i], bottom: y + h }; x += widths[i] + gap; }
    }
    (out, rows.len() as i32 * (h + gap) - gap)
}

/// Show a card centred on x with its bottom at y, `width` wide (physical px), kept inside the work area.
pub fn open(x: i32, y: i32, width: i32, dpi: f64, req: &CardReq, on_answer: impl Fn(String) + 'static) {
    close();
    SEND.with(|s| *s.borrow_mut() = Some(Box::new(on_answer)));
    let px = |v: f64| (v * dpi) as i32;
    let (ww, pad, row) = (width.clamp(px(240.0), px(380.0)), px(10.0), px(30.0));
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as _), lpszClassName: w!("LilithCard"), ..Default::default() };
        RegisterClassExW(&wc);
        let font = CreateFontW(-px(14.0), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let bold = CreateFontW(-px(13.0), 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let (oldf, oldb) = FONTS.replace((font.0 as isize, bold.0 as isize));
        for o in [oldf, oldb] { if o != 0 { let _ = DeleteObject(HGDIOBJ(o as _)); } }
        HOT.set(0);
        PRIMARY.set(0);
        let Ok(f) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("LilithCard"), w!("Lilith"), WS_POPUP, 0, 0, ww, px(100.0), None, None, Some(hinst.into()), None) else { return };
        WIN.set(f.0 as isize);
        let mut top = pad;
        let mut first: Option<HWND> = None;
        let mut add = |class: windows::core::PCWSTR, text: &str, style: u32, id: usize, x: i32, wdt: i32, h: i32, top: i32| -> Option<HWND> {
            let c = CreateWindowExW(WINDOW_EX_STYLE(0), class, &HSTRING::from(text), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style), x, top, wdt, h, Some(f), Some(HMENU(id as _)), Some(hinst.into()), None).ok()?;
            SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = SetWindowSubclass(c, Some(keys), 1, 0);
            if first.is_none() && class != w!("STATIC") { first = Some(c); }
            Some(c)
        };
        if !req.error.is_empty() { add(w!("STATIC"), &req.error, 0, 0, pad, ww - 2 * pad, px(20.0), top); top += px(24.0); }
        let half = (ww - 3 * pad) / 2;
        // owner-drawn pills; the first is the primary (setup.js marks the first choice / OK .primary)
        fn buttons(add: &mut impl FnMut(windows::core::PCWSTR, &str, u32, usize, i32, i32, i32, i32) -> Option<HWND>, labels: &[(&str, usize)], inner: i32, pad: i32, top: i32, dpi: f64) -> i32 {
            let (rects, h) = pills(&labels.iter().map(|l| l.0).collect::<Vec<_>>(), inner, pad, dpi);
            for (i, ((label, id), r)) in labels.iter().zip(&rects).enumerate() {
                let c = add(w!("BUTTON"), label, BS_OWNERDRAW as u32 | WS_TABSTOP.0, *id, r.left, r.right - r.left, r.bottom - r.top, top + r.top);
                if i == 0 { if let Some(c) = c { PRIMARY.set(c.0 as isize); } }
            }
            h
        }
        ANSWERS.with(|a| a.borrow_mut().clear());
        match &req.card {
            Card::Text { number, placeholder, value, skip } => {
                let es = 0x0080 /* ES_AUTOHSCROLL */ | if *number { 0x2000 /* ES_NUMBER */ } else { 0 } | WS_BORDER.0 | WS_TABSTOP.0;
                if let Some(e) = add(w!("EDIT"), value, es, ID_EDIT, pad, ww - 2 * pad, row, top) {
                    SendMessageW(e, 0x1501 /* EM_SETCUEBANNER */, Some(WPARAM(1)), Some(LPARAM(HSTRING::from(placeholder.as_str()).as_ptr() as isize)));
                    SendMessageW(e, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(if *number { 3 } else { 32 })), None);
                }
                top += row + px(7.0);
                let labels: Vec<(&str, usize)> = if *skip { vec![(&req.ok, ID_OK), (&req.skip, ID_SKIP)] } else { vec![(&req.ok, ID_OK)] };
                top += buttons(&mut add, &labels, ww - 2 * pad, pad, top, dpi) + pad;
            }
            Card::Birthday { month, day } => {
                for (id, n, sel, x) in [(ID_MONTH, 12, *month, pad), (ID_DAY, 31, *day, 2 * pad + half)] {
                    if let Some(c) = add(w!("COMBOBOX"), "", 0x0003 /* CBS_DROPDOWNLIST */ | WS_VSCROLL.0 | WS_TABSTOP.0, id, x, half, px(300.0), top) {
                        for i in 1..=n { SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(HSTRING::from(format!("{i:02}")).as_ptr() as isize))); }
                        SendMessageW(c, CB_SETCURSEL, Some(WPARAM(sel.clamp(1, n) as usize - 1)), None);
                    }
                }
                top += row + px(7.0);
                top += buttons(&mut add, &[(&req.ok, ID_OK), (&req.skip, ID_SKIP)], ww - 2 * pad, pad, top, dpi) + pad;
            }
            Card::Buttons(b) => {
                ANSWERS.with(|a| *a.borrow_mut() = b.iter().map(|x| x.1.clone()).collect());
                let labels: Vec<(&str, usize)> = b.iter().enumerate().map(|(i, (l, _))| (l.as_str(), ID_CHOICE + i)).collect();
                top += buttons(&mut add, &labels, ww - 2 * pad, pad, top, dpi) + pad;
            }
        }
        let hh = top;
        // inside the work area of her monitor (her window can run past the screen's bottom edge)
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wa = mi.rcWork;
        let left = (x - ww / 2).clamp(wa.left, (wa.right - ww).max(wa.left));
        let top_y = (y - hh).clamp(wa.top, (wa.bottom - hh - pad).max(wa.top));
        let _ = SetWindowPos(f, Some(HWND_TOPMOST), left, top_y, ww, hh, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(f);   // the card needs typing: first run / About you, asked for
        if let Some(c) = first { let _ = SetFocus(Some(c)); }
    }
}
