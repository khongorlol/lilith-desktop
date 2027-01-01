//! Settings (its own file, never 1.0.x's), the tray icon and the menu shared by the tray and a right-click on her
//! (main.js buildMenu).
use lilith_core::settings::{self as cfg, Settings};
#[cfg(windows)]
use lilith_life::i18n::t;
use serde_json::Value;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;
#[cfg(windows)]
use windows::core::{w, HSTRING, PCWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::UI::Shell::*;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;

pub static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
/// Bumped on every change; the render thread re-reads what it uses when it moves.
pub static GEN: AtomicU32 = AtomicU32::new(0);

#[cfg(windows)]
pub const WM_APP_TRAY: u32 = WM_APP + 3;

#[cfg(windows)]
pub fn dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("LilithRust")
}
#[cfg(not(windows))]
pub fn dir() -> std::path::PathBuf { crate::nix::data_dir() }
fn file() -> std::path::PathBuf { dir().join("settings.json") }

/// Load (first run: language from the Windows locale, like main.js app.getLocale()).
pub fn load() -> Settings {
    let mut s = cfg::load(&file());
    if s.get("lang").is_none_or(Value::is_null) {
        #[cfg(windows)]
        let loc = {
            let mut b = [0u16; 85];
            let n = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut b) } as usize;
            String::from_utf16_lossy(&b[..n.saturating_sub(1)])
        };
        #[cfg(not(windows))]
        let loc = crate::nix::locale();
        s.insert("lang".into(), cfg::lang_from_locale(&loc).into());
        let _ = cfg::save(&file(), &s);
    }
    *SETTINGS.lock().unwrap() = Some(s.clone());
    s
}

pub fn get() -> Settings { SETTINGS.lock().unwrap().clone().unwrap_or_else(cfg::defaults) }
pub fn str_of(s: &Settings, k: &str) -> String { s.get(k).and_then(Value::as_str).unwrap_or("").to_owned() }
pub fn flag(s: &Settings, k: &str) -> bool { s.get(k).and_then(Value::as_bool).unwrap_or(false) }

pub fn set_value(k: &str, v: Value) { set(k, v) }
fn set(k: &str, v: Value) {
    let mut g = SETTINGS.lock().unwrap();
    let s = g.get_or_insert_with(cfg::defaults);
    s.insert(k.into(), v);
    if let Err(e) = cfg::save(&file(), s) { crate::log_line(&format!("settings not saved: {e}")); }
    GEN.fetch_add(1, SeqCst);
}

/// Drive folders for the menu: the current one, then every folder with a saved session (up to 8, existing only).
pub(crate) fn cc_dirs(s: &Settings) -> Vec<String> {
    let mut v: Vec<String> = Some(str_of(s, "ccDir")).into_iter().chain(s.get("ccSessions").and_then(Value::as_object).into_iter().flat_map(|m| m.keys().cloned())).collect();
    v.retain(|d| !d.is_empty() && std::path::Path::new(d).is_dir());
    v.dedup();
    let mut seen = std::collections::HashSet::new();
    v.retain(|d| seen.insert(d.to_lowercase()));
    v.truncate(8);
    v
}

/// Drive mode: forget a folder's session, so the next "/cc" starts fresh.
pub fn forget_session(dir: &str) {
    let mut m = get().get("ccSessions").and_then(Value::as_object).cloned().unwrap_or_default();
    m.remove(dir);
    set("ccSessions", Value::Object(m));
}

/// Drive mode: the session id per workspace folder, so "/cc" continues it next time (--resume).
pub fn remember_session(dir: &str, id: &str) {
    let mut m = get().get("ccSessions").and_then(Value::as_object).cloned().unwrap_or_default();
    m.insert(dir.to_owned(), id.into());
    set("ccSessions", Value::Object(m));
}

