//! The chat box (pet.js chat input): a small topmost text field near her head. Enter sends, Esc closes, and it
//! closes itself after 10 s without typing. Lives on the UI thread; sent lines go to the render thread.
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const IDLE_TIMER: usize = 1;
const IDLE_MS: u32 = 10_000;

thread_local! {
    static BOX: std::cell::Cell<(isize, isize)> = const { std::cell::Cell::new((0, 0)) };   // (frame, edit)
    static SEND: std::cell::RefCell<Option<Box<dyn Fn(String)>>> = const { std::cell::RefCell::new(None) };
}

fn hide() { let (f, _) = BOX.get(); if f != 0 { unsafe { let _ = KillTimer(Some(HWND(f as _)), IDLE_TIMER); let _ = ShowWindow(HWND(f as _), SW_HIDE); } } }

extern "system" fn frame_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == IDLE_TIMER => { hide(); LRESULT(0) }
        WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => { unsafe { SetTimer(Some(h), IDLE_TIMER, IDLE_MS, None); } LRESULT(0) }
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => LRESULT(0),
        WM_CLOSE => { hide(); LRESULT(0) }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_CHAR && (wp.0 as u16 == VK_RETURN.0 || wp.0 as u16 == VK_ESCAPE.0) { return LRESULT(0); }   // no beep
    if msg == WM_KEYDOWN {
        if wp.0 as u16 == VK_ESCAPE.0 { hide(); return LRESULT(0); }
        if wp.0 as u16 == VK_RETURN.0 {
            let mut b = [0u16; 1024];
            let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
            let text = String::from_utf16_lossy(&b[..n]).trim().to_owned();
            if !text.is_empty() {
                unsafe { let _ = SetWindowTextW(h, w!("")); }
                SEND.with(|s| if let Some(f) = s.borrow().as_ref() { f(text) });
            }
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

/// Show (create on first use) centred on x, top at y, physical px; dpi scale for its size.
pub fn open(x: i32, y: i32, dpi: f64, initial: &str, send: impl Fn(String) + 'static) {
    SEND.with(|s| *s.borrow_mut() = Some(Box::new(send)));
    let (ww, hh) = ((300.0 * dpi) as i32, (34.0 * dpi) as i32);
    unsafe {
        let (mut f, mut e) = BOX.get();
        if f == 0 {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(frame_proc), hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(), hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as _), lpszClassName: w!("LilithChat"), ..Default::default() };
            RegisterClassExW(&wc);
            let Ok(fh) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("LilithChat"), w!("Lilith"), WS_POPUP | WS_BORDER, x - ww / 2, y, ww, hh, None, None, Some(hinst.into()), None) else { return };
            let pad = (5.0 * dpi) as i32;
            let Ok(eh) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32), pad, pad, ww - 2 * pad - 2, hh - 2 * pad - 2, Some(fh), None, Some(hinst.into()), None) else { return };
            let font = CreateFontW(-(15.0 * dpi) as i32, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
            SendMessageW(eh, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = SetWindowSubclass(eh, Some(edit_proc), 1, 0);
            (f, e) = (fh.0 as isize, eh.0 as isize);
            BOX.set((f, e));
        }
        let (fh, eh) = (HWND(f as _), HWND(e as _));
        if !initial.is_empty() {
            let _ = SetWindowTextW(eh, &windows::core::HSTRING::from(initial));
            SendMessageW(eh, 0x00B1 /* EM_SETSEL */, Some(WPARAM(usize::MAX)), Some(LPARAM(-1)));
        }
        let _ = SetWindowPos(fh, Some(HWND_TOPMOST), x - ww / 2, y, ww, hh, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(fh);
        let _ = SetFocus(Some(eh));
        SetTimer(Some(fh), IDLE_TIMER, IDLE_MS, None);
    }
}
