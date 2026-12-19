//! The right-click bar above her head (pet.js #bar): Claude, GPT, and Spotify previous / play-pause / next, plus
//! the settings menu. Music buttons keep it open; anything else, a click elsewhere or Esc closes it. UI thread.
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ACTIONS: [(&str, &str); 6] = [("claude", "Claude"), ("chatgpt", "GPT"), ("music-prev", "⏮"), ("music-toggle", "⏯"), ("music-next", "⏭"), ("settings", "⚙")];
const ID: usize = 50;

thread_local! {
    static WIN: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static ON: std::cell::RefCell<Option<Box<dyn Fn(&'static str)>>> = const { std::cell::RefCell::new(None) };
}

pub fn close() { let f = WIN.replace(0); if f != 0 { unsafe { let _ = DestroyWindow(HWND(f as _)); } } }
pub fn is_open() -> bool { WIN.get() != 0 }

extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let i = (wp.0 & 0xffff).wrapping_sub(ID);
            if let Some(&(a, _)) = ACTIONS.get(i) {
                if !a.starts_with("music-") { close(); }
                ON.with(|f| if let Some(f) = f.borrow().as_ref() { f(a) });
            }
            LRESULT(0)
        }
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => { close(); LRESULT(0) }   // a click elsewhere
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

extern "system" fn keys(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_KEYDOWN && wp.0 as u16 == VK_ESCAPE.0 { close(); return LRESULT(0); }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

/// Toggle the bar centred on x with its bottom at y (physical px).
pub fn toggle(x: i32, y: i32, dpi: f64, on: impl Fn(&'static str) + 'static) {
    if is_open() { return close(); }
    ON.with(|f| *f.borrow_mut() = Some(Box::new(on)));
    let px = |v: f64| (v * dpi) as i32;
    let widths = [58.0, 46.0, 34.0, 34.0, 34.0, 34.0];
    let (pad, hh) = (px(4.0), px(30.0));
    let ww = widths.iter().map(|&v| px(v)).sum::<i32>() + pad * (ACTIONS.len() as i32 + 1) + px(6.0);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as _), lpszClassName: w!("LilithBar"), ..Default::default() };
        RegisterClassExW(&wc);
        let Ok(f) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("LilithBar"), w!("Lilith"), WS_POPUP | WS_BORDER, x - ww / 2, y - hh - 2 * pad, ww, hh + 2 * pad, None, None, Some(hinst.into()), None) else { return };
        WIN.set(f.0 as isize);
        let font = CreateFontW(-px(13.0), 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Symbol"));
        let mut left = pad;
        for (i, (&(_, label), &wd)) in ACTIONS.iter().zip(widths.iter()).enumerate() {
            if i == 2 { left += px(6.0); }   // the media divider
            if let Ok(b) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), &HSTRING::from(label), WS_CHILD | WS_VISIBLE | WS_TABSTOP, left, pad, px(wd), hh, Some(f), Some(HMENU((ID + i) as _)), Some(hinst.into()), None) {
                SendMessageW(b, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
                let _ = SetWindowSubclass(b, Some(keys), 1, 0);
            }
            left += px(wd) + pad;
        }
        let _ = ShowWindow(f, SW_SHOW);
        let _ = SetForegroundWindow(f);   // you right-clicked her: closes when you click elsewhere
    }
}