// ids: fixed ones, then ranges for radio groups (the Linux / macOS tray menu uses the same ids and pick())
pub(crate) const ID_QUIT: usize = 1;
pub(crate) const ID_TUCK: usize = 2;
pub(crate) const ID_CASUAL: usize = 3;
pub(crate) const ID_PAJAMAS: usize = 4;
pub(crate) const ID_RESET: usize = 5;
pub(crate) const ID_FILE: usize = 6;
pub(crate) const ID_TALK: usize = 7;
pub(crate) const ID_STOP_CC: usize = 8;
pub(crate) const ID_ABOUT: usize = 9;
pub(crate) const ID_OPEN: usize = 10;       // + claude, codex, claude web, gpt web
pub(crate) const ID_COPY_LOG: usize = 15;
pub(crate) const ID_HOOK: usize = 16;
pub(crate) const ID_PANEL: usize = 17;
pub(crate) const ID_CC_PICK: usize = 18;
pub(crate) const ID_CC_NEW: usize = 19;
pub(crate) const ID_UPDATE: usize = 20;
pub(crate) const ID_DEMO: usize = 21;      // + tour, reel, stop, debugger (21..=24)
pub(crate) const ID_CC_DIR: usize = 950;    // + index into the recent Claude folders
pub(crate) const ID_FILES: usize = 900;     // + index into the files list
pub(crate) const ID_FLAG: usize = 100;      // + index into FLAGS
pub(crate) const ID_SIZE: usize = 200;      // + index into SIZES
pub(crate) const ID_SCREEN: usize = 300;    // 300 primary, 301 largest, 310 + monitor index
pub(crate) const ID_QUALITY: usize = 400;
pub(crate) const ID_VOICE: usize = 500;
pub(crate) const ID_CHATTER: usize = 600;
pub(crate) const ID_LANG: usize = 700;
pub(crate) const ID_FPS: usize = 800;       // + index into FPS_CHOICES

pub(crate) const FLAGS: [(&str, &str); 6] = [("listen", "m.listen"), ("dayCycle", "m.day"), ("clockClothes", "m.clockClothes"), ("appAware", "m.appAware"), ("hideFullscreen", "m.hideFull"), ("alwaysOnTop", "m.top")];
pub(crate) const QUALITIES: [&str; 3] = ["auto", "high", "low"];
pub(crate) const FPS_CHOICES: [u32; 4] = [60, 120, 144, 200];
/// Settings "fps": her frame-rate cap (the render thread reads FPS). 144 when missing or not one of the choices.
pub static FPS: AtomicU32 = AtomicU32::new(144);
pub fn fps_of(s: &Settings) -> u32 { s.get("fps").and_then(|v| v.as_u64()).map(|v| v as u32).filter(|v| FPS_CHOICES.contains(v)).unwrap_or(144) }
pub(crate) const VOICES: [&str; 3] = ["jp", "cn", "off"];
pub(crate) const CHATTERS: [&str; 3] = ["chatty", "normal", "quiet"];

/// What a menu pick asks of the app.
#[allow(clippy::enum_variant_names)]   // CcPick: "pick a Claude folder", not a kind of Pick
pub enum Pick { None, Quit, Tuck, Talk, StopClaude, Outfit(&'static str), Relayout, Reload, Setup, Launch(&'static str), File(usize), CopyLog, Hook(bool), Panel, CcDir(String), CcPick, CcNew, Update, Demo(&'static str), Resize }

pub(crate) const OPEN: [(&str, &str); 4] = [("claude", "m.claudeCli"), ("chatgpt", "m.codexCli"), ("claude-web", "m.claudeWeb"), ("chatgpt-web", "m.gptWeb")];

#[cfg(windows)]
unsafe fn item(m: HMENU, id: usize, text: &str, checked: bool, radio: bool) {
    let _ = AppendMenuW(m, MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED }, id, &HSTRING::from(text));
    if checked && radio {
        let mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE, fType: MFT_RADIOCHECK, ..Default::default() };
        let _ = SetMenuItemInfoW(m, id as u32, false, &mi);
    }
}

