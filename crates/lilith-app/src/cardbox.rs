//! The first-run card under her (setup.js #setup): a name / age field, a birthday picker, or choice buttons.
//! Lives on the UI thread; answers go to the render thread as Input::Card. Enter = the first button / OK.
use crate::pet::opening::{Card, CardReq};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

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
        WM_CTLCOLORSTATIC => unsafe {   // the error line in her colour
            SetTextColor(HDC(wp.0 as _), COLORREF(0x004040c0));
            SetBkMode(HDC(wp.0 as _), TRANSPARENT);
            LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
        },
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// Enter / Esc in any control: OK / cancel (a re-run).
extern "system" fn keys(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_CHAR && (wp.0 as u16 == VK_RETURN.0 || wp.0 as u16 == VK_ESCAPE.0) { return LRESULT(0); }
    if msg == WM_KEYDOWN && wp.0 as u16 == VK_RETURN.0 { if let Ok(p) = unsafe { GetParent(h) } { ok(p); } return LRESULT(0); }
    if msg == WM_KEYDOWN && wp.0 as u16 == VK_ESCAPE.0 { send("cancel".into()); return LRESULT(0); }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

/// Show a card centred on x with its bottom at y (physical px).
pub fn open(x: i32, y: i32, dpi: f64, req: &CardReq, on_answer: impl Fn(String) + 'static) {
    close();
    SEND.with(|s| *s.borrow_mut() = Some(Box::new(on_answer)));
    let px = |v: f64| (v * dpi) as i32;
    let (ww, pad, row) = (px(330.0), px(10.0), px(30.0));
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as _), lpszClassName: w!("LilithCard"), ..Default::default() };
        RegisterClassExW(&wc);
        let font = CreateFontW(-px(14.0), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let Ok(f) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("LilithCard"), w!("Lilith"), WS_POPUP | WS_BORDER, 0, 0, ww, px(100.0), None, None, Some(hinst.into()), None) else { return };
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
        ANSWERS.with(|a| a.borrow_mut().clear());
        match &req.card {
            Card::Text { number, placeholder, value, skip } => {
                let es = 0x0080 /* ES_AUTOHSCROLL */ | if *number { 0x2000 /* ES_NUMBER */ } else { 0 } | WS_BORDER.0 | WS_TABSTOP.0;
                if let Some(e) = add(w!("EDIT"), value, es, ID_EDIT, pad, ww - 2 * pad, row, top) {
                    SendMessageW(e, 0x1501 /* EM_SETCUEBANNER */, Some(WPARAM(1)), Some(LPARAM(HSTRING::from(placeholder.as_str()).as_ptr() as isize)));
                    SendMessageW(e, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(if *number { 3 } else { 32 })), None);
                }
                top += row + pad;
                if *skip {
                    add(w!("BUTTON"), &req.ok, BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0, ID_OK, pad, half, row, top);
                    add(w!("BUTTON"), &req.skip, WS_TABSTOP.0, ID_SKIP, 2 * pad + half, half, row, top);
                } else { add(w!("BUTTON"), &req.ok, BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0, ID_OK, pad, ww - 2 * pad, row, top); }
                top += row + pad;
            }
            Card::Birthday { month, day } => {
                for (id, n, sel, x) in [(ID_MONTH, 12, *month, pad), (ID_DAY, 31, *day, 2 * pad + half)] {
                    if let Some(c) = add(w!("COMBOBOX"), "", 0x0003 /* CBS_DROPDOWNLIST */ | WS_VSCROLL.0 | WS_TABSTOP.0, id, x, half, px(300.0), top) {
                        for i in 1..=n { SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(HSTRING::from(format!("{i:02}")).as_ptr() as isize))); }
                        SendMessageW(c, CB_SETCURSEL, Some(WPARAM(sel.clamp(1, n) as usize - 1)), None);
                    }
                }
                top += row + pad;
                add(w!("BUTTON"), &req.ok, BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0, ID_OK, pad, half, row, top);
                add(w!("BUTTON"), &req.skip, WS_TABSTOP.0, ID_SKIP, 2 * pad + half, half, row, top);
                top += row + pad;
            }
            Card::Buttons(b) => {
                ANSWERS.with(|a| *a.borrow_mut() = b.iter().map(|x| x.1.clone()).collect());
                for (i, (label, _)) in b.iter().enumerate() {
                    let style = if i == 0 { BS_DEFPUSHBUTTON as u32 } else { 0 } | WS_TABSTOP.0;
                    // short labels two to a row; question buttons are long: one per row
                    let wide = b.iter().any(|x| x.0.chars().count() > 18);
                    if wide { add(w!("BUTTON"), label, style, ID_CHOICE + i, pad, ww - 2 * pad, row, top); top += row + pad / 2; }
                    else {
                        add(w!("BUTTON"), label, style, ID_CHOICE + i, if i % 2 == 0 { pad } else { 2 * pad + half }, half, row, top);
                        if i % 2 == 1 || i + 1 == b.len() { top += row + pad / 2; }
                    }
                }
                top += pad / 2;
            }
        }
        let hh = top + 2;
        let _ = SetWindowPos(f, Some(HWND_TOPMOST), x - ww / 2, y - hh, ww, hh, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(f);   // the card needs typing: first run / About you, asked for
        if let Some(c) = first { let _ = SetFocus(Some(c)); }
    }
}
