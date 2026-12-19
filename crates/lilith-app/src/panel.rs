//! The Claude panel (plan section 4): Claude's raw Drive-mode output, verbatim, in a plain resizable window.
//! Created when opened from the tray, destroyed on close; the transcript lives in win.rs meanwhile. UI thread.
use std::cell::Cell;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };
    static EDIT: Cell<isize> = const { Cell::new(0) };
}

const EM_SETSEL: u32 = 0x00B1;
const EM_REPLACESEL: u32 = 0x00C2;
const EM_SETLIMITTEXT: u32 = 0x00C5;

fn crlf(t: &str) -> HSTRING { HSTRING::from(t.replace("\r\n", "\n").replace('\n', "\r\n")) }

extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            let e = EDIT.get();
            if e != 0 { unsafe { let _ = MoveWindow(HWND(e as _), 0, 0, (lp.0 & 0xffff) as i32, ((lp.0 >> 16) & 0xffff) as i32, true); } }
            LRESULT(0)
        }
        WM_DESTROY => { WIN.set(0); EDIT.set(0); LRESULT(0) }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

/// Open (or bring forward) with the whole transcript so far.
pub fn open(all: &str, dpi: f64) {
    unsafe {
        if WIN.get() != 0 { let _ = SetForegroundWindow(HWND(WIN.get() as _)); return; }
        let px = |v: f64| (v * dpi) as i32;
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("LilithPanel"), ..Default::default() };
        RegisterClassExW(&wc);
        let Ok(f) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("LilithPanel"), w!("Lilith - Claude"), WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, px(720.0), px(520.0), None, None, Some(hinst.into()), None) else { return };
        WIN.set(f.0 as isize);
        let style = WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE(0x0004 /* ES_MULTILINE */ | 0x0800 /* ES_READONLY */ | 0x0040 /* ES_AUTOVSCROLL */);
        if let Ok(e) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), &crlf(all), style, 0, 0, 0, 0, Some(f), None, Some(hinst.into()), None) {
            EDIT.set(e.0 as isize);
            let font = CreateFontW(-px(13.0), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Consolas"));
            SendMessageW(e, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            SendMessageW(e, EM_SETLIMITTEXT, Some(WPARAM(4 << 20)), None);
        }
        let _ = ShowWindow(f, SW_SHOW);
        let _ = SetForegroundWindow(f);   // opened from the tray: asked for
        append("");
    }
}

/// New output at the end (and scrolled to it) while the panel is open.
pub fn append(text: &str) {
    let e = EDIT.get();
    if e == 0 { return; }
    unsafe {
        let e = HWND(e as _);
        let n = GetWindowTextLengthW(e) as usize;
        SendMessageW(e, EM_SETSEL, Some(WPARAM(n)), Some(LPARAM(n as isize)));
        if !text.is_empty() { SendMessageW(e, EM_REPLACESEL, Some(WPARAM(0)), Some(LPARAM(crlf(text).as_ptr() as isize))); }
        SendMessageW(e, WM_VSCROLL, Some(WPARAM(7 /* SB_BOTTOM */)), None);
    }
}