/// monitors: display labels in order.
/// files: what Claude worked on, newest first (path, edited).
#[cfg(windows)]
pub fn show(hwnd: HWND, tucked: bool, pajamas: bool, driving: bool, screens: &[String], files: &[(String, bool)]) -> Pick {
    let s = get();
    let lang = str_of(&s, "lang");
    let tr = |k: &str| t(&lang, k, &[]);
    unsafe {
        let menu = CreatePopupMenu().unwrap();
        item(menu, ID_TUCK, &tr(if tucked { "m.wake" } else { "m.tuck" }), false, false);
        let open = CreatePopupMenu().unwrap();
        for (i, (_, k)) in OPEN.iter().enumerate() { item(open, ID_OPEN + i, &tr(k), false, false); }
        let _ = AppendMenuW(menu, MF_POPUP, open.0 as usize, &HSTRING::from(tr("m.open")));
        let fm = CreatePopupMenu().unwrap();
        for (i, (p, edit)) in files.iter().enumerate() {
            let f = std::path::Path::new(p);
            let label = format!("{}  {}   {}", if *edit { '✎' } else { '·' }, f.file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned()), f.parent().map_or(String::new(), |d| d.display().to_string()));
            item(fm, ID_FILES + i, &label, false, false);
        }
        if files.is_empty() { let _ = AppendMenuW(fm, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("m.filesNone"))); }
        let _ = AppendMenuW(menu, MF_POPUP, fm.0 as usize, &HSTRING::from(tr("m.files")));
        item(menu, ID_TALK, &tr("m.talk"), false, false);
        // Drive mode: Claude's raw output, and which folder "/cc" works in (session per folder, "/cc" continues it)
        let cc = CreatePopupMenu().unwrap();
        item(cc, ID_PANEL, "Claude panel (raw output)", false, false);
        let _ = AppendMenuW(cc, MF_SEPARATOR, 0, None);
        let cur = str_of(&s, "ccDir");
        let dirs = cc_dirs(&s);
        for (i, d) in dirs.iter().enumerate() { item(cc, ID_CC_DIR + i, d, *d == cur, true); }
        if dirs.is_empty() { let _ = AppendMenuW(cc, MF_STRING | MF_GRAYED, 0, w!("(home folder)")); }
        item(cc, ID_CC_PICK, "Pick folder...", false, false);
        item(cc, ID_CC_NEW, "New session in this folder", false, false);
        if driving { let _ = AppendMenuW(cc, MF_SEPARATOR, 0, None); item(cc, ID_STOP_CC, "Stop Claude (Drive)", false, false); }
        let _ = AppendMenuW(menu, MF_POPUP, cc.0 as usize, w!("Claude Drive (Ctrl+Alt+K)"));
        item(menu, ID_CASUAL, &tr("m.casual"), !pajamas, true);
        item(menu, ID_PAJAMAS, &tr("m.pajamas"), pajamas, true);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let set_m = CreatePopupMenu().unwrap();

        let screen = CreatePopupMenu().unwrap();
        let disp = cfg::display_choice(&s);
        item(screen, ID_SCREEN, &tr("m.primary"), disp == "primary", true);
        item(screen, ID_SCREEN + 1, &tr("m.largest"), disp == "largest", true);
        let _ = AppendMenuW(screen, MF_SEPARATOR, 0, None);
        for (i, l) in screens.iter().enumerate() { item(screen, ID_SCREEN + 10 + i, l, disp == i.to_string(), true); }
        let _ = AppendMenuW(set_m, MF_POPUP, screen.0 as usize, &HSTRING::from(tr("m.screen")));

        let size = CreatePopupMenu().unwrap();
        for (i, (k, f)) in cfg::SIZES.iter().enumerate() {
            let label = t(&lang, "m.sizeItem", &[("s", &tr(&format!("size.{k}"))), ("pct", &((f * 100.0).round() as i32).to_string())]);
            item(size, ID_SIZE + i, &label, str_of(&s, "size") == *k, true);
        }
        let _ = AppendMenuW(set_m, MF_POPUP, size.0 as usize, &HSTRING::from(tr("m.size")));

        let langs = CreatePopupMenu().unwrap();
        for (i, (tag, name, _)) in cfg::LANGS.iter().enumerate() { item(langs, ID_LANG + i, name, lang == *tag, true); }
        let lname = cfg::LANGS.iter().find(|l| l.0 == lang).map_or("English", |l| l.1);
        let _ = AppendMenuW(set_m, MF_POPUP, langs.0 as usize, &HSTRING::from(t(&lang, "m.language", &[("l", lname)])));

        // Chinese/Japanese text has exactly one matching voice: offer only that one + Off
        let voice = CreatePopupMenu().unwrap();
        let (eff, paired) = (cfg::effective_voice(&s), cfg::voice_for(&lang));
        for (i, v) in VOICES.iter().enumerate() {
            if paired.is_none_or(|p| p == *v || *v == "off") { item(voice, ID_VOICE + i, &tr(&format!("v.{v}")), eff == *v, true); }
        }
        let _ = AppendMenuW(set_m, MF_POPUP, voice.0 as usize, &HSTRING::from(tr("m.voice")));

        let q = CreatePopupMenu().unwrap();
        for (i, v) in QUALITIES.iter().enumerate() { item(q, ID_QUALITY + i, &tr(&format!("q.{v}")), str_of(&s, "quality") == *v, true); }
        let _ = AppendMenuW(set_m, MF_POPUP, q.0 as usize, &HSTRING::from(tr("m.quality")));
        let fps = CreatePopupMenu().unwrap();
        for (i, v) in FPS_CHOICES.iter().enumerate() { item(fps, ID_FPS + i, &format!("{v} fps"), fps_of(&s) == *v, true); }
        let _ = AppendMenuW(set_m, MF_POPUP, fps.0 as usize, &HSTRING::from("Frame rate"));

        for (i, (k, label)) in FLAGS.iter().enumerate() { item(set_m, ID_FLAG + i, &tr(label), flag(&s, k), false); }
        let ch = CreatePopupMenu().unwrap();
        for (i, v) in CHATTERS.iter().enumerate() { item(ch, ID_CHATTER + i, &tr(&format!("chatter.{v}")), str_of(&s, "chatter") == *v, true); }
        let _ = AppendMenuW(set_m, MF_POPUP, ch.0 as usize, &HSTRING::from(tr("m.chatter")));
        let who = s.get("profile").and_then(lilith_core::profile::clean).map(|p| p.name);
        item(set_m, ID_ABOUT, &who.map_or_else(|| tr("m.about"), |n| t(&lang, "m.aboutName", &[("name", &n)])), false, false);
        item(set_m, ID_HOOK, &tr("m.hook"), flag(&s, "claudeHook"), false);
        item(set_m, ID_RESET, &tr("m.reset"), false, false);
        item(set_m, ID_FILE, &tr("m.file"), false, false);
        let _ = AppendMenuW(menu, MF_POPUP, set_m.0 as usize, &HSTRING::from(tr("m.settings")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let demo = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(menu, MF_POPUP, demo.0 as usize, &HSTRING::from(tr("m.demo")));
        for (i, k) in ["m.demoTour", "m.demoReel", "m.demoStop"].iter().enumerate() { item(demo, ID_DEMO + i, &tr(k), false, false); }
        item(demo, ID_DEMO + 3, "Animation debugger", false, false);
        item(menu, ID_COPY_LOG, &tr("m.copyLog"), false, false);
        item(menu, ID_UPDATE, "Check for updates", false, false);
        item(menu, ID_QUIT, &tr("m.quit"), false, false);

        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);   // submenus go with it
        pick(cmd, &s)
    }
}

pub(crate) fn pick(cmd: usize, s: &Settings) -> Pick {
    match cmd {
        0 => Pick::None,
        ID_QUIT => Pick::Quit,
        ID_TUCK => Pick::Tuck,
        ID_TALK => Pick::Talk,
        ID_STOP_CC => Pick::StopClaude,
        ID_ABOUT => Pick::Setup,
        ID_COPY_LOG => Pick::CopyLog,
        ID_HOOK => Pick::Hook(!flag(s, "claudeHook")),
        ID_PANEL => Pick::Panel,
        ID_UPDATE => Pick::Update,
        ID_DEMO => Pick::Demo("demo-tour"),
        x if x == ID_DEMO + 1 => Pick::Demo("demo-reel"),
        x if x == ID_DEMO + 2 => Pick::Demo("demo-stop"),
        x if x == ID_DEMO + 3 => Pick::Demo("demo-debug"),
        ID_CC_PICK => Pick::CcPick,
        ID_CC_NEW => Pick::CcNew,
        c if (ID_CC_DIR..ID_CC_DIR + 8).contains(&c) => cc_dirs(s).get(c - ID_CC_DIR).map_or(Pick::None, |d| Pick::CcDir(d.clone())),
        c if (ID_OPEN..ID_OPEN + OPEN.len()).contains(&c) => Pick::Launch(OPEN[c - ID_OPEN].0),
        c if (ID_FILES..ID_FILES + 10).contains(&c) => Pick::File(c - ID_FILES),
        ID_CASUAL => Pick::Outfit("casual"),
        ID_PAJAMAS => Pick::Outfit("pajamas"),
        ID_RESET => { set("pos", Value::Null); Pick::Relayout }
        ID_FILE => {
            #[cfg(windows)]
            unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(file().as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
            #[cfg(not(windows))]
            crate::nix::open_path(&file().to_string_lossy());
            Pick::None
        }
        c if (ID_FLAG..ID_FLAG + FLAGS.len()).contains(&c) => { let k = FLAGS[c - ID_FLAG].0; set(k, (!flag(s, k)).into()); Pick::None }
        c if (ID_SIZE..ID_SIZE + cfg::SIZES.len()).contains(&c) => { set("sizeFrac", 0.into()); set("size", cfg::SIZES[c - ID_SIZE].0.into()); Pick::Resize }
        ID_SCREEN => { set("display", "primary".into()); set("pos", Value::Null); Pick::Reload }
        c if c == ID_SCREEN + 1 => { set("display", "largest".into()); set("pos", Value::Null); Pick::Reload }
        c if (ID_SCREEN + 10..ID_SCREEN + 100).contains(&c) => { set("display", (c - ID_SCREEN - 10).to_string().into()); set("pos", Value::Null); Pick::Reload }
        c if (ID_QUALITY..ID_QUALITY + 3).contains(&c) => { set("quality", QUALITIES[c - ID_QUALITY].into()); Pick::Reload }
        c if (ID_VOICE..ID_VOICE + 3).contains(&c) => { set("voice", VOICES[c - ID_VOICE].into()); Pick::None }
        c if (ID_CHATTER..ID_CHATTER + 3).contains(&c) => { set("chatter", CHATTERS[c - ID_CHATTER].into()); Pick::None }
        c if (ID_FPS..ID_FPS + FPS_CHOICES.len()).contains(&c) => { let v = FPS_CHOICES[c - ID_FPS]; set("fps", v.into()); FPS.store(v, SeqCst); Pick::None }
        c if (ID_LANG..ID_LANG + cfg::LANGS.len()).contains(&c) => { set("lang", cfg::LANGS[c - ID_LANG].0.into()); Pick::None }
        _ => Pick::None,
    }
}

/// Tray icon from the app icon (PNG data straight into an HICON; the shell scales it).
#[cfg(windows)]
pub fn add_tray(hwnd: HWND) {
    static ICON: &[u8] = include_bytes!("../assets/icon.png");   // original art (crescent + sparkle), no game artwork
    unsafe {
        let icon = CreateIconFromResourceEx(ICON, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR).unwrap_or_default();
        let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_APP_TRAY, hIcon: icon, ..Default::default() };
        for (d, c) in nid.szTip.iter_mut().zip("Lilith 2".encode_utf16()) { *d = c; }
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() { crate::log_line("tray icon not added"); }
    }
}

#[cfg(windows)]
pub fn remove_tray(hwnd: HWND) {
    let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
    unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fps_setting() {
        let mut s = cfg::defaults();
        assert_eq!(fps_of(&s), 144);
        s.insert("fps".into(), 60.into());
        assert_eq!(fps_of(&s), 60);
        s.insert("fps".into(), 75.into());
        assert_eq!(fps_of(&s), 144);
    }
}
